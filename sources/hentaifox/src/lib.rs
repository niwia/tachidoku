#![no_std]
use aidoku::{
	AidokuError, Chapter, CheckFilter, ContentRating, DeepLinkHandler, DeepLinkResult,
	DynamicFilters, Filter, FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout,
	Listing, ListingKind, ListingProvider, Manga, MangaPageResult, MangaStatus, MultiSelectFilter,
	Page, PageContent, Result, SortFilter, SortFilterDefault, Source, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::{Document, Element},
		net::Request,
	},
	prelude::*,
};
use serde_json::Value;

const BASE_URL: &str = "https://hentaifox.com";

struct HentaiFox;

impl Source for HentaiFox {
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

		if !query_str.is_empty() && query_str.chars().all(|c| c.is_ascii_digit()) {
			let manga = self.get_manga_update(
				Manga {
					key: query_str,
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

		let mut sort_index: i32 = 0;
		let mut random = false;
		let mut selected_tags: Vec<String> = Vec::new();

		for filter in filters {
			match filter {
				FilterValue::Sort { id, index, .. } if id == "sort" => {
					sort_index = index;
				}
				FilterValue::Check { id, value } if id == "random" => {
					random = value == 1;
				}
				FilterValue::MultiSelect { id, included, .. } if id == "tags" => {
					selected_tags = included;
				}
				_ => {}
			}
		}

		if random {
			return fetch_random_manga();
		}

		let sidebar_type = match sort_index {
			2 => Some("top_rated"),
			3 => Some("top_faved"),
			4 => Some("top_fapped"),
			5 => Some("top_downloaded"),
			_ => None,
		};
		if let Some(cat) = sidebar_type {
			return fetch_sidebar_manga(cat);
		}

		let sort_popular = sort_index == 0;

		let url = if selected_tags.len() == 1 && query_str.is_empty() {
			let tag_slug = &selected_tags[0];
			if sort_popular {
				format!("{BASE_URL}/tag/{tag_slug}/popular/pag/{page}/")
			} else {
				format!("{BASE_URL}/tag/{tag_slug}/pag/{page}/")
			}
		} else if !selected_tags.is_empty() || !query_str.is_empty() {
			let tag_names: Vec<String> = selected_tags
				.iter()
				.map(|slug| slug.replace('-', " "))
				.collect();
			let q = build_query_string(&tag_names, &query_str);
			let encoded_q = encode_search_query(&q);
			if sort_popular {
				format!("{BASE_URL}/search/?q={encoded_q}&sort=popular&page={page}")
			} else {
				format!("{BASE_URL}/search/?q={encoded_q}&page={page}")
			}
		} else if sort_popular {
			popular_page_url(page)
		} else {
			latest_page_url(page)
		};

		let doc = Request::get(&url)?.html()?;
		Ok(parse_manga_list(&doc))
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let url = format!("{BASE_URL}/gallery/{}/", manga.key);
		let doc = Request::get(&url)?.html()?;

		if needs_details {
			if let Some(info_box) = doc.select_first(".gallery_top") {
				if let Some(title) = info_box.select_first("h1").and_then(|el| el.text()) {
					let trimmed = title.trim();
					if !trimmed.is_empty() {
						manga.title = String::from(trimmed);
					}
				}
				if let Some(cover) = info_box
					.select_first(".cover img")
					.and_then(|el| img_attr(&el))
				{
					manga.cover = Some(cover);
				}

				let artists = extract_info(&info_box, "artists");
				let groups = extract_info(&info_box, "groups");
				manga.authors = if !artists.is_empty() {
					Some(artists)
				} else if !groups.is_empty() {
					Some(groups)
				} else {
					None
				};

				let tags = extract_info(&info_box, "tags");
				if !tags.is_empty() {
					manga.tags = Some(tags);
				}

				manga.description = build_description(&info_box, &doc);
				manga.status = MangaStatus::Completed;
				manga.content_rating = ContentRating::NSFW;
				manga.viewer = Viewer::RightToLeft;
				manga.url = Some(url.clone());
			}
		}

		if needs_chapters {
			let groups = doc
				.select_first(".gallery_top")
				.map(|bp| extract_info(&bp, "groups"))
				.unwrap_or_default();
			manga.chapters = Some(vec![Chapter {
				key: manga.key.clone(),
				title: Some(String::from("Chapter")),
				chapter_number: Some(1.0),
				scanlators: if groups.is_empty() {
					None
				} else {
					Some(groups)
				},
				url: Some(url),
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
		let url = format!("{BASE_URL}/gallery/{key}/");
		let doc = Request::get(&url)?.html()?;

		if let Some(pages) = parse_pages_from_json(&doc) {
			if !pages.is_empty() {
				return Ok(pages);
			}
		}

		parse_pages_alternative(&doc)
	}
}

impl ListingProvider for HentaiFox {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		match listing.id.as_str() {
			"top_rated" | "top_faved" | "top_fapped" | "top_downloaded" => {
				if page > 1 {
					return Ok(MangaPageResult {
						entries: Vec::new(),
						has_next_page: false,
					});
				}
				return fetch_sidebar_manga(&listing.id);
			}
			_ => {}
		}

		let url = match listing.id.as_str() {
			"latest" => latest_page_url(page),
			_ => popular_page_url(page),
		};
		let doc = Request::get(&url)?.html()?;
		Ok(parse_manga_list(&doc))
	}
}

impl Home for HentaiFox {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular_doc = Request::get(popular_page_url(1))?.html()?;
		let latest_doc = Request::get(BASE_URL)?.html()?;

		let popular_entries = parse_manga_list(&popular_doc)
			.entries
			.into_iter()
			.map(|m| m.into())
			.collect();
		let latest_entries = parse_manga_list(&latest_doc)
			.entries
			.into_iter()
			.map(|m| m.into())
			.collect();
		let top_rated_entries = parse_sidebar_items(&latest_doc)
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
				HomeComponent {
					title: Some(String::from("Top Rated")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: top_rated_entries,
						listing: Some(Listing {
							id: String::from("top_rated"),
							name: String::from("Top Rated"),
							kind: ListingKind::Default,
						}),
					},
				},
			],
		})
	}
}

impl DynamicFilters for HentaiFox {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let mut filters: Vec<Filter> = vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort By")),
				can_ascend: false,
				options: vec![
					Cow::Borrowed("Popular"),
					Cow::Borrowed("Latest"),
					Cow::Borrowed("Top Rated"),
					Cow::Borrowed("Most Faved"),
					Cow::Borrowed("Most Fapped"),
					Cow::Borrowed("Most Downloaded"),
				],
				default: Some(SortFilterDefault {
					index: 0,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
			CheckFilter {
				id: Cow::Borrowed("random"),
				title: Some(Cow::Borrowed("Random")),
				name: Some(Cow::Borrowed("Random gallery")),
				..Default::default()
			}
			.into(),
		];

		if let Ok(doc) = Request::get(format!("{BASE_URL}/tags/popular/pag/1/"))?.html() {
			if let Some(elements) = doc.select("a.tag_btn") {
				let mut options: Vec<Cow<'static, str>> = Vec::new();
				let mut ids: Vec<Cow<'static, str>> = Vec::new();
				for el in elements {
					let name = el
						.select_first(".list_tag, .tag_name")
						.and_then(|t| t.text())
						.unwrap_or_default()
						.trim()
						.to_string();
					let href = el.attr("href").unwrap_or_default();
					let slug = href
						.trim_end_matches('/')
						.rsplit('/')
						.next()
						.unwrap_or_default()
						.to_string();
					if !name.is_empty() && !slug.is_empty() {
						options.push(Cow::Owned(name));
						ids.push(Cow::Owned(slug));
					}
				}
				if !options.is_empty() {
					filters.push(
						MultiSelectFilter {
							id: Cow::Borrowed("tags"),
							title: Some(Cow::Borrowed("Tags")),
							is_genre: true,
							uses_tag_style: true,
							options,
							ids: Some(ids),
							..Default::default()
						}
						.into(),
					);
				}
			}
		}

		Ok(filters)
	}
}

impl DeepLinkHandler for HentaiFox {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("hentaifox.com") {
			return Ok(None);
		}
		if let Some(id) = extract_gallery_id(&url) {
			return Ok(Some(DeepLinkResult::Manga { key: id }));
		}
		Ok(None)
	}
}

fn popular_page_url(page: i32) -> String {
	if page <= 1 {
		format!("{BASE_URL}/language/english/popular/")
	} else {
		format!("{BASE_URL}/language/english/popular/pag/{page}/")
	}
}

fn latest_page_url(page: i32) -> String {
	if page <= 1 {
		format!("{BASE_URL}/")
	} else if page == 2 {
		format!("{BASE_URL}/page/2/")
	} else {
		format!("{BASE_URL}/pag/{page}/")
	}
}

fn parse_manga_list(doc: &Document) -> MangaPageResult {
	let mut entries = Vec::new();
	if let Some(items) = doc.select("div.thumb") {
		for item in items {
			let Some(href) = item
				.select_first(".inner_thumb a")
				.and_then(|el| el.attr("href"))
			else {
				continue;
			};
			let Some(key) = extract_gallery_id(&href) else {
				continue;
			};
			let title = item
				.select_first(".caption")
				.and_then(|el| el.text())
				.unwrap_or_else(|| format!("Gallery {key}"));
			let cover = item
				.select_first(".inner_thumb img")
				.and_then(|el| img_attr(&el));

			entries.push(Manga {
				key,
				title: title.trim().to_string(),
				cover,
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}

	let has_next_page = doc
		.select_first(".pagination li.active + li:not(.disabled), a[rel='next']")
		.is_some();

	MangaPageResult {
		entries,
		has_next_page,
	}
}

fn parse_sidebar_items(doc: &Document) -> Vec<Manga> {
	let mut entries = Vec::new();
	if let Some(items) = doc.select("div.item") {
		for item in items {
			let Some(href) = item.select_first("a").and_then(|el| el.attr("href")) else {
				continue;
			};
			let Some(key) = extract_gallery_id(&href) else {
				continue;
			};
			let img = item.select_first("img");
			let title = img
				.as_ref()
				.and_then(|el| el.attr("alt"))
				.unwrap_or_else(|| format!("Gallery {key}"));
			let cover = img.as_ref().and_then(img_attr);

			entries.push(Manga {
				key,
				title: title.trim().to_string(),
				cover,
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}
	entries
}

fn fetch_sidebar_manga(category: &str) -> Result<MangaPageResult> {
	let home_doc = Request::get(BASE_URL)?.html()?;
	if category == "top_rated" {
		return Ok(MangaPageResult {
			entries: parse_sidebar_items(&home_doc),
			has_next_page: false,
		});
	}

	let csrf = home_doc
		.select_first("[name=csrf-token]")
		.and_then(|el| el.attr("content"))
		.unwrap_or_default();

	let body = format!("type={}", encode_uri_component(category));
	let mut req = Request::post(format!("{BASE_URL}/includes/sidebar.php"))?
		.header("X-Requested-With", "XMLHttpRequest")
		.header("Referer", BASE_URL)
		.header("Content-Type", "application/x-www-form-urlencoded");
	if !csrf.is_empty() {
		req = req.header("X-Csrf-Token", &csrf);
	}
	let doc = req.body(body).html()?;
	let mut entries = parse_sidebar_items(&doc);
	if entries.is_empty() {
		entries = parse_sidebar_items(&home_doc);
	}

	Ok(MangaPageResult {
		entries,
		has_next_page: false,
	})
}

fn fetch_random_manga() -> Result<MangaPageResult> {
	let response = Request::get(format!("{BASE_URL}/random/"))?.send()?;
	let final_url = response.get_url().unwrap_or_default();
	let doc = response.get_html()?;
	let key = extract_gallery_id(&final_url).unwrap_or_default();
	if key.is_empty() {
		return Ok(MangaPageResult {
			entries: Vec::new(),
			has_next_page: false,
		});
	}
	let title = doc
		.select_first(".gallery_top h1, h1")
		.and_then(|el| el.text())
		.unwrap_or_else(|| format!("Gallery {key}"));
	let cover = doc
		.select_first(".gallery_top .cover img, .cover img")
		.and_then(|el| img_attr(&el));

	Ok(MangaPageResult {
		entries: vec![Manga {
			key,
			title: title.trim().to_string(),
			cover,
			content_rating: ContentRating::NSFW,
			..Default::default()
		}],
		has_next_page: false,
	})
}

fn parse_pages_from_json(doc: &Document) -> Option<Vec<Page>> {
	let scripts = doc.select("script")?;
	let mut json_str: Option<String> = None;
	for script in scripts {
		if let Some(data) = script.data() {
			if let Some(after) = data.split("$.parseJSON('").nth(1) {
				if let Some(before) = after.split("');").next() {
					json_str = Some(before.trim().to_string());
					break;
				}
			}
		}
	}
	let json_str = json_str?;
	let parsed: Value = serde_json::from_str(&json_str).ok()?;
	let obj = parsed.as_object()?;

	let load_dir = input_id_value(doc, "load_dir")?;
	let load_id = input_id_value(doc, "load_id")?;
	let server = get_server_host(doc)?;
	let images_uri = format!("https://{server}/{load_dir}/{load_id}");

	let mut indexed_pages: Vec<(usize, Page)> = Vec::with_capacity(obj.len());
	for (key, val) in obj {
		let Ok(idx) = key.parse::<usize>() else {
			continue;
		};
		let raw = val.as_str().unwrap_or_default();
		let ext_code = raw.split(',').next().unwrap_or("");
		let ext = match ext_code {
			"p" => "png",
			"b" => "bmp",
			"g" => "gif",
			"w" => "webp",
			_ => "jpg",
		};
		let image_url = format!("{images_uri}/{key}.{ext}");
		indexed_pages.push((
			idx,
			Page {
				content: PageContent::url(image_url),
				..Default::default()
			},
		));
	}

	indexed_pages.sort_by_key(|(idx, _)| *idx);
	Some(indexed_pages.into_iter().map(|(_, p)| p).collect())
}

fn parse_pages_alternative(doc: &Document) -> Result<Vec<Page>> {
	let mut thumb_urls: Vec<String> = Vec::new();
	if let Some(thumbs) = doc.select(".gallery_thumb a img") {
		for img in thumbs {
			if let Some(url) = img_attr(&img) {
				thumb_urls.push(url);
			}
		}
	}

	let total_pages: usize = input_id_value(doc, "load_pages")
		.and_then(|s| s.parse().ok())
		.unwrap_or(0);

	if total_pages > thumb_urls.len() {
		let gallery_id = input_id_value(doc, "gallery_id").unwrap_or_default();
		let load_id = input_id_value(doc, "load_id").unwrap_or_default();
		let load_dir = input_id_value(doc, "load_dir").unwrap_or_default();
		let server = input_id_value(doc, "load_server");
		let token = doc
			.select_first("[name=csrf-token]")
			.and_then(|el| el.attr("content"))
			.unwrap_or_default();

		let mut body = format!(
			"u_id={}&g_id={}&img_dir={}&visible_pages={}&total_pages={}&type=2",
			encode_uri_component(&gallery_id),
			encode_uri_component(&load_id),
			encode_uri_component(&load_dir),
			thumb_urls.len(),
			total_pages
		);
		if !token.is_empty() {
			body.push_str("&_token=");
			body.push_str(&encode_uri_component(&token));
		}
		if let Some(srv) = &server {
			body.push_str("&server=");
			body.push_str(&encode_uri_component(srv));
		}

		let mut req = Request::post(format!("{BASE_URL}/includes/thumbs_loader.php"))?
			.header("X-Requested-With", "XMLHttpRequest")
			.header("Content-Type", "application/x-www-form-urlencoded");
		if !token.is_empty() {
			req = req.header("X-Csrf-Token", &token);
		}
		let resp_doc = req.body(body).html()?;

		if let Some(more_imgs) = resp_doc.select("a img") {
			for img in more_imgs {
				if let Some(url) = img_attr(&img) {
					thumb_urls.push(url);
				}
			}
		}
	}

	if thumb_urls.is_empty() {
		return Err(AidokuError::message("Failed to load gallery pages"));
	}

	Ok(thumb_urls
		.into_iter()
		.map(|u| Page {
			content: PageContent::url(thumbnail_to_full(&u)),
			..Default::default()
		})
		.collect())
}

fn get_server_host(doc: &Document) -> Option<String> {
	if let Some(server_num) = input_id_value(doc, "load_server") {
		if !server_num.is_empty() {
			return Some(format!("m{server_num}.hentaifox.com"));
		}
	}
	let cover = doc
		.select_first(".gallery_top .cover img, .cover img")
		.and_then(|el| img_attr(&el))?;
	extract_host(&cover)
}

fn extract_host(url: &str) -> Option<String> {
	let without_scheme = url
		.strip_prefix("https://")
		.or_else(|| url.strip_prefix("http://"))
		.or_else(|| url.strip_prefix("//"))?;
	Some(without_scheme.split('/').next()?.to_string())
}

fn input_id_value(doc: &Document, id: &str) -> Option<String> {
	doc.select_first(format!("input[id={id}]"))
		.and_then(|el| el.attr("value"))
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty())
}

fn img_attr(el: &Element) -> Option<String> {
	let raw = el
		.attr("data-cfsrc")
		.or_else(|| el.attr("data-src"))
		.or_else(|| el.attr("data-lazy-src"))
		.or_else(|| {
			el.attr("srcset")
				.map(|s| s.split(' ').next().unwrap_or_default().to_string())
		})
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
		Some(trimmed.to_string())
	}
}

fn thumbnail_to_full(url: &str) -> String {
	if let Some(ext) = url.rsplit('.').next() {
		let thumb_suffix = format!("t.{ext}");
		let full_suffix = format!(".{ext}");
		if let Some(pos) = url.rfind(&thumb_suffix) {
			let mut res = String::with_capacity(url.len());
			res.push_str(&url[..pos]);
			res.push_str(&full_suffix);
			res.push_str(&url[pos + thumb_suffix.len()..]);
			return res;
		}
	}
	url.to_string()
}

fn extract_gallery_id(url: &str) -> Option<String> {
	let trimmed = url.split('#').next().unwrap_or(url).trim_end_matches('/');
	let id = trimmed.rsplit('/').next()?;
	if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
		Some(id.to_string())
	} else {
		None
	}
}

fn extract_info(info_box: &Element, list_class: &str) -> Vec<String> {
	let mut values = Vec::new();
	if let Some(elements) = info_box.select(format!("ul.{list_class} a")) {
		for el in elements {
			if let Some(text) = el.own_text() {
				let t = text.trim();
				if !t.is_empty() {
					values.push(t.to_string());
				}
			}
			if let Some(split_el) = el.select_first(".split_tag") {
				if let Some(st) = split_el.text() {
					let cleaned = st.trim().strip_prefix('|').unwrap_or(st.trim()).trim();
					if !cleaned.is_empty() {
						values.push(cleaned.to_string());
					}
				}
			}
		}
	}
	values.sort();
	values
}

fn build_description(info_box: &Element, doc: &Document) -> Option<String> {
	let mut parts = Vec::new();
	for (label, class_name) in [
		("Parodies", "parodies"),
		("Characters", "characters"),
		("Groups", "groups"),
		("Languages", "languages"),
		("Categories", "categories"),
		("Category", "category"),
	] {
		let items = extract_info(info_box, class_name);
		if !items.is_empty() {
			parts.push(format!("**{label}**: {}", items.join(", ")));
		}
	}
	if let Some(pages) = input_id_value(doc, "load_pages") {
		parts.push(format!("**Pages**: {pages}"));
	}
	if let Some(alt) = info_box
		.select_first("h1 + h2, .subtitle")
		.and_then(|el| el.own_text())
	{
		let alt = alt.trim();
		if !alt.is_empty() {
			parts.push(format!("**Alternative title**: {alt}"));
		}
	}
	if parts.is_empty() {
		None
	} else {
		Some(parts.join("\n\n"))
	}
}

fn build_query_string(tags: &[String], query: &str) -> String {
	let mut terms: Vec<String> = Vec::new();
	for item in tags.iter().map(String::as_str).chain(core::iter::once(query)) {
		let trimmed = item.trim();
		if trimmed.is_empty() {
			continue;
		}
		// Replace runs of non-alphanumeric/non-quote chars before alphanumeric/quote with '+'
		let mut out = String::new();
		let mut pending_sep = false;
		for ch in trimmed.chars() {
			if ch.is_ascii_alphanumeric() || ch == '"' {
				if pending_sep && !out.is_empty() {
					out.push('+');
				}
				out.push(ch);
				pending_sep = false;
			} else if !out.is_empty() {
				pending_sep = true;
			}
		}
		if !out.is_empty() {
			terms.push(out);
		}
	}
	terms.join("+")
}

fn encode_search_query(q: &str) -> String {
	let mut out = String::with_capacity(q.len());
	for ch in q.chars() {
		match ch {
			'+' => out.push('+'),
			_ => {
				let mut buf = [0u8; 4];
				let s = ch.encode_utf8(&mut buf);
				out.push_str(&encode_uri_component(s));
			}
		}
	}
	out
}

register_source!(
	HentaiFox,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
