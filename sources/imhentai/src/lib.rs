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

const BASE_URL: &str = "https://imhentai.to";

struct ImHentai;

impl Source for ImHentai {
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

		let url = if selected_tags.len() == 1 && query_str.is_empty() && sort_index <= 1 {
			let tag_slug = &selected_tags[0];
			if sort_index == 0 {
				format!("{BASE_URL}/tag/{tag_slug}/popular/?page={page}")
			} else {
				format!("{BASE_URL}/tag/{tag_slug}/?page={page}")
			}
		} else if !selected_tags.is_empty() || !query_str.is_empty() || sort_index >= 2 {
			let tag_names: Vec<String> = selected_tags
				.iter()
				.map(|slug| slug.replace('-', " "))
				.collect();
			let q = build_query_string(&tag_names, &query_str);
			let encoded_q = encode_search_query(&q);
			let pp = if sort_index == 0 { 1 } else { 0 };
			let lt = if sort_index == 1 { 1 } else { 0 };
			let dl = if sort_index == 2 { 1 } else { 0 };
			let tr = if sort_index == 3 { 1 } else { 0 };
			format!(
				"{BASE_URL}/search/?pp={pp}&lt={lt}&dl={dl}&tr={tr}&m=1&d=1&w=1&i=1&a=1&g=1&en=1&jp=1&es=1&fr=1&kr=1&de=1&ru=1&key={encoded_q}&page={page}"
			)
		} else if sort_index == 0 {
			format!("{BASE_URL}/popular/?page={page}")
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
			if let Some(title) = doc.select_first("#info h1").and_then(|el| el.text()) {
				let trimmed = title.trim();
				if !trimmed.is_empty() {
					manga.title = String::from(trimmed);
				}
			}
			if let Some(cover) = doc.select_first("#cover img").and_then(|el| img_attr(&el)) {
				manga.cover = Some(cover);
			}

			let artists = extract_info(&doc, "Artists");
			let groups = extract_info(&doc, "Groups");
			manga.authors = if !artists.is_empty() {
				Some(artists)
			} else if !groups.is_empty() {
				Some(groups)
			} else {
				None
			};

			let tags = extract_info(&doc, "Tags");
			if !tags.is_empty() {
				manga.tags = Some(tags);
			}

			manga.description = build_description(&doc);
			manga.status = MangaStatus::Completed;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::RightToLeft;
			manga.url = Some(url.clone());
		}

		if needs_chapters {
			let groups = extract_info(&doc, "Groups");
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

		let mut pages = Vec::new();
		if let Some(thumbs) = doc.select("#thumbnail-container .gthumb img") {
			for img in thumbs {
				if let Some(thumb_url) = img_attr(&img) {
					pages.push(Page {
						content: PageContent::url(thumbnail_to_full(&thumb_url)),
						..Default::default()
					});
				}
			}
		}

		if pages.is_empty() {
			return Err(AidokuError::message("Failed to load gallery pages"));
		}

		Ok(pages)
	}
}

impl ListingProvider for ImHentai {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let url = match listing.id.as_str() {
			"latest" => format!("{BASE_URL}/?page={page}"),
			"top_rated" => {
				format!("{BASE_URL}/search/?pp=0&lt=0&dl=0&tr=1&m=1&d=1&w=1&i=1&a=1&g=1&key=&page={page}")
			}
			"downloaded" => {
				format!("{BASE_URL}/search/?pp=0&lt=0&dl=1&tr=0&m=1&d=1&w=1&i=1&a=1&g=1&key=&page={page}")
			}
			_ => format!("{BASE_URL}/popular/?page={page}"),
		};
		let doc = Request::get(&url)?.html()?;
		Ok(parse_manga_list(&doc))
	}
}

impl Home for ImHentai {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular_doc = Request::get(format!("{BASE_URL}/popular/?page=1"))?.html()?;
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

impl DynamicFilters for ImHentai {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let mut filters: Vec<Filter> = vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort By")),
				can_ascend: false,
				options: vec![
					Cow::Borrowed("Popular"),
					Cow::Borrowed("Latest"),
					Cow::Borrowed("Downloads"),
					Cow::Borrowed("Top Rated"),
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

		if let Ok(doc) = Request::get(format!("{BASE_URL}/tags/"))?.html() {
			if let Some(elements) = doc.select("a.tag[href^='/tag/']") {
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
						if options.len() >= 100 {
							break;
						}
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

impl DeepLinkHandler for ImHentai {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("imhentai.to") {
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
		.select_first("#info h1, h1")
		.and_then(|el| el.text())
		.unwrap_or_else(|| format!("Gallery {key}"));
	let cover = doc
		.select_first("#cover img, .cover img")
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
	if trimmed.is_empty() || trimmed.starts_with("data:") {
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
	let trimmed = url.split('?').next().unwrap_or(url).trim_end_matches('/');
	let id = trimmed.rsplit('/').next()?;
	if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
		Some(id.to_string())
	} else {
		None
	}
}

fn extract_info(doc: &Document, label: &str) -> Vec<String> {
	let mut values = Vec::new();
	if let Some(elements) =
		doc.select(format!(".galleries_info:contains({label}:) a.tag"))
	{
		for el in elements {
			if let Some(text) = el.own_text() {
				let t = text.trim();
				if !t.is_empty() {
					values.push(t.to_string());
				}
			}
		}
	}
	values.sort();
	values
}

fn build_description(doc: &Document) -> Option<String> {
	let mut parts = Vec::new();
	for label in [
		"Parodies",
		"Characters",
		"Groups",
		"Languages",
		"Category",
	] {
		let items = extract_info(doc, label);
		if !items.is_empty() {
			parts.push(format!("**{label}**: {}", items.join(", ")));
		}
	}
	if let Some(pages) = doc
		.select_first(".galleries_info.pages .pages_num")
		.and_then(|el| el.own_text())
	{
		let p = pages.trim();
		if !p.is_empty() {
			parts.push(format!("**Pages**: {p}"));
		}
	}
	if let Some(alt) = doc.select_first("#info h2").and_then(|el| el.own_text()) {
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
	ImHentai,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
