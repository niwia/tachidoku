#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter,
	FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind,
	ListingProvider, Manga, MangaPageResult, MangaStatus, MultiSelectFilter, Page, PageContent,
	Result, SelectFilter, Source, TextFilter, UpdateStrategy, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		defaults::{DefaultValue, defaults_get, defaults_set},
		html::{Document, Element},
		net::{Request, Response, TimeUnit, set_rate_limit},
	},
	prelude::*,
};

const BASE_URL: &str = "https://akuma.moe";
const WELL_KNOWN_URL: &str = "https://check.ddos-guard.net/check.js";

struct Akuma;

impl Source for Akuma {
	fn new() -> Self {
		set_rate_limit(2, 1, TimeUnit::Seconds);
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let mut terms: Vec<String> = Vec::new();
		if let Some(q) = query {
			let trimmed = q.trim();
			if !trimmed.is_empty() {
				terms.push(String::from(trimmed));
			}
		}

		if let Some(lang) = get_akuma_lang() {
			terms.push(format!("language:{lang}$"));
		}

		for filter in filters {
			match filter {
				FilterValue::Text { id, value } => {
					for part in value.split(',') {
						let trimmed = part.trim();
						if trimmed.is_empty() {
							continue;
						}
						let (exclude, clean) = if let Some(rest) = trimmed.strip_prefix('-') {
							(true, rest.replace('-', ""))
						} else {
							(false, trimmed.replace('-', ""))
						};
						let clean = clean.trim();
						if clean.is_empty() {
							continue;
						}
						if exclude {
							terms.push(format!("-{id}:\"{clean}\""));
						} else {
							terms.push(format!("{id}:\"{clean}\""));
						}
					}
				}
				FilterValue::Select { id, value } if id == "option" => {
					if !value.is_empty() {
						terms.push(format!("opt:{value}"));
					}
				}
				FilterValue::MultiSelect {
					id,
					included,
					excluded,
				} if id == "category" => {
					for cat in included {
						terms.push(format!("category:\"{cat}\""));
					}
					for cat in excluded {
						terms.push(format!("-category:\"{cat}\""));
					}
				}
				_ => {}
			}
		}

		let encoded_q = encode_uri_component(&terms.join(" "));
		let url = if page <= 1 {
			defaults_set("next_cursor", DefaultValue::String(String::new()));
			format!("{BASE_URL}/?q={encoded_q}")
		} else {
			let cursor = defaults_get::<String>("next_cursor").unwrap_or_default();
			if cursor.is_empty() {
				return Ok(MangaPageResult {
					entries: Vec::new(),
					has_next_page: false,
				});
			}
			format!(
				"{BASE_URL}/?cursor={}&q={encoded_q}",
				encode_uri_component(&cursor)
			)
		};

		let doc = post_search(&url)?;
		parse_search(&doc)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let url = format!("{BASE_URL}/g/{}", manga.key);
		let doc = ddg_get_html(&url)?;

		if needs_details {
			if let Some(title) = doc.select_first(".entry-title").and_then(|el| el.text()) {
				let cleaned = title.replace('"', "").trim().to_string();
				if !cleaned.is_empty() {
					manga.title = cleaned;
				}
			}
			if let Some(cover) = doc
				.select_first(".img-thumbnail")
				.and_then(|el| img_src(&el))
			{
				manga.cover = Some(cover);
			}

			let groups = collect_texts(&doc, ".group~.value");
			let artists = collect_texts(&doc, ".artist~.value");
			manga.authors = if groups.is_empty() {
				None
			} else {
				Some(groups)
			};
			manga.artists = if artists.is_empty() {
				None
			} else {
				Some(artists)
			};

			let mut tags = Vec::new();
			for t in collect_texts(&doc, ".male~.value") {
				tags.push(format!("{t} ♂"));
			}
			for t in collect_texts(&doc, ".female~.value") {
				tags.push(format!("{t} ♀"));
			}
			for t in collect_texts(&doc, ".other~.value") {
				tags.push(format!("{t} ◊"));
			}
			manga.tags = if tags.is_empty() { None } else { Some(tags) };

			manga.description = build_description(&doc);
			manga.status = MangaStatus::Unknown;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::RightToLeft;
			manga.update_strategy = UpdateStrategy::Never;
			manga.url = Some(url.clone());
		}

		if needs_chapters {
			let date_uploaded = doc
				.select_first(".date .value>time")
				.and_then(|el| el.text())
				.and_then(|s| parse_date(&s));

			manga.chapters = Some(vec![Chapter {
				key: manga.key.clone(),
				title: Some(String::from("Chapter")),
				chapter_number: Some(1.0),
				date_uploaded,
				url: Some(format!("{BASE_URL}/g/{}/1", manga.key)),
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
		let first_url = format!("{BASE_URL}/g/{key}/1");
		let first_doc = ddg_get_html(&first_url)?;

		let total_pages: usize = first_doc
			.select(".nav-select option")
			.and_then(|els| els.last())
			.and_then(|el| el.attr("value"))
			.and_then(|v| v.trim().parse().ok())
			.unwrap_or(0);

		if total_pages == 0 {
			return Ok(Vec::new());
		}

		let mut pages = Vec::with_capacity(total_pages);
		if let Some(img) = first_doc
			.select_first(".entry-content img")
			.and_then(|el| img_src(&el))
		{
			pages.push(Page {
				content: PageContent::url(img),
				..Default::default()
			});
		}

		if total_pages > 1 {
			let cookie = defaults_get::<String>("ddg2_cookie").unwrap_or_default();
			let mut reqs = Vec::with_capacity(total_pages - 1);
			for i in 2..=total_pages {
				let page_url = format!("{BASE_URL}/g/{key}/{i}");
				let mut req = Request::get(&page_url)?;
				if !cookie.is_empty() {
					req = req.header("Cookie", &format!("__ddg2_={cookie}"));
				}
				reqs.push(req);
			}
			let responses = Request::send_all(reqs);
			for (idx, resp_res) in responses.into_iter().enumerate() {
				let page_num = idx + 2;
				let img = match resp_res {
					Ok(resp) if resp.status_code() == 200 => resp
						.get_html()
						.ok()
						.and_then(|d| d.select_first(".entry-content img"))
						.and_then(|el| img_src(&el)),
					_ => ddg_get_html(&format!("{BASE_URL}/g/{key}/{page_num}"))
						.ok()
						.and_then(|d| d.select_first(".entry-content img"))
						.and_then(|el| img_src(&el)),
				};
				if let Some(u) = img {
					pages.push(Page {
						content: PageContent::url(u),
						..Default::default()
					});
				}
			}
		}

		Ok(pages)
	}
}

impl ListingProvider for Akuma {
	fn get_manga_list(&self, _listing: Listing, page: i32) -> Result<MangaPageResult> {
		self.get_search_manga_list(None, page, Vec::new())
	}
}

impl Home for Akuma {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular = self
			.get_search_manga_list(None, 1, Vec::new())?
			.entries
			.into_iter()
			.map(|m| m.into())
			.collect();

		Ok(HomeLayout {
			components: vec![HomeComponent {
				title: Some(String::from("Popular")),
				subtitle: None,
				value: HomeComponentValue::Scroller {
					entries: popular,
					listing: Some(Listing {
						id: String::from("popular"),
						name: String::from("Popular"),
						kind: ListingKind::Default,
					}),
				},
			}],
		})
	}
}

impl DynamicFilters for Akuma {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		Ok(vec![
			Filter::note("Separate tags with commas (,)\nPrepend with dash (-) to exclude"),
			TextFilter {
				id: Cow::Borrowed("female"),
				title: Some(Cow::Borrowed("Female Tags")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("male"),
				title: Some(Cow::Borrowed("Male Tags")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("other"),
				title: Some(Cow::Borrowed("Other Tags")),
				..Default::default()
			}
			.into(),
			MultiSelectFilter {
				id: Cow::Borrowed("category"),
				title: Some(Cow::Borrowed("Categories")),
				is_genre: true,
				can_exclude: true,
				options: vec![
					Cow::Borrowed("Doujinshi"),
					Cow::Borrowed("Manga"),
					Cow::Borrowed("Image Set"),
					Cow::Borrowed("Artist CG"),
					Cow::Borrowed("Game CG"),
					Cow::Borrowed("Western"),
					Cow::Borrowed("Non-H"),
					Cow::Borrowed("Cosplay"),
					Cow::Borrowed("Misc"),
				],
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("group"),
				title: Some(Cow::Borrowed("Groups")),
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
				id: Cow::Borrowed("parody"),
				title: Some(Cow::Borrowed("Parody")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("character"),
				title: Some(Cow::Borrowed("Characters")),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("option"),
				title: Some(Cow::Borrowed("Options")),
				options: vec![
					Cow::Borrowed("None"),
					Cow::Borrowed("Favorited only"),
					Cow::Borrowed("Read only"),
					Cow::Borrowed("Commented only"),
				],
				ids: Some(vec![
					Cow::Borrowed(""),
					Cow::Borrowed("favorited"),
					Cow::Borrowed("read"),
					Cow::Borrowed("commented"),
				]),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for Akuma {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("akuma.moe") {
			return Ok(None);
		}
		if let Some(after) = url.split("/g/").nth(1) {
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

fn ddg_get_html(url: &str) -> Result<Document> {
	let cookie = defaults_get::<String>("ddg2_cookie").unwrap_or_default();
	let mut req = Request::get(url)?;
	if !cookie.is_empty() {
		req = req.header("Cookie", &format!("__ddg2_={cookie}"));
	}
	let resp = req.send()?;
	if is_ddos_guard(&resp) {
		if let Some(new_cookie) = fetch_ddg_cookie() {
			let retry = Request::get(url)?
				.header("Cookie", &format!("__ddg2_={new_cookie}"))
				.send()?;
			return Ok(retry.get_html()?);
		}
	}
	Ok(resp.get_html()?)
}

fn post_search(url: &str) -> Result<Document> {
	let token = get_csrf_token()?;
	let cookie = defaults_get::<String>("ddg2_cookie").unwrap_or_default();
	let mut req = Request::post(url)?
		.header("X-Requested-With", "XMLHttpRequest")
		.header("X-CSRF-TOKEN", &token)
		.header("Content-Type", "application/x-www-form-urlencoded")
		.body("view=3");
	if !cookie.is_empty() {
		req = req.header("Cookie", &format!("__ddg2_={cookie}"));
	}
	let mut resp = req.send()?;

	if is_ddos_guard(&resp) {
		if let Some(new_cookie) = fetch_ddg_cookie() {
			resp = Request::post(url)?
				.header("X-Requested-With", "XMLHttpRequest")
				.header("X-CSRF-TOKEN", &token)
				.header("Content-Type", "application/x-www-form-urlencoded")
				.header("Cookie", &format!("__ddg2_={new_cookie}"))
				.body("view=3")
				.send()?;
		}
	}

	if resp.status_code() == 419 {
		defaults_set("csrf_token", DefaultValue::String(String::new()));
		let new_token = get_csrf_token()?;
		let cookie = defaults_get::<String>("ddg2_cookie").unwrap_or_default();
		let mut retry = Request::post(url)?
			.header("X-Requested-With", "XMLHttpRequest")
			.header("X-CSRF-TOKEN", &new_token)
			.header("Content-Type", "application/x-www-form-urlencoded")
			.body("view=3");
		if !cookie.is_empty() {
			retry = retry.header("Cookie", &format!("__ddg2_={cookie}"));
		}
		resp = retry.send()?;
	}

	Ok(resp.get_html()?)
}

fn get_csrf_token() -> Result<String> {
	if let Some(token) = defaults_get::<String>("csrf_token") {
		if !token.is_empty() {
			return Ok(token);
		}
	}
	let doc = ddg_get_html(BASE_URL)?;
	let token = doc
		.select_first("head meta[name*=csrf-token]")
		.and_then(|el| el.attr("content"))
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty())
		.ok_or_else(|| AidokuError::message("Unable to find CSRF token"))?;

	defaults_set("csrf_token", DefaultValue::String(token.clone()));
	Ok(token)
}

fn is_ddos_guard(resp: &Response) -> bool {
	if resp.status_code() != 403 {
		return false;
	}
	resp.get_header("server")
		.map(|s| s.to_lowercase().contains("ddos-guard"))
		.unwrap_or(false)
}

fn fetch_ddg_cookie() -> Option<String> {
	let check_js = Request::get(WELL_KNOWN_URL).ok()?.string().ok()?;
	let well_known = check_js.split('\'').nth(1)?;
	if well_known.is_empty() {
		return None;
	}
	let check_url = format!("{BASE_URL}{well_known}");
	let resp = Request::get(&check_url).ok()?.send().ok()?;
	let set_cookie = resp.get_header("set-cookie")?;
	let val = set_cookie
		.split(';')
		.find_map(|part| part.trim().strip_prefix("__ddg2_="))?
		.trim()
		.to_string();
	if val.is_empty() {
		return None;
	}
	defaults_set("ddg2_cookie", DefaultValue::String(val.clone()));
	Some(val)
}

fn parse_search(doc: &Document) -> Result<MangaPageResult> {
	let body_text = doc
		.select_first("body")
		.and_then(|el| el.text())
		.unwrap_or_default();
	if body_text.contains("Max keywords of 3 exceeded.") {
		return Err(AidokuError::message("Login required for more than 3 filters"));
	} else if body_text.contains("Max keywords of 8 exceeded.") {
		return Err(AidokuError::message("Only max of 8 filters are allowed"));
	}

	let mut entries = Vec::new();
	if let Some(items) = doc.select(".post-loop li") {
		for item in items {
			let Some(href) = item.select_first("a").and_then(|el| el.attr("href")) else {
				continue;
			};
			let Some(key) = extract_gallery_id(&href) else {
				continue;
			};
			let title = item
				.select_first(".overlay-title")
				.and_then(|el| el.text())
				.map(|s| s.replace('"', "").trim().to_string())
				.filter(|s| !s.is_empty())
				.unwrap_or_else(|| format!("Gallery {key}"));
			let cover = item.select_first("img").and_then(|el| img_src(&el));

			entries.push(Manga {
				key,
				title,
				cover,
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}

	let next_cursor = doc
		.select_first(".page-item a[rel*=next]")
		.and_then(|el| el.attr("href"))
		.and_then(|href| extract_query_param(&href, "cursor"))
		.unwrap_or_default();

	let has_next_page = !next_cursor.is_empty();
	defaults_set("next_cursor", DefaultValue::String(next_cursor));

	Ok(MangaPageResult {
		entries,
		has_next_page,
	})
}

fn extract_gallery_id(href: &str) -> Option<String> {
	let after = href.split("/g/").nth(1)?;
	let id = after.split(&['/', '?', '#'][..]).next()?;
	if id.is_empty() {
		None
	} else {
		Some(String::from(id))
	}
}

fn extract_query_param(url: &str, key: &str) -> Option<String> {
	let query = url.split('?').nth(1)?;
	for pair in query.split('&') {
		if let Some((k, v)) = pair.split_once('=') {
			if k == key && !v.is_empty() {
				return Some(String::from(v));
			}
		}
	}
	None
}

fn img_src(el: &Element) -> Option<String> {
	let raw = el
		.attr("data-src")
		.or_else(|| el.attr("src"))?;
	let trimmed = raw.trim();
	if trimmed.is_empty() {
		return None;
	}
	if trimmed.starts_with("//") {
		Some(format!("https:{trimmed}"))
	} else if trimmed.starts_with('/') {
		Some(format!("{BASE_URL}{trimmed}"))
	} else {
		Some(String::from(trimmed))
	}
}

fn collect_texts(doc: &Document, selector: &str) -> Vec<String> {
	let mut out = Vec::new();
	if let Some(els) = doc.select(selector) {
		for el in els {
			if let Some(t) = el.text() {
				let trimmed = t.trim();
				if !trimmed.is_empty() {
					out.push(String::from(trimmed));
				}
			}
		}
	}
	out
}

fn build_description(doc: &Document) -> Option<String> {
	let mut parts = Vec::new();
	let en_title = doc
		.select_first(".entry-title")
		.and_then(|el| el.text())
		.unwrap_or_default();
	let jp_title = doc
		.select_first(".entry-title+span")
		.and_then(|el| el.text())
		.unwrap_or_default();
	if !en_title.trim().is_empty() || !jp_title.trim().is_empty() {
		parts.push(format!(
			"Full English and Japanese title:\n{}\n{}",
			en_title.trim(),
			jp_title.trim()
		));
	}

	let langs = collect_texts(doc, ".language~.value");
	if !langs.is_empty() {
		parts.push(format!("Language: {}", langs.join(", ")));
	}
	if let Some(pages) = doc.select_first(".pages .value").and_then(|el| el.text()) {
		let p = pages.trim();
		if !p.is_empty() {
			parts.push(format!("Pages: {p}"));
		}
	}
	if let Some(date) = doc
		.select_first(".date .value>time")
		.and_then(|el| el.text())
	{
		let d = date.trim();
		if !d.is_empty() {
			parts.push(format!("Upload Date: {} UTC", d.replace(' ', ", ")));
		}
	}
	let cat = doc
		.select_first(".info-list .value")
		.and_then(|el| el.text())
		.unwrap_or_else(|| String::from("Unknown"));
	parts.push(format!("Categories: {}", cat.trim()));

	let parodies = collect_texts(doc, ".parody~.value");
	if !parodies.is_empty() {
		parts.push(format!("Parodies: {}", parodies.join(", ")));
	}
	let characters = collect_texts(doc, ".character~.value");
	if !characters.is_empty() {
		parts.push(format!("Characters: {}", characters.join(", ")));
	}

	if parts.is_empty() {
		None
	} else {
		Some(parts.join("\n"))
	}
}

fn get_akuma_lang() -> Option<&'static str> {
	let langs = defaults_get::<Vec<String>>("languages")?;
	let code = langs.first().map(String::as_str)?;
	match code {
		"en" => Some("english"),
		"id" => Some("indonesian"),
		"jv" => Some("javanese"),
		"ca" => Some("catalan"),
		"cs" => Some("czech"),
		"da" => Some("danish"),
		"de" => Some("german"),
		"et" => Some("estonian"),
		"es" => Some("spanish"),
		"eo" => Some("esperanto"),
		"fr" => Some("french"),
		"it" => Some("italian"),
		"hi" => Some("hindi"),
		"hu" => Some("hungarian"),
		"nl" => Some("dutch"),
		"pl" => Some("polish"),
		"pt" => Some("portuguese"),
		"vi" => Some("vietnamese"),
		"tr" => Some("turkish"),
		"ru" => Some("russian"),
		"uk" => Some("ukrainian"),
		"ar" => Some("arabic"),
		"ko" => Some("korean"),
		"zh" => Some("chinese"),
		"ja" => Some("japanese"),
		_ => None,
	}
}

fn parse_date(s: &str) -> Option<i64> {
	// Format: "yyyy-MM-dd HH:mm"
	let trimmed = s.trim();
	if trimmed.len() < 16 {
		return None;
	}
	let year: i64 = trimmed[0..4].parse().ok()?;
	let month: i64 = trimmed[5..7].parse().ok()?;
	let day: i64 = trimmed[8..10].parse().ok()?;
	let hour: i64 = trimmed[11..13].parse().ok()?;
	let min: i64 = trimmed[14..16].parse().ok()?;
	Some(days_from_civil(year, month, day) * 86400 + hour * 3600 + min * 60)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
	let y = if m <= 2 { y - 1 } else { y };
	let era = if y >= 0 { y } else { y - 399 } / 400;
	let yoe = y - era * 400;
	let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	era * 146097 + doe - 719468
}

register_source!(
	Akuma,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
