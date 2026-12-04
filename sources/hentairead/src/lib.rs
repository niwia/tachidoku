#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter,
	FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind,
	ListingProvider, Manga, MangaPageResult, MangaStatus, MultiSelectFilter, Page, PageContent,
	Result, SortFilter, SortFilterDefault, Source, TextFilter, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::{Document, Element},
		net::Request,
	},
	prelude::*,
};
use serde::Deserialize;

const BASE_URL: &str = "https://hentairead.com";

struct HentaiRead;

#[derive(Deserialize)]
struct TagResults {
	results: Vec<TagResult>,
}

#[derive(Deserialize)]
struct TagResult {
	id: i32,
	text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImageBaseUrlDto {
	base_url: String,
}

#[derive(Deserialize)]
struct PagesDto {
	data: PagesDataDto,
}

#[derive(Deserialize)]
struct PagesDataDto {
	chapter: PagesChapterDto,
}

#[derive(Deserialize)]
struct PagesChapterDto {
	images: Vec<PageImageDto>,
}

#[derive(Deserialize)]
struct PageImageDto {
	src: String,
}

const TYPES: &[(&str, &str)] = &[
	("Doujinshi", "4"),
	("Manga", "52"),
	("Artist CG", "4798"),
	("Western", "36278"),
];

const SORT_OPTIONS: &[(&str, &str)] = &[
	("Latest", "new"),
	("A-Z", "alphabet"),
	("Rating", "rating"),
	("Views", "views"),
];

impl Source for HentaiRead {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let mut params: Vec<(String, String)> = vec![
			(String::from("s"), query.unwrap_or_default().trim().to_string()),
			(String::from("title-type"), String::from("contains")),
		];

		let mut sort_by = String::from("new");
		let mut sort_asc = false;
		let mut selected_types: Option<Vec<String>> = None;

		for filter in filters {
			match filter {
				FilterValue::Sort {
					id,
					index,
					ascending,
				} if id == "sort" => {
					if let Some((_, val)) = SORT_OPTIONS.get(index as usize) {
						sort_by = String::from(*val);
					}
					sort_asc = ascending;
				}
				FilterValue::MultiSelect { id, included, .. } if id == "types" => {
					selected_types = Some(included);
				}
				FilterValue::Text { id, value } if id == "pages" => {
					let trimmed = value.trim();
					if !trimmed.is_empty() {
						let (min_p, max_p) = parse_page_range(trimmed);
						params.push((String::from("pages"), format!("{min_p}-{max_p}")));
					}
				}
				FilterValue::Text { id, value } if id == "uploaded" => {
					let trimmed = value.trim();
					if !trimmed.is_empty() {
						let release_type = match trimmed.chars().next() {
							Some('>') => "after",
							Some('<') => "before",
							_ => "in",
						};
						let digits: String =
							trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
						params.push((String::from("release-type"), String::from(release_type)));
						params.push((String::from("release"), digits));
					}
				}
				FilterValue::Text { id, value } => {
					let trimmed = value.trim();
					if !trimmed.is_empty()
						&& matches!(
							id.as_str(),
							"manga_tag"
								| "artist" | "circle"
								| "character" | "collection"
								| "scanlator" | "convention"
						) {
						for raw_tag in trimmed.split(',') {
							let tag = raw_tag.trim();
							if tag.is_empty() {
								continue;
							}
							let name = tag.strip_prefix('-').unwrap_or(tag);
							let tag_id = get_tag_id(name, &id)?.ok_or_else(|| {
								AidokuError::message(format!("{id} not found: {name}"))
							})?;
							if id == "manga_tag" {
								let param_name = if tag.starts_with('-') {
									"excluding[]"
								} else {
									"including[]"
								};
								params.push((String::from(param_name), tag_id.to_string()));
							} else {
								params.push((format!("{id}s[]"), tag_id.to_string()));
							}
						}
					}
				}
				_ => {}
			}
		}

		if let Some(types) = selected_types {
			for t in types {
				params.push((String::from("categories[]"), t));
			}
		} else {
			for (_, id) in TYPES {
				params.push((String::from("categories[]"), String::from(*id)));
			}
		}

		params.push((String::from("sortby"), sort_by));
		params.push((
			String::from("order"),
			String::from(if sort_asc { "asc" } else { "desc" }),
		));

		let qs: Vec<String> = params
			.into_iter()
			.map(|(k, v)| format!("{}={}", encode_uri_component(&k), encode_uri_component(&v)))
			.collect();
		let url = format!("{BASE_URL}/page/{page}/?{}", qs.join("&"));
		let doc = Request::get(&url)?.html()?;
		Ok(parse_manga_list(&doc))
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let url = format!("{BASE_URL}/hentai/{}/", manga.key);
		let doc = Request::get(&url)?.html()?;

		let mut scanlator: Option<String> = None;
		let mut uploaded_str: Option<String> = None;

		if let Some(s) = extract_texts(&doc, "a[href*=/scanlator/] span:first-of-type") {
			scanlator = Some(capitalize_each(&s));
		}
		if let Some(el) = doc.select_first(".text-primary:contains(uploaded:) + div") {
			if let Some(text) = el.text() {
				let trimmed = text.trim();
				if !trimmed.is_empty() {
					uploaded_str = Some(trimmed.to_string());
				}
			}
		}

		if needs_details {
			if let Some(title) = doc.select_first("h1").and_then(|el| el.own_text()) {
				let trimmed = title.trim();
				if !trimmed.is_empty() {
					manga.title = String::from(trimmed);
				}
			}
			if let Some(cover) = doc
				.select_first("meta[property=og:image]")
				.and_then(|el| el.attr("content"))
			{
				let trimmed = cover.trim();
				if !trimmed.is_empty() {
					manga.cover = Some(make_absolute(trimmed));
				}
			}

			let circles = extract_vec(&doc, "a[href*=/circle/] span:first-of-type");
			let artists = extract_vec(&doc, "a[href*=/artist/] span:first-of-type");
			manga.authors = if !circles.is_empty() {
				Some(circles.clone())
			} else if !artists.is_empty() {
				Some(artists)
			} else {
				None
			};

			let tags = extract_vec(&doc, "a[href*=/tag/] span:first-of-type");
			manga.tags = if tags.is_empty() { None } else { Some(tags) };

			let mut desc = String::new();
			for (label, selector) in [
				("Characters", "a[href*=/characters/] span:first-of-type"),
				("Parodies", "a[href*=/parody/] span:first-of-type"),
				("Circles", "a[href*=/circle/] span:first-of-type"),
				("Convention", "a[href*=/convention/] span:first-of-type"),
				("Scanlators", "a[href*=/scanlator/] span:first-of-type"),
			] {
				if let Some(val) = extract_texts(&doc, selector) {
					desc.push_str(&format!("{label}: {}\n\n", capitalize_each(&val)));
				}
			}
			if let Some(alt) = doc.select_first(".manga-titles h2").and_then(|el| el.text()) {
				let trimmed = alt.trim();
				if !trimmed.is_empty() {
					let lines: Vec<String> = trimmed
						.split('|')
						.map(|s| format!("- {}", s.trim()))
						.collect();
					desc.push_str(&format!("Alternative Titles:\n{}\n\n", lines.join("\n")));
				}
			}
			if let Some(up) = &uploaded_str {
				desc.push_str(&format!("Uploaded: {up}\n\n"));
			}
			if let Some(pages_el) = doc.select_first(".items-center:contains(pages:)") {
				if let Some(t) = pages_el.text() {
					let trimmed = t.trim();
					if !trimmed.is_empty() {
						desc.push_str(trimmed);
					}
				}
			}

			let desc_trimmed = desc.trim();
			manga.description = if desc_trimmed.is_empty() {
				None
			} else {
				Some(String::from(desc_trimmed))
			};
			manga.status = MangaStatus::Completed;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::RightToLeft;
			manga.url = Some(url.clone());
		}

		if needs_chapters {
			let date_uploaded = uploaded_str.as_deref().and_then(parse_english_datetime);
			let scanlators = scanlator.map(|s| vec![s]);

			let mut chapters: Vec<Chapter> = Vec::new();
			if let Some(collection) = doc.select_first("div.collection-listing > div") {
				if let Some(items) = collection.select("div.manga-item") {
					for item in items {
						let Some(link) = item.select_first("a.manga-item__link") else {
							continue;
						};
						let Some(href) = link.attr("href") else {
							continue;
						};
						let Some(chap_key) = extract_slug(&href) else {
							continue;
						};
						let chap_num = item
							.select_first("div.collection-badge")
							.and_then(|el| el.text())
							.and_then(|s| s.trim().parse::<f32>().ok())
							.unwrap_or(1.0);
						let chap_title = link.text().unwrap_or_default().trim().to_string();
						let num_str = format!("{chap_num}");
						let num_clean = num_str.strip_suffix(".0").unwrap_or(&num_str);
						let title = if chap_title.is_empty() {
							format!("{num_clean}")
						} else {
							format!("{num_clean} - {chap_title}")
						};
						chapters.push(Chapter {
							key: chap_key.clone(),
							title: Some(title),
							chapter_number: Some(chap_num),
							date_uploaded,
							scanlators: scanlators.clone(),
							url: Some(format!("{BASE_URL}/hentai/{chap_key}/")),
							..Default::default()
						});
					}
				}
			}

			if chapters.is_empty() {
				let title_text = doc
					.select_first("div.manga-titles h1")
					.and_then(|el| el.text())
					.map(|s| s.trim().to_string())
					.filter(|s| !s.is_empty())
					.unwrap_or_else(|| String::from("Chapter"));
				chapters.push(Chapter {
					key: manga.key.clone(),
					title: Some(format!("1 - {title_text}")),
					chapter_number: Some(1.0),
					date_uploaded,
					scanlators,
					url: Some(url),
					..Default::default()
				});
			} else {
				chapters.sort_by(|a, b| {
					b.chapter_number
						.unwrap_or(0.0)
						.partial_cmp(&a.chapter_number.unwrap_or(0.0))
						.unwrap_or(core::cmp::Ordering::Equal)
				});
			}

			manga.chapters = Some(chapters);
		}

		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let key = if chapter.key.is_empty() {
			&manga.key
		} else {
			&chapter.key
		};
		let url = format!("{BASE_URL}/hentai/{key}/english/p/1/");
		let doc = Request::get(&url)?.html()?;

		let extra_data = doc
			.select_first("[id=single-chapter-js-extra]")
			.and_then(|el| el.data())
			.ok_or_else(|| AidokuError::message("Missing chapter extra data"))?;
		let extra_json = extract_extra_json(&extra_data)
			.ok_or_else(|| AidokuError::message("Failed to extract chapter extra JSON"))?;
		let base_dto: ImageBaseUrlDto = serde_json::from_str(extra_json)
			.map_err(|_| AidokuError::message("Failed to parse baseUrl JSON"))?;
		let page_base = base_dto.base_url.trim_end_matches('/');

		let before_data = doc
			.select_first("[id=single-chapter-js-before]")
			.and_then(|el| el.data())
			.ok_or_else(|| {
				AidokuError::message("Failed to find page list. Non-English entries are not supported.")
			})?;
		let b64 = extract_pages_b64(&before_data).ok_or_else(|| {
			AidokuError::message("Failed to find page list. Non-English entries are not supported.")
		})?;
		let decoded = decode_base64(b64)
			.ok_or_else(|| AidokuError::message("Failed to decode base64 page list"))?;
		let pages_dto: PagesDto = serde_json::from_slice(&decoded)
			.map_err(|_| AidokuError::message("Failed to parse decoded page list"))?;

		Ok(pages_dto
			.data
			.chapter
			.images
			.into_iter()
			.map(|img| {
				let src = img.src.trim_start_matches('/');
				Page {
					content: PageContent::url(format!("{page_base}/{src}")),
					..Default::default()
				}
			})
			.collect())
	}
}

impl ListingProvider for HentaiRead {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let page_path = if page <= 1 {
			String::new()
		} else {
			format!("page/{page}/")
		};
		let sort = match listing.id.as_str() {
			"popular" => "views",
			_ => "new",
		};
		let url = format!("{BASE_URL}/hentai/{page_path}?sortby={sort}");
		let doc = Request::get(&url)?.html()?;
		Ok(parse_manga_list(&doc))
	}
}

impl Home for HentaiRead {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular_doc = Request::get(format!("{BASE_URL}/hentai/?sortby=views"))?.html()?;
		let latest_doc = Request::get(format!("{BASE_URL}/hentai/?sortby=new"))?.html()?;

		let popular_entries = parse_manga_list(&popular_doc)
			.entries
			.into_iter()
			.map(Into::into)
			.collect();
		let latest_entries = parse_manga_list(&latest_doc)
			.entries
			.into_iter()
			.map(Into::into)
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

impl DynamicFilters for HentaiRead {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let sort_opts: Vec<Cow<'static, str>> =
			SORT_OPTIONS.iter().map(|(n, _)| Cow::Borrowed(*n)).collect();
		let type_opts: Vec<Cow<'static, str>> =
			TYPES.iter().map(|(n, _)| Cow::Borrowed(*n)).collect();
		let type_ids: Vec<Cow<'static, str>> =
			TYPES.iter().map(|(_, id)| Cow::Borrowed(*id)).collect();

		Ok(vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort by")),
				can_ascend: true,
				options: sort_opts,
				default: Some(SortFilterDefault {
					index: 0,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
			MultiSelectFilter {
				id: Cow::Borrowed("types"),
				title: Some(Cow::Borrowed("Types")),
				options: type_opts,
				ids: Some(type_ids.clone()),
				default_included: Some(type_ids),
				..Default::default()
			}
			.into(),
			Filter::note("Separate tags with commas (,). Prepend with dash (-) to exclude (Only for Tags)."),
			TextFilter {
				id: Cow::Borrowed("manga_tag"),
				title: Some(Cow::Borrowed("Tags")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("artist"),
				title: Some(Cow::Borrowed("Artists")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("circle"),
				title: Some(Cow::Borrowed("Circles")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("character"),
				title: Some(Cow::Borrowed("Characters")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("collection"),
				title: Some(Cow::Borrowed("Collections")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("scanlator"),
				title: Some(Cow::Borrowed("Scanlators")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("convention"),
				title: Some(Cow::Borrowed("Conventions")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("uploaded"),
				title: Some(Cow::Borrowed("Uploaded")),
				placeholder: Some(Cow::Borrowed(">2024")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("pages"),
				title: Some(Cow::Borrowed("Pages")),
				placeholder: Some(Cow::Borrowed(">20")),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for HentaiRead {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("hentairead.com") {
			return Ok(None);
		}
		if let Some(slug) = extract_slug(&url) {
			return Ok(Some(DeepLinkResult::Manga { key: slug }));
		}
		Ok(None)
	}
}

fn parse_manga_list(doc: &Document) -> MangaPageResult {
	let mut entries = Vec::new();
	if let Some(items) = doc.select(".manga-item") {
		for item in items {
			let Some(link) = item.select_first("a.manga-item__link") else {
				continue;
			};
			let Some(href) = link.attr("href") else {
				continue;
			};
			let Some(key) = extract_slug(&href) else {
				continue;
			};
			let title = link
				.own_text()
				.or_else(|| link.text())
				.unwrap_or_else(|| key.clone());
			let cover = item.select_first("img").and_then(|el| img_attr(&el));

			entries.push(Manga {
				key,
				title: title.trim().to_string(),
				cover,
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}

	let has_next_page = doc.select_first("a[rel=next]").is_some();

	MangaPageResult {
		entries,
		has_next_page,
	}
}

fn get_tag_id(tag: &str, filter_type: &str) -> Result<Option<i32>> {
	let taxonomy = if filter_type == "artist" {
		"manga_artist"
	} else {
		filter_type
	};
	let url = format!(
		"{BASE_URL}/wp-admin/admin-ajax.php?action=search_manga_terms&search={}&taxonomy={}",
		encode_uri_component(tag),
		encode_uri_component(taxonomy)
	);
	let resp = Request::get(&url)?.string()?;
	let parsed: TagResults = serde_json::from_str(&resp)
		.map_err(|_| AidokuError::message("Failed to parse tag search response"))?;
	Ok(parsed
		.results
		.into_iter()
		.find(|r| r.text.eq_ignore_ascii_case(tag))
		.map(|r| r.id))
}

fn parse_page_range(query: &str) -> (i32, i32) {
	let min_pages = 1;
	let max_pages = 9999;
	let digits: String = query.chars().filter(|c| c.is_ascii_digit()).collect();
	let Ok(num) = digits.parse::<i32>() else {
		return (min_pages, max_pages);
	};
	if num < 0 {
		return (min_pages, max_pages);
	}
	let limited = |n: i32| n.clamp(min_pages, max_pages);
	let mut chars = query.chars();
	let first = chars.next();
	let second = chars.next();
	match first {
		Some('<') => (1, if second == Some('=') { limited(num) } else { limited(num + 1) }),
		Some('>') => (limited(if second == Some('=') { num } else { num + 1 }), max_pages),
		Some('=') => match second {
			Some('>') => (limited(num), max_pages),
			Some('<') => (1, limited(max_pages)),
			_ => (limited(num), limited(num)),
		},
		_ => (limited(num), limited(num)),
	}
}

fn extract_slug(url: &str) -> Option<String> {
	let idx = url.find("/hentai/")?;
	let rest = &url[idx + "/hentai/".len()..];
	let slug = rest.split(['/', '?', '#']).next().unwrap_or_default();
	if slug.is_empty() {
		None
	} else {
		Some(slug.to_string())
	}
}

fn img_attr(el: &Element) -> Option<String> {
	let raw = el
		.attr("data-src")
		.or_else(|| el.attr("data-lazy-src"))
		.or_else(|| {
			el.attr("srcset").map(|s| {
				s.split(' ')
					.next()
					.unwrap_or_default()
					.trim_end_matches(',')
					.to_string()
			})
		})
		.or_else(|| el.attr("data-cfsrc"))
		.or_else(|| el.attr("src"))?;

	let trimmed = raw.trim();
	if trimmed.is_empty() {
		None
	} else {
		Some(make_absolute(trimmed))
	}
}

fn make_absolute(url: &str) -> String {
	if url.starts_with("//") {
		format!("https:{url}")
	} else if url.starts_with('/') {
		format!("{BASE_URL}{url}")
	} else {
		url.to_string()
	}
}

fn extract_vec(doc: &Document, selector: &str) -> Vec<String> {
	let mut out = Vec::new();
	if let Some(els) = doc.select(selector) {
		for el in els {
			if let Some(t) = el.text() {
				let trimmed = t.trim();
				if !trimmed.is_empty() {
					out.push(trimmed.to_string());
				}
			}
		}
	}
	out
}

fn extract_texts(doc: &Document, selector: &str) -> Option<String> {
	let vals = extract_vec(doc, selector);
	if vals.is_empty() {
		None
	} else {
		Some(vals.join(", "))
	}
}

fn capitalize_each(s: &str) -> String {
	s.split(' ')
		.map(|word| {
			let mut chars = word.chars();
			match chars.next() {
				None => String::new(),
				Some(first) => {
					let mut out = String::new();
					for c in first.to_uppercase() {
						out.push(c);
					}
					out.push_str(chars.as_str());
					out
				}
			}
		})
		.collect::<Vec<_>>()
		.join(" ")
}

fn extract_extra_json(data: &str) -> Option<&str> {
	let idx = data.find("= {")?;
	let rest = &data[idx + 2..];
	let end = rest.find(';')?;
	Some(rest[..end].trim().trim_end_matches(')'))
}

fn extract_pages_b64(data: &str) -> Option<&str> {
	let idx = data.find("'ey").or_else(|| data.find("\"ey"))?;
	let quote = data.as_bytes()[idx] as char;
	let rest = &data[idx + 1..];
	let end = rest.find(quote)?;
	Some(&rest[..end])
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
	let mut out = Vec::with_capacity(input.len() * 3 / 4);
	let mut buf: u32 = 0;
	let mut bits: u8 = 0;

	for b in input.bytes() {
		if b == b'=' || b.is_ascii_whitespace() {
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
		}
	}
	Some(out)
}

fn parse_english_datetime(s: &str) -> Option<i64> {
	// Format: "MMMM d, yyyy h:mm a"
	let s = s.trim();
	let (month_str, rest) = s.split_once(' ')?;
	let month: i64 = match month_str.to_lowercase().as_str() {
		"january" => 1,
		"february" => 2,
		"march" => 3,
		"april" => 4,
		"may" => 5,
		"june" => 6,
		"july" => 7,
		"august" => 8,
		"september" => 9,
		"october" => 10,
		"november" => 11,
		"december" => 12,
		_ => return None,
	};
	let (day_str, rest) = rest.trim_start().split_once(',')?;
	let day: i64 = day_str.trim().parse().ok()?;
	let mut parts = rest.split_whitespace();
	let year: i64 = parts.next()?.parse().ok()?;
	let time_str = parts.next()?;
	let am_pm = parts.next()?;
	let (h_str, m_str) = time_str.split_once(':')?;
	let mut hour: i64 = h_str.parse().ok()?;
	let minute: i64 = m_str.parse().ok()?;
	if am_pm.eq_ignore_ascii_case("pm") && hour < 12 {
		hour += 12;
	} else if am_pm.eq_ignore_ascii_case("am") && hour == 12 {
		hour = 0;
	}

	let y = if month <= 2 { year - 1 } else { year };
	let era = if y >= 0 { y } else { y - 399 } / 400;
	let yoe = y - era * 400;
	let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	let days = era * 146097 + doe - 719468;
	Some(days * 86400 + hour * 3600 + minute * 60)
}

register_source!(
	HentaiRead,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
