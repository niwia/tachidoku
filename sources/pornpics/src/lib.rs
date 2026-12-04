#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter,
	FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind,
	ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, SelectFilter,
	SortFilter, SortFilterDefault, Source, UpdateStrategy, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		defaults::defaults_get,
		html::Document,
		net::Request,
	},
	prelude::*,
};
use serde::Deserialize;

const BASE_URL: &str = "https://www.pornpics.com";
const QUERY_PAGE_SIZE: usize = 20;
const MANGA_SELECTOR: &str = "#main li.thumbwook > a.rel-link";

#[derive(Deserialize)]
struct MangaDto {
	desc: String,
	g_url: String,
	t_url: String,
}

impl MangaDto {
	fn title(&self) -> String {
		let trimmed = self.g_url.trim_end_matches('/');
		let id = trimmed
			.rsplit('-')
			.next()
			.filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
			.unwrap_or("");
		let stripped = self.desc.strip_suffix(id).unwrap_or(&self.desc).trim();
		if stripped.is_empty() {
			slug_to_title(&self.g_url)
		} else {
			stripped.to_string()
		}
	}

	fn into_manga(self) -> Manga {
		let title = self.title();
		let key = strip_domain(&self.g_url);
		let cover = abs_url(&self.t_url);
		Manga {
			key,
			title,
			cover: Some(cover),
			content_rating: ContentRating::NSFW,
			..Default::default()
		}
	}
}

fn slug_to_title(url: &str) -> String {
	let slug = url.trim_end_matches('/').rsplit('/').next().unwrap_or("");
	let mut words = Vec::new();
	for part in slug.split('-') {
		if part.is_empty() || part.chars().all(|c| c.is_ascii_digit()) {
			continue;
		}
		if words.is_empty() {
			let mut chars = part.chars();
			if let Some(first) = chars.next() {
				let mut s = String::new();
				for c in first.to_uppercase() {
					s.push(c);
				}
				s.push_str(chars.as_str());
				words.push(s);
			}
		} else {
			words.push(part.to_string());
		}
	}
	words.join(" ")
}

fn strip_domain(url: &str) -> String {
	let path = if let Some(rest) = url.strip_prefix("https://www.pornpics.com") {
		rest
	} else if let Some(rest) = url.strip_prefix("http://www.pornpics.com") {
		rest
	} else if let Some(rest) = url.strip_prefix("https://pornpics.com") {
		rest
	} else if let Some(rest) = url.strip_prefix("http://pornpics.com") {
		rest
	} else {
		url
	};
	if path.starts_with('/') {
		path.to_string()
	} else {
		format!("/{path}")
	}
}

fn abs_url(url: &str) -> String {
	if url.starts_with("http://") || url.starts_with("https://") {
		url.to_string()
	} else if url.starts_with("//") {
		format!("https:{url}")
	} else if url.starts_with('/') {
		format!("{BASE_URL}{url}")
	} else {
		format!("{BASE_URL}/{url}")
	}
}

fn selected_language() -> (&'static str, String) {
	let lang = defaults_get::<Vec<String>>("languages")
		.and_then(|v| v.into_iter().next())
		.unwrap_or_else(|| String::from("en"));
	let site_lang: &'static str = match lang.as_str() {
		"zh" => "zh",
		"es" => "es",
		"de" => "de",
		"fr" => "fr",
		"it" => "it",
		"ru" => "ru",
		"ja" => "jp",
		_ => "en",
	};
	let lang_path = if site_lang == "en" {
		String::new()
	} else {
		format!("/{site_lang}")
	};
	(site_lang, lang_path)
}

fn pp_get(url: &str) -> Result<Request> {
	Ok(Request::get(url)?.header("Cookie", "pp_lang="))
}

fn fetch_json_mangas(url: &str) -> Result<MangaPageResult> {
	let data = pp_get(url)?.data()?;
	let dtos: Vec<MangaDto> = serde_json::from_slice(&data)
		.map_err(|e| AidokuError::message(format!("JSON parse error: {e}")))?;
	let has_next_page = dtos.len() >= QUERY_PAGE_SIZE;
	let entries = dtos.into_iter().map(MangaDto::into_manga).collect();
	Ok(MangaPageResult {
		entries,
		has_next_page,
	})
}

fn parse_html_mangas(doc: &Document) -> MangaPageResult {
	let mut entries = Vec::new();
	if let Some(items) = doc.select(MANGA_SELECTOR) {
		for item in items {
			let Some(href) = item.attr("href") else {
				continue;
			};
			let img = item.select_first("img");
			let title = img
				.as_ref()
				.and_then(|el| el.attr("alt"))
				.unwrap_or_default();
			let cover = img
				.as_ref()
				.and_then(|el| el.attr("data-src").or_else(|| el.attr("src")))
				.map(|s| abs_url(&s));
			entries.push(Manga {
				key: strip_domain(&href),
				title,
				cover,
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}
	let has_next_page = entries.len() >= QUERY_PAGE_SIZE;
	MangaPageResult {
		entries,
		has_next_page,
	}
}

fn get_mangas_page(page: i32, popular: bool) -> Result<MangaPageResult> {
	let (site_lang, _) = selected_language();
	let period = if popular { 1 } else { 2 };
	let category_id = 2585 + period;
	let offset = (page - 1).max(0) * (QUERY_PAGE_SIZE as i32);
	let url = format!(
		"{BASE_URL}/popular/api/galleries/list/?limit={QUERY_PAGE_SIZE}&offset={offset}&lang={site_lang}&period={period}&category_id={category_id}"
	);
	fetch_json_mangas(&url)
}

fn get_listing_page(path: &str, recent: bool, page: i32) -> Result<MangaPageResult> {
	let clean_path = strip_domain(path);
	let trimmed = clean_path.trim_matches('/');
	let offset = (page - 1).max(0) * (QUERY_PAGE_SIZE as i32);
	let recent_seg = if recent { "recent/" } else { "" };
	let url = if trimmed.is_empty() {
		format!("{BASE_URL}/{recent_seg}?limit={QUERY_PAGE_SIZE}&offset={offset}")
	} else {
		format!("{BASE_URL}/{trimmed}/{recent_seg}?limit={QUERY_PAGE_SIZE}&offset={offset}")
	};
	if page <= 1 {
		let doc = pp_get(&url)?.html()?;
		Ok(parse_html_mangas(&doc))
	} else {
		fetch_json_mangas(&url)
	}
}

fn get_search_page(query: &str, recent: bool, page: i32) -> Result<MangaPageResult> {
	let (site_lang, _) = selected_language();
	let offset = (page - 1).max(0) * (QUERY_PAGE_SIZE as i32);
	let date_param = if recent { "&date=latest" } else { "" };
	let encoded_q = encode_uri_component(query);
	let url = format!(
		"{BASE_URL}/search/srch.php?lang={site_lang}{date_param}&limit={QUERY_PAGE_SIZE}&offset={offset}&q={encoded_q}"
	);
	fetch_json_mangas(&url)
}

fn parse_filter_items(doc: &Document) -> Vec<(String, String)> {
	let mut items = Vec::new();
	if let Some(links) = doc.select("#main-list .list-item:not(.view-all) > a") {
		for el in links {
			let Some(href) = el.attr("href") else {
				continue;
			};
			let name = el
				.attr("title")
				.filter(|s| !s.is_empty())
				.or_else(|| el.text())
				.unwrap_or_default()
				.trim()
				.to_string();
			if !name.is_empty() {
				items.push((name, href));
			}
		}
	}
	items
}

fn build_select_filter(
	id: &'static str,
	title: &'static str,
	mut items: Vec<(String, String)>,
	use_lowercase_name_as_id: bool,
) -> Option<Filter> {
	if items.is_empty() {
		return None;
	}
	items.sort_by(|a, b| a.0.cmp(&b.0));
	let mut options = Vec::with_capacity(items.len());
	let mut ids = Vec::with_capacity(items.len());
	for (name, href) in items {
		let val = if use_lowercase_name_as_id {
			name.to_lowercase()
		} else {
			href
		};
		options.push(Cow::Owned(name));
		ids.push(Cow::Owned(val));
	}
	Some(
		SelectFilter {
			id: Cow::Borrowed(id),
			title: Some(Cow::Borrowed(title)),
			options,
			ids: Some(ids),
			..Default::default()
		}
		.into(),
	)
}

struct PornPics;

impl Source for PornPics {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let query_str = query.unwrap_or_default().trim().to_string();
		let mut recent = false;
		let mut active_type = String::from("none");
		let mut category_val = String::new();
		let mut tag_val = String::new();
		let mut pornstar_val = String::new();
		let mut channel_val = String::new();

		for filter in filters {
			match filter {
				FilterValue::Sort { id, index, .. } if id == "sort" => {
					recent = index == 1;
				}
				FilterValue::Select { id, value } => match id.as_str() {
					"active_type" => active_type = value,
					"category" => category_val = value,
					"tag" => tag_val = value,
					"pornstar" => pornstar_val = value,
					"channel" => channel_val = value,
					_ => {}
				},
				_ => {}
			}
		}

		if !query_str.is_empty() {
			return get_search_page(&query_str, recent, page);
		}

		match active_type.as_str() {
			"category" if !category_val.is_empty() => get_listing_page(&category_val, recent, page),
			"tag" if !tag_val.is_empty() => get_listing_page(&tag_val, recent, page),
			"pornstar" if !pornstar_val.is_empty() => get_search_page(&pornstar_val, recent, page),
			"channel" if !channel_val.is_empty() => get_search_page(&channel_val, recent, page),
			_ => get_mangas_page(page, !recent),
		}
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let key = strip_domain(&manga.key);
		manga.key = key.clone();
		let full_url = abs_url(&key);
		let doc = pp_get(&full_url)?.html()?;

		if needs_details {
			let thumb_el = doc.select_first(MANGA_SELECTOR);
			let img_el = thumb_el.as_ref().and_then(|el| el.select_first("img"));
			let info_el = doc.select_first("div.gallery-info.to-gall-info");

			manga.title = doc
				.select_first(".gallery-title h1")
				.and_then(|el| el.text())
				.map(|s| s.trim().to_string())
				.filter(|s| !s.is_empty())
				.or_else(|| img_el.as_ref().and_then(|el| el.attr("alt")))
				.unwrap_or_else(|| slug_to_title(&key));

			if manga.cover.is_none() {
				manga.cover = img_el
					.as_ref()
					.and_then(|el| el.attr("data-src").or_else(|| el.attr("src")))
					.map(|s| abs_url(&s));
			}

			if let Some(ref info) = info_el {
				if let Some(author_els) = info.select("div.gallery-info__item:nth-child(2) a") {
					let authors: Vec<String> = author_els
						.filter_map(|el| el.text())
						.map(|s| s.trim().to_string())
						.filter(|s| !s.is_empty())
						.collect();
					if !authors.is_empty() {
						manga.authors = Some(authors);
					}
				}
				if let Some(tag_els) = info.select("div.gallery-info__item:not(:nth-child(2)) a") {
					let tags: Vec<String> = tag_els
						.filter_map(|el| el.text())
						.map(|s| s.trim().to_string())
						.filter(|s| !s.is_empty())
						.collect();
					if !tags.is_empty() {
						manga.tags = Some(tags);
					}
				}
				if let Some(desc_els) = info.select(".info-rate, .info-views") {
					let desc: Vec<String> = desc_els
						.filter_map(|el| el.text())
						.map(|s| s.trim().to_string())
						.filter(|s| !s.is_empty())
						.collect();
					if !desc.is_empty() {
						manga.description = Some(desc.join(" "));
					}
				}
			}

			manga.url = Some(full_url.clone());
			manga.status = MangaStatus::Completed;
			manga.update_strategy = UpdateStrategy::Never;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::LeftToRight;
		}

		if needs_chapters {
			manga.chapters = Some(vec![Chapter {
				key,
				title: Some(String::from("Gallery")),
				chapter_number: Some(0.0),
				url: Some(full_url),
				..Default::default()
			}]);
		}

		Ok(manga)
	}

	fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let full_url = abs_url(&chapter.key);
		let doc = pp_get(&full_url)?.html()?;
		let mut pages = Vec::new();
		if let Some(items) = doc.select(MANGA_SELECTOR) {
			for item in items {
				if let Some(href) = item.attr("href") {
					pages.push(Page {
						content: PageContent::url(abs_url(&href)),
						..Default::default()
					});
				}
			}
		}
		Ok(pages)
	}
}

impl ListingProvider for PornPics {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		match listing.id.as_str() {
			"popular" => get_mangas_page(page, true),
			"latest" => get_mangas_page(page, false),
			_ => Err(AidokuError::message("Unknown listing")),
		}
	}
}

impl Home for PornPics {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular = get_mangas_page(1, true)?.entries;
		let latest = get_mangas_page(1, false)?.entries;
		Ok(HomeLayout {
			components: vec![
				HomeComponent {
					title: Some(String::from("Popular")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: popular.into_iter().map(Into::into).collect(),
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
						entries: latest.into_iter().map(Into::into).collect(),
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

impl DynamicFilters for PornPics {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let (_, lang_path) = selected_language();
		let mut filters: Vec<Filter> = vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort by")),
				can_ascend: false,
				options: vec![Cow::Borrowed("Popular"), Cow::Borrowed("Recent")],
				default: Some(SortFilterDefault {
					index: 0,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
			Filter::note("Category filters below are ignored when searching by text."),
			SelectFilter {
				id: Cow::Borrowed("active_type"),
				title: Some(Cow::Borrowed("Active Category Type")),
				options: vec![
					Cow::Borrowed("None"),
					Cow::Borrowed("Categories"),
					Cow::Borrowed("Tags"),
					Cow::Borrowed("Porn Stars"),
					Cow::Borrowed("Channels"),
				],
				ids: Some(vec![
					Cow::Borrowed("none"),
					Cow::Borrowed("category"),
					Cow::Borrowed("tag"),
					Cow::Borrowed("pornstar"),
					Cow::Borrowed("channel"),
				]),
				default: Some(Cow::Borrowed("none")),
				..Default::default()
			}
			.into(),
		];

		let paths = ["tags/", "pornstars/list/", "channels/list/"];
		let mut reqs = Vec::with_capacity(paths.len());
		for p in paths {
			let url = format!("{BASE_URL}{lang_path}/{p}");
			if let Ok(req) = pp_get(&url) {
				reqs.push(req);
			}
		}

		if reqs.len() == 3 {
			let responses = Request::send_all(reqs);
			let mut iter = responses.into_iter();
			let tags_and_cats = iter
				.next()
				.and_then(|r| r.ok())
				.and_then(|r| r.get_html().ok())
				.map(|d| parse_filter_items(&d))
				.unwrap_or_default();
			let stars = iter
				.next()
				.and_then(|r| r.ok())
				.and_then(|r| r.get_html().ok())
				.map(|d| parse_filter_items(&d))
				.unwrap_or_default();
			let channels = iter
				.next()
				.and_then(|r| r.ok())
				.and_then(|r| r.get_html().ok())
				.map(|d| parse_filter_items(&d))
				.unwrap_or_default();

			let mut categories = Vec::new();
			let mut tags = Vec::new();
			for item in tags_and_cats {
				if item.1.contains("/tags/") {
					tags.push(item);
				} else {
					categories.push(item);
				}
			}

			if let Some(f) = build_select_filter("category", "Categories", categories, false) {
				filters.push(f);
			}
			if let Some(f) = build_select_filter("tag", "Tags", tags, false) {
				filters.push(f);
			}
			if let Some(f) = build_select_filter("pornstar", "Porn Stars", stars, true) {
				filters.push(f);
			}
			if let Some(f) = build_select_filter("channel", "Channels", channels, true) {
				filters.push(f);
			}
		}

		Ok(filters)
	}
}

impl DeepLinkHandler for PornPics {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("pornpics.com") {
			return Ok(None);
		}
		let path_only = url
			.split(['?', '#'])
			.next()
			.unwrap_or_default();
		let path = strip_domain(path_only);
		let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
		if segments.len() >= 2 && segments.contains(&"galleries") {
			return Ok(Some(DeepLinkResult::Manga { key: path }));
		}
		Ok(None)
	}
}

register_source!(
	PornPics,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
