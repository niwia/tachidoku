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

const BASE_URL: &str = "https://asmhentai.com";

struct AsmHentai;

impl Source for AsmHentai {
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

		// Direct gallery ID lookup if query is a pure number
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

		let mut sort_popular = true;
		let mut speechless = false;
		let mut random = false;
		let mut selected_tags: Vec<String> = Vec::new();

		for filter in filters {
			match filter {
				FilterValue::Sort { id, index, .. } if id == "sort" => {
					sort_popular = index == 0;
				}
				FilterValue::Check { id, value } if id == "speechless" => {
					speechless = value == 1;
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

		let url = if speechless {
			if sort_popular {
				format!("{BASE_URL}/language/speechless/popular/?page={page}")
			} else {
				format!("{BASE_URL}/language/speechless/?page={page}")
			}
		} else if selected_tags.len() == 1 && query_str.is_empty() {
			let tag_slug = &selected_tags[0];
			if sort_popular {
				format!("{BASE_URL}/tag/{tag_slug}/popular/?page={page}")
			} else {
				format!("{BASE_URL}/tag/{tag_slug}/?page={page}")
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
			format!("{BASE_URL}/language/english/popular/?page={page}")
		} else {
			format!("{BASE_URL}/?page={page}")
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
		let url = format!("{BASE_URL}/g/{}/", manga.key);
		let doc = Request::get(&url)?.html()?;

		if needs_details {
			if let Some(book_page) = doc.select_first(".book_page") {
				if let Some(title) = book_page.select_first("h1").and_then(|el| el.text()) {
					let trimmed = title.trim();
					if !trimmed.is_empty() {
						manga.title = String::from(trimmed);
					}
				}
				if let Some(cover) = book_page
					.select_first(".cover img")
					.and_then(|el| img_attr(&el))
				{
					manga.cover = Some(cover);
				}

				let artists = extract_info(&book_page, "Artists");
				let groups = extract_info(&book_page, "Groups");
				manga.authors = if !artists.is_empty() {
					Some(artists)
				} else if !groups.is_empty() {
					Some(groups.clone())
				} else {
					None
				};

				let tags = extract_info(&book_page, "Tags");
				if !tags.is_empty() {
					manga.tags = Some(tags);
				}

				manga.description = build_description(&book_page, &doc);
				manga.status = MangaStatus::Completed;
				manga.content_rating = ContentRating::NSFW;
				manga.viewer = Viewer::RightToLeft;
				manga.url = Some(url.clone());
			}
		}

		if needs_chapters {
			let groups = doc
				.select_first(".book_page")
				.map(|bp| extract_info(&bp, "Groups"))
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
		let url = format!("{BASE_URL}/g/{key}/");
		let doc = Request::get(&url)?.html()?;

		if let Some(pages) = parse_pages_from_json(&doc) {
			if !pages.is_empty() {
				return Ok(pages);
			}
		}

		parse_pages_alternative(&doc)
	}
}

impl ListingProvider for AsmHentai {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let url = match listing.id.as_str() {
			"popular" => format!("{BASE_URL}/language/english/popular/?page={page}"),
			"latest" => format!("{BASE_URL}/?page={page}"),
			"speechless" => format!("{BASE_URL}/language/speechless/?page={page}"),
			_ => format!("{BASE_URL}/language/english/popular/?page={page}"),
		};
		let doc = Request::get(&url)?.html()?;
		Ok(parse_manga_list(&doc))
	}
}

impl Home for AsmHentai {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular_doc = Request::get(format!("{BASE_URL}/language/english/popular/?page=1"))?.html()?;
		let latest_doc = Request::get(format!("{BASE_URL}/?page=1"))?.html()?;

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

impl DynamicFilters for AsmHentai {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let mut filters: Vec<Filter> = vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort By")),
				can_ascend: false,
				options: vec![Cow::Borrowed("Popular"), Cow::Borrowed("Latest")],
				default: Some(SortFilterDefault {
					index: 0,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
			CheckFilter {
				id: Cow::Borrowed("speechless"),
				title: Some(Cow::Borrowed("Speechless")),
				name: Some(Cow::Borrowed("Show speechless items only")),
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

		// Fetch popular tags dynamically (best-effort)
		if let Ok(doc) = Request::get(format!("{BASE_URL}/tags/popular/?page=1"))?.html() {
			if let Some(elements) = doc.select(".tags_page .tags a.tag") {
				let mut options: Vec<Cow<'static, str>> = Vec::new();
				let mut ids: Vec<Cow<'static, str>> = Vec::new();
				for el in elements {
					let name = el.own_text().unwrap_or_default().trim().to_string();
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

impl DeepLinkHandler for AsmHentai {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("asmhentai.com") {
			return Ok(None);
		}
		if let Some(id) = extract_gallery_id(&url) {
			return Ok(Some(DeepLinkResult::Manga { key: id }));
		}
		Ok(None)
	}
}

fn parse_manga_list(doc: &Document) -> MangaPageResult {
	let mut entries = Vec::new();
	if let Some(items) = doc.select(".preview_item") {
		for item in items {
			let Some(href) = item.select_first(".image a").and_then(|el| el.attr("href")) else {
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
				.select_first(".image img")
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
		.select_first(".book_page h1, h1")
		.and_then(|el| el.text())
		.unwrap_or_else(|| format!("Gallery {key}"));
	let cover = doc
		.select_first(".book_page .cover img, .cover img")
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
	if let Some(thumbs) = doc.select(".preview_thumb a img") {
		for img in thumbs {
			if let Some(url) = img_attr(&img) {
				thumb_urls.push(url);
			}
		}
	}

	let total_pages: usize = input_id_value(doc, "t_pages")
		.and_then(|s| s.parse().ok())
		.unwrap_or(0);

	if total_pages > thumb_urls.len() {
		let load_id = input_id_value(doc, "load_id").unwrap_or_default();
		let load_dir = input_id_value(doc, "load_dir").unwrap_or_default();
		let token = doc
			.select_first("[name=csrf-token]")
			.and_then(|el| el.attr("content"))
			.unwrap_or_default();

		let mut body = format!(
			"id={}&dir={}&visible_pages={}&t_pages={}&type=2",
			encode_uri_component(&load_id),
			encode_uri_component(&load_dir),
			thumb_urls.len(),
			total_pages
		);
		if !token.is_empty() {
			body.push_str("&_token=");
			body.push_str(&encode_uri_component(&token));
		}

		let resp_doc = Request::post(format!("{BASE_URL}/inc/thumbs_loader.php"))?
			.header("X-Requested-With", "XMLHttpRequest")
			.header("Content-Type", "application/x-www-form-urlencoded")
			.body(body)
			.html()?;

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
			return Some(format!("m{server_num}.asmhentai.com"));
		}
	}
	let cover = doc
		.select_first(".book_page .cover img, .cover img")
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
	let trimmed = url.trim_end_matches('/');
	let id = trimmed.rsplit('/').next()?;
	if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
		Some(id.to_string())
	} else {
		None
	}
}

fn extract_info(book_page: &Element, label: &str) -> Vec<String> {
	let mut values = Vec::new();
	if let Some(elements) = book_page.select(format!(".tags:contains({label}:) .tag_list a")) {
		for el in elements {
			if let Some(tag_el) = el.select_first(".tag") {
				if let Some(text) = tag_el.own_text() {
					let t = text.trim();
					if !t.is_empty() {
						values.push(t.to_string());
					}
				}
			}
		}
	}
	values.sort();
	values
}

fn build_description(book_page: &Element, _doc: &Document) -> Option<String> {
	let mut parts = Vec::new();
	for label in [
		"Parodies",
		"Characters",
		"Groups",
		"Languages",
		"Categories",
		"Category",
	] {
		let items = extract_info(book_page, label);
		if !items.is_empty() {
			parts.push(format!("**{label}**: {}", items.join(", ")));
		}
	}
	if let Some(pages_text) = book_page
		.select_first(".pages h3")
		.and_then(|el| el.own_text())
	{
		if let Some(num) = pages_text.split(": ").nth(1) {
			let num = num.trim();
			if !num.is_empty() {
				parts.push(format!("**Pages**: {num}"));
			}
		}
	}
	if let Some(alt) = book_page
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
		// Replace spaces between words with '+' except after commas
		let mut out = String::new();
		let mut prev_comma = false;
		let mut in_space = false;
		for ch in trimmed.chars() {
			if ch == ',' {
				out.push(',');
				prev_comma = true;
				in_space = false;
			} else if ch.is_whitespace() {
				in_space = true;
			} else {
				if in_space && !prev_comma && !out.is_empty() {
					out.push('+');
				}
				out.push(ch);
				prev_comma = false;
				in_space = false;
			}
		}
		if !out.is_empty() {
			terms.push(out);
		}
	}
	terms.join(",")
}

fn encode_search_query(q: &str) -> String {
	// Keep '+' and ',' unencoded as AsmHentai expects '+' for spaces and ',' for AND terms
	let mut out = String::with_capacity(q.len());
	for ch in q.chars() {
		match ch {
			'+' => out.push('+'),
			',' => out.push(','),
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
	AsmHentai,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
