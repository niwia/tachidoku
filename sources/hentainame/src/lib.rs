#![no_std]
use aidoku::{
	AidokuError, Chapter, CheckFilter, ContentRating, DeepLinkHandler, DeepLinkResult,
	DynamicFilters, Filter, FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout,
	Listing, ListingKind, ListingProvider, Manga, MangaPageResult, MangaStatus, Page,
	PageContent, Result, SortFilter, SortFilterDefault, Source, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::{Document, Element},
		net::Request,
	},
	prelude::*,
};

const BASE_URL: &str = "https://www.hentai.name";

struct HentaiName;

impl Source for HentaiName {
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

		for filter in filters {
			match filter {
				FilterValue::Sort { id, index, .. } if id == "sort" => {
					sort_index = index;
				}
				FilterValue::Check { id, value } if id == "random" => {
					random = value == 1;
				}
				_ => {}
			}
		}

		if random {
			return fetch_random_manga();
		}

		let url = if !query_str.is_empty() {
			let slug: String = query_str
				.to_lowercase()
				.split_whitespace()
				.collect::<Vec<_>>()
				.join("-");
			let encoded = encode_uri_component(&slug);
			let sort_param = match sort_index {
				1 => "&sort=date",
				2 => "&sort=popular",
				_ => "",
			};
			format!("{BASE_URL}/search/{encoded}/?p={page}{sort_param}")
		} else {
			format!("{BASE_URL}/new/?p={page}")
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
			if let Some(container) = doc.select_first("#bigcontainer") {
				if let Some(title) = container.select_first("h1").and_then(|el| el.text()) {
					let trimmed = title.trim();
					if !trimmed.is_empty() {
						manga.title = String::from(trimmed);
					}
				}
				if let Some(cover) = container
					.select_first("#cover img")
					.and_then(|el| img_attr(&el))
				{
					manga.cover = Some(cover);
				}

				let artists = extract_info(&container, "Artists");
				let groups = extract_info(&container, "Groups");
				manga.authors = if !artists.is_empty() {
					Some(artists)
				} else if !groups.is_empty() {
					Some(groups)
				} else {
					None
				};

				let tags = extract_info(&container, "Tags");
				if !tags.is_empty() {
					manga.tags = Some(tags);
				}

				manga.description = build_description(&container);
				manga.status = MangaStatus::Completed;
				manga.content_rating = ContentRating::NSFW;
				manga.viewer = Viewer::RightToLeft;
				manga.url = Some(url.clone());
			}
		}

		if needs_chapters {
			let groups = doc
				.select_first("#bigcontainer")
				.map(|c| extract_info(&c, "Groups"))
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

		let cover = doc
			.select_first("#bigcontainer #cover img, #cover img")
			.and_then(|el| img_attr(&el))
			.ok_or_else(|| AidokuError::message("Failed to find cover image"))?;

		let images_url = cover
			.rsplit_once('/')
			.map(|(prefix, _)| prefix)
			.ok_or_else(|| AidokuError::message("Invalid cover URL"))?;

		let total_pages = doc
			.select_first("#bigcontainer")
			.and_then(|c| extract_total_pages(&c))
			.and_then(|s| s.parse::<usize>().ok())
			.ok_or_else(|| AidokuError::message("Failed to determine total pages"))?;

		Ok((1..=total_pages)
			.map(|idx| Page {
				content: PageContent::url(format!("{images_url}/{idx}.webp")),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for HentaiName {
	fn get_manga_list(&self, _listing: Listing, page: i32) -> Result<MangaPageResult> {
		let url = format!("{BASE_URL}/new/?p={page}");
		let doc = Request::get(&url)?.html()?;
		Ok(parse_manga_list(&doc))
	}
}

impl Home for HentaiName {
	fn get_home(&self) -> Result<HomeLayout> {
		let doc = Request::get(format!("{BASE_URL}/new/?p=1"))?.html()?;
		let entries = parse_manga_list(&doc)
			.entries
			.into_iter()
			.map(|m| m.into())
			.collect();

		Ok(HomeLayout {
			components: vec![HomeComponent {
				title: Some(String::from("New")),
				subtitle: None,
				value: HomeComponentValue::Scroller {
					entries,
					listing: Some(Listing {
						id: String::from("new"),
						name: String::from("New"),
						kind: ListingKind::Default,
					}),
				},
			}],
		})
	}
}

impl DynamicFilters for HentaiName {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		Ok(vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort By (text search)")),
				can_ascend: false,
				options: vec![
					Cow::Borrowed("Relevance"),
					Cow::Borrowed("Date"),
					Cow::Borrowed("Popular"),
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
		])
	}
}

impl DeepLinkHandler for HentaiName {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("hentai.name") || !url.contains("/g/") {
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
	if let Some(items) = doc.select("div.gallery") {
		for item in items {
			let Some(href) = item.select_first("a.cover").and_then(|el| el.attr("href")) else {
				continue;
			};
			let Some(key) = extract_gallery_id(&href) else {
				continue;
			};
			let title = item
				.select_first(".caption")
				.and_then(|el| el.text())
				.unwrap_or_else(|| format!("Gallery {key}"));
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

	let has_next_page = doc.select_first("a.next").is_some();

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
		.select_first("#bigcontainer h1, h1")
		.and_then(|el| el.text())
		.unwrap_or_else(|| format!("Gallery {key}"));
	let cover = doc
		.select_first("#bigcontainer #cover img, #cover img")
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

fn extract_gallery_id(url: &str) -> Option<String> {
	let trimmed = url.split('?').next().unwrap_or(url).trim_end_matches('/');
	let id = trimmed.rsplit('/').next()?;
	if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
		Some(id.to_string())
	} else {
		None
	}
}

fn extract_info(container: &Element, label: &str) -> Vec<String> {
	let mut values = Vec::new();
	if let Some(elements) =
		container.select(format!("#info .field-name:containsOwn({label}:) .tags a"))
	{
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

fn extract_total_pages(container: &Element) -> Option<String> {
	let divs = container.select("#info > div")?;
	for div in divs {
		if let Some(text) = div.own_text() {
			let t = text.trim();
			if let Some(num) = t
				.strip_suffix(" pages")
				.or_else(|| t.strip_suffix(" page"))
			{
				let num = num.trim();
				if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
					return Some(num.to_string());
				}
			}
		}
	}
	None
}

fn build_description(container: &Element) -> Option<String> {
	let mut parts = Vec::new();
	for label in [
		"Parodies",
		"Characters",
		"Groups",
		"Languages",
		"Categories",
		"Category",
	] {
		let items = extract_info(container, label);
		if !items.is_empty() {
			parts.push(format!("**{label}**: {}", items.join(", ")));
		}
	}
	if let Some(pages) = extract_total_pages(container) {
		parts.push(format!("**Pages**: {pages}"));
	}
	if let Some(alt) = container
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

register_source!(
	HentaiName,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
