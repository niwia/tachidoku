#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter,
	FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind,
	ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, Source,
	TextFilter, UpdateStrategy, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::Document,
		net::{Request, TimeUnit, set_rate_limit},
	},
	prelude::*,
};
use serde_json::Value;

const BASE_URL: &str = "https://hentainexus.com";
const POPULAR_NOW_PATH: &str = "/explore/hot";
const PREFIX_ID_SEARCH: &str = "id:";

struct HentaiNexus;

impl Source for HentaiNexus {
	fn new() -> Self {
		set_rate_limit(1, 1, TimeUnit::Seconds);
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let query_str = query.unwrap_or_default();
		let trimmed_q = query_str.trim();

		if let Some(id) = trimmed_q.strip_prefix(PREFIX_ID_SEARCH) {
			let id = id.trim();
			if !id.is_empty() {
				let manga = self.get_manga_update(
					Manga {
						key: String::from(id),
						..Default::default()
					},
					true,
					false,
				)?;
				return Ok(MangaPageResult {
					entries: vec![manga],
					has_next_page: false,
				});
			}
		}

		let mut filter_terms: Vec<String> = Vec::new();
		let mut page_offset: i32 = 0;

		for filter in filters {
			if let FilterValue::Text { id, value } = filter {
				if id == "offset" {
					page_offset = value.trim().parse::<i32>().unwrap_or(0);
					continue;
				}
				let key = match id.as_str() {
					"tags" => "tag",
					"artists" => "artist",
					"authors" => "author",
					"circles" => "circle",
					"events" => "event",
					"parodies" => "parody",
					"magazines" => "magazine",
					"publishers" => "publisher",
					_ => continue,
				};
				let cleaned = value.replace('"', "");
				for part in cleaned.split(',') {
					let part = part.trim();
					if part.is_empty() {
						continue;
					}
					let (exclude, text) = if let Some(rest) = part.strip_prefix('-') {
						(true, rest.trim())
					} else {
						(false, part)
					};
					if text.is_empty() {
						continue;
					}
					if exclude {
						filter_terms.push(format!("-{key}:\"{text}\""));
					} else {
						filter_terms.push(format!("{key}:\"{text}\""));
					}
				}
			}
		}

		let mut full_q = filter_terms.join(" ");
		if !trimmed_q.is_empty() {
			if !full_q.is_empty() {
				full_q.push(' ');
			}
			full_q.push_str(trimmed_q);
		}

		let actual_page = (page + page_offset).max(1);
		let encoded_q = encode_uri_component(&full_q);
		let url = if actual_page > 1 {
			format!("{BASE_URL}/page/{actual_page}?q={encoded_q}")
		} else {
			format!("{BASE_URL}/?q={encoded_q}")
		};

		let doc = Request::get(&url)?.html()?;
		Ok(parse_manga_list(&doc, false))
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let url = format!("{BASE_URL}/view/{}", manga.key);
		let doc = Request::get(&url)?.html()?;

		if needs_details {
			if let Some(title) = doc.select_first("h1.title").and_then(|el| el.text()) {
				let trimmed = title.trim();
				if !trimmed.is_empty() {
					manga.title = String::from(trimmed);
				}
			}

			if let Some(cover) = doc
				.select_first("figure.image img")
				.and_then(|el| el.attr("src"))
			{
				manga.cover = Some(absolutize_url(&cover));
			}

			if let Some(table) = doc.select_first(".view-page-details") {
				let artists = collect_own_texts(&table, "td.viewcolumn:contains(Artist) + td a");
				let circles = collect_own_texts(&table, "td.viewcolumn:contains(Circle) + td a");
				let authors_list =
					collect_own_texts(&table, "td.viewcolumn:contains(Author) + td a");

				manga.artists = if artists.is_empty() {
					None
				} else {
					Some(artists.clone())
				};

				manga.authors = if !authors_list.is_empty() {
					Some(authors_list)
				} else if !circles.is_empty() {
					Some(circles)
				} else if !artists.is_empty() {
					Some(artists)
				} else {
					None
				};

				let mut tags = Vec::new();
				if let Some(tag_els) = table.select("span.tag a") {
					for el in tag_els {
						if let Some(text) = el.text() {
							let cleaned = strip_tag_count(&text);
							if !cleaned.is_empty() {
								tags.push(cleaned);
							}
						}
					}
				}
				manga.tags = if tags.is_empty() { None } else { Some(tags) };

				manga.description = build_description(&table);
			}

			manga.status = MangaStatus::Completed;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::RightToLeft;
			manga.update_strategy = UpdateStrategy::Never;
			manga.url = Some(url.clone());
		}

		if needs_chapters {
			let date_uploaded = doc
				.select_first(".view-page-details td.viewcolumn:contains(Published) + td")
				.and_then(|el| el.text())
				.and_then(|s| parse_date(&s));

			manga.chapters = Some(vec![Chapter {
				key: manga.key.clone(),
				title: Some(String::from("Chapter")),
				chapter_number: Some(1.0),
				date_uploaded,
				url: Some(format!("{BASE_URL}/read/{}", manga.key)),
				..Default::default()
			}]);
		}

		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let key = if chapter.key.is_empty() {
			&manga.key
		} else {
			&chapter.key
		};
		let url = format!("{BASE_URL}/read/{key}");
		let doc = Request::get(&url)?.html()?;

		let mut encoded: Option<String> = None;
		if let Some(scripts) = doc.select("script") {
			for script in scripts {
				if let Some(data) = script.data() {
					if let Some(after) = data.split("initReader(\"").nth(1) {
						if let Some(before) = after.split("\",").next() {
							encoded = Some(before.to_string());
							break;
						}
					}
				}
			}
		}

		let encoded = encoded.ok_or_else(|| {
			AidokuError::message("Could not find initReader script; the page structure may have changed")
		})?;

		let decoded_bytes = base64_decode(&encoded)
			.ok_or_else(|| AidokuError::message("Failed to base64 decode reader data"))?;
		let decrypted_json = decrypt_data(decoded_bytes)
			.ok_or_else(|| AidokuError::message("Failed to decrypt reader data"))?;

		let parsed: Value = serde_json::from_str(&decrypted_json)?;
		let arr = parsed
			.as_array()
			.ok_or_else(|| AidokuError::message("Unexpected reader JSON format"))?;

		let mut pages = Vec::new();
		for item in arr {
			if item.get("type").and_then(|v| v.as_str()) != Some("image") {
				continue;
			}
			let img_url = item
				.get("image_fallback")
				.and_then(|v| v.as_str())
				.or_else(|| item.get("image_avif").and_then(|v| v.as_str()))
				.or_else(|| item.get("image_source").and_then(|v| v.as_str()));

			if let Some(u) = img_url {
				pages.push(Page {
					content: PageContent::url(String::from(u)),
					..Default::default()
				});
			}
		}

		Ok(pages)
	}
}

impl ListingProvider for HentaiNexus {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		match listing.id.as_str() {
			"popular" => {
				if page > 1 {
					self.get_search_manga_list(
						Some(String::from("sort:popular")),
						page - 1,
						Vec::new(),
					)
				} else {
					let doc = Request::get(format!("{BASE_URL}{POPULAR_NOW_PATH}"))?.html()?;
					Ok(parse_manga_list(&doc, true))
				}
			}
			_ => {
				let url = if page > 1 {
					format!("{BASE_URL}/page/{page}")
				} else {
					String::from(BASE_URL)
				};
				let doc = Request::get(&url)?.html()?;
				Ok(parse_manga_list(&doc, false))
			}
		}
	}
}

impl Home for HentaiNexus {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular_doc = Request::get(format!("{BASE_URL}{POPULAR_NOW_PATH}"))?.html()?;
		let latest_doc = Request::get(BASE_URL)?.html()?;

		let popular_entries = parse_manga_list(&popular_doc, true)
			.entries
			.into_iter()
			.map(|m| m.into())
			.collect();
		let latest_entries = parse_manga_list(&latest_doc, false)
			.entries
			.into_iter()
			.map(|m| m.into())
			.collect();

		Ok(HomeLayout {
			components: vec![
				HomeComponent {
					title: Some(String::from("Popular")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: popular_entries,
						listing: Some(Listing {
							id: String::from("popular"),
							name: String::from("Popular"),
							kind: ListingKind::Default,
						}),
					},
				},
				HomeComponent {
					title: Some(String::from("Latest")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: latest_entries,
						listing: Some(Listing {
							id: String::from("latest"),
							name: String::from("Latest"),
							kind: ListingKind::Default,
						}),
					},
				},
			],
		})
	}
}

impl DynamicFilters for HentaiNexus {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		Ok(vec![
			Filter::note("Separate items with commas (,)\nPrepend with dash (-) to exclude"),
			TextFilter {
				id: Cow::Borrowed("tags"),
				title: Some(Cow::Borrowed("Tags")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("artists"),
				title: Some(Cow::Borrowed("Artists")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("authors"),
				title: Some(Cow::Borrowed("Authors")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("circles"),
				title: Some(Cow::Borrowed("Circles")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("events"),
				title: Some(Cow::Borrowed("Events")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("parodies"),
				title: Some(Cow::Borrowed("Parodies")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("magazines"),
				title: Some(Cow::Borrowed("Magazines")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("publishers"),
				title: Some(Cow::Borrowed("Publishers")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("offset"),
				title: Some(Cow::Borrowed("Offset results by # pages")),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for HentaiNexus {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("hentainexus.com") {
			return Ok(None);
		}
		if let Some(after) = url.split("/view/").nth(1) {
			let id = after.split(&['/', '?', '#'][..]).next().unwrap_or_default();
			if !id.is_empty() {
				return Ok(Some(DeepLinkResult::Manga {
					key: String::from(id),
				}));
			}
		}
		Ok(None)
	}
}

fn parse_manga_list(doc: &Document, is_popular_now: bool) -> MangaPageResult {
	let mut entries = Vec::new();
	if let Some(items) = doc.select(".container .column") {
		for item in items {
			let Some(href) = item.select_first("a").and_then(|el| el.attr("href")) else {
				continue;
			};
			let Some(key) = extract_view_id(&href) else {
				continue;
			};
			let title = item
				.select_first(".card-header-title")
				.and_then(|el| el.text())
				.unwrap_or_else(|| format!("Gallery {key}"));
			let cover = item
				.select_first(".card-image img")
				.and_then(|el| el.attr("src"))
				.map(|s| absolutize_url(&s));

			entries.push(Manga {
				key,
				title: title.trim().to_string(),
				cover,
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}

	let has_next_page =
		is_popular_now || doc.select_first("a.pagination-next[href]").is_some();

	MangaPageResult {
		entries,
		has_next_page,
	}
}

fn extract_view_id(href: &str) -> Option<String> {
	let after = href.split("/view/").nth(1)?;
	let id = after.split(&['/', '?', '#'][..]).next()?;
	if id.is_empty() {
		None
	} else {
		Some(String::from(id))
	}
}

fn absolutize_url(url: &str) -> String {
	let trimmed = url.trim();
	if trimmed.starts_with("//") {
		format!("https:{trimmed}")
	} else if trimmed.starts_with('/') {
		format!("{BASE_URL}{trimmed}")
	} else {
		String::from(trimmed)
	}
}

fn collect_own_texts(
	parent: &aidoku::imports::html::Element,
	selector: &str,
) -> Vec<String> {
	let mut out = Vec::new();
	if let Some(els) = parent.select(selector) {
		for el in els {
			if let Some(t) = el.own_text() {
				let trimmed = t.trim();
				if !trimmed.is_empty() {
					out.push(String::from(trimmed));
				}
			}
		}
	}
	out
}

fn strip_tag_count(raw: &str) -> String {
	let trimmed = raw.trim();
	if let Some(idx) = trimmed.rfind(" (") {
		if trimmed.ends_with(')') {
			let inner = &trimmed[idx + 2..trimmed.len() - 1];
			if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit() || c == ',') {
				return trimmed[..idx].trim().to_string();
			}
		}
	}
	trimmed.to_string()
}

fn build_description(table: &aidoku::imports::html::Element) -> Option<String> {
	let mut parts = Vec::new();
	for key in [
		"Circle",
		"Event",
		"Magazine",
		"Parody",
		"Publisher",
		"Pages",
		"Favorites",
	] {
		if let Some(cell) = table.select_first(format!("td.viewcolumn:contains({key}) + td")) {
			let val = cell
				.own_text()
				.map(|s| s.trim().to_string())
				.filter(|s| !s.is_empty())
				.or_else(|| {
					cell.select_first("a")
						.and_then(|a| a.own_text())
						.map(|s| s.trim().to_string())
						.filter(|s| !s.is_empty())
				});
			if let Some(v) = val {
				parts.push(format!("{key}: {v}"));
			}
		}
	}

	if let Some(desc) = table
		.select_first("td.viewcolumn:contains(Description) + td")
		.and_then(|el| el.text())
	{
		let trimmed = desc.trim();
		if !trimmed.is_empty() {
			if !parts.is_empty() {
				parts.push(String::new());
			}
			parts.push(String::from(trimmed));
		}
	}

	if parts.is_empty() {
		None
	} else {
		Some(parts.join("\n"))
	}
}

fn parse_date(s: &str) -> Option<i64> {
	// Format: "d MMMM yyyy", e.g. "5 January 2024"
	let mut parts = s.split_whitespace();
	let day: i64 = parts.next()?.parse().ok()?;
	let month_str = parts.next()?;
	let year: i64 = parts.next()?.parse().ok()?;
	let month: i64 = match month_str {
		"January" => 1,
		"February" => 2,
		"March" => 3,
		"April" => 4,
		"May" => 5,
		"June" => 6,
		"July" => 7,
		"August" => 8,
		"September" => 9,
		"October" => 10,
		"November" => 11,
		"December" => 12,
		_ => return None,
	};
	Some(days_from_civil(year, month, day) * 86400)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
	let y = if m <= 2 { y - 1 } else { y };
	let era = if y >= 0 { y } else { y - 399 } / 400;
	let yoe = y - era * 400;
	let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	era * 146097 + doe - 719468
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
	let mut out = Vec::with_capacity(input.len() * 3 / 4);
	let mut buf: u32 = 0;
	let mut bits: u8 = 0;

	for &b in input.as_bytes() {
		if b.is_ascii_whitespace() || b == b'=' {
			continue;
		}
		let val = match b {
			b'A'..=b'Z' => b - b'A',
			b'a'..=b'z' => b - b'a' + 26,
			b'0'..=b'9' => b - b'0' + 52,
			b'+' | b'-' => 62,
			b'/' | b'_' => 63,
			_ => return None,
		};
		buf = (buf << 6) | (val as u32);
		bits += 6;
		if bits >= 8 {
			bits -= 8;
			out.push((buf >> bits) as u8);
			buf &= (1 << bits) - 1;
		}
	}
	Some(out)
}

fn decrypt_data(mut data: Vec<u8>) -> Option<String> {
	if data.len() <= 64 {
		return None;
	}
	let hostname = b"hentainexus.com";
	for (i, &h) in hostname.iter().enumerate() {
		data[i] ^= h;
	}

	let prime_numbers: [usize; 8] = [2, 3, 5, 7, 11, 13, 17, 19];
	const PRIME_IDX_XOR_MASK: u8 = 12;

	let key_stream = &data[..64];
	let ciphertext = &data[64..];

	let mut prime_idx: u8 = 0;
	for &b in key_stream {
		prime_idx ^= b;
		for _ in 0..8 {
			if (prime_idx & 1) != 0 {
				prime_idx = (prime_idx >> 1) ^ PRIME_IDX_XOR_MASK;
			} else {
				prime_idx >>= 1;
			}
		}
	}
	let prime_idx = (prime_idx & 7) as usize;

	let mut digest = [0usize; 256];
	for (i, d) in digest.iter_mut().enumerate() {
		*d = i;
	}

	let mut key: usize = 0;
	for i in 0..256 {
		key = (key + digest[i] + key_stream[i % 64] as usize) % 256;
		digest.swap(i, key);
	}

	let q = prime_numbers[prime_idx];
	let mut k: usize = 0;
	let mut n: usize = 0;
	let mut p: usize = 0;
	let mut xor_key: usize = 0;

	let mut out = Vec::with_capacity(ciphertext.len());
	for &c in ciphertext {
		k = (k + q) % 256;
		n = (p + digest[(n + digest[k]) % 256]) % 256;
		p = (p + k + digest[k]) % 256;

		digest.swap(k, n);

		xor_key = digest[(n + digest[(k + digest[(xor_key + p) % 256]) % 256]) % 256];
		out.push(c ^ (xor_key as u8));
	}

	String::from_utf8(out).ok()
}

register_source!(
	HentaiNexus,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
