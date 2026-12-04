#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter,
	FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind,
	ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, SortFilter,
	SortFilterDefault, Source, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::{Document, Element},
		net::Request,
	},
	prelude::*,
};
use serde::Deserialize;

const BASE_URL: &str = "https://hentaipaw.com";

struct HentaiPaw;

#[derive(Deserialize)]
struct Slide {
	src: String,
}

impl Source for HentaiPaw {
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
		let mut sort_popular = true;

		for filter in filters {
			if let FilterValue::Sort { id, index, .. } = filter {
				if id == "sort" {
					sort_popular = index == 0;
				}
			}
		}

		let encoded_q = encode_uri_component(&query_str);
		let url = if sort_popular {
			format!("{BASE_URL}/articles/search?keyword={encoded_q}&type=popular&page={page}")
		} else {
			format!("{BASE_URL}/articles/search?keyword={encoded_q}&page={page}")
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
		let url = format!("{BASE_URL}/articles/{}", manga.key);
		let doc = Request::get(&url)?.html()?;

		if needs_details {
			if let Some(details) = doc.select_first("#article-details") {
				if let Some(title) = details.select_first("h1").and_then(|el| el.text()) {
					let trimmed = title.trim();
					if !trimmed.is_empty() {
						manga.title = String::from(trimmed);
					}
				}
				if let Some(cover) = details.select_first("img").and_then(|el| img_src(&el)) {
					manga.cover = Some(cover);
				}

				let mut artists: Vec<String> = Vec::new();
				let mut tags: Vec<String> = Vec::new();
				let mut desc_parts: Vec<String> = Vec::new();

				if let Some(rows) = details.select("#article-tag-information div:has(> h3)") {
					for row in rows {
						let Some(label_raw) = row.select_first("h3").and_then(|el| el.text()) else {
							continue;
						};
						let label = label_raw.trim().trim_end_matches(':').trim();
						let mut items: Vec<String> = Vec::new();
						if let Some(links) = row.select("a") {
							for link in links {
								if let Some(t) = link.text() {
									let trimmed = t.trim();
									if !trimmed.is_empty() {
										items.push(trimmed.to_string());
									}
								}
							}
						}
						if items.is_empty() {
							continue;
						}
						match label {
							"Artists" => artists = items,
							"Tags" => tags = items,
							"Parodies" | "Characters" | "Groups" | "Language" | "Category" => {
								desc_parts.push(format!("**{label}**: {}", items.join(", ")));
							}
							_ => {}
						}
					}
				}

				manga.authors = if artists.is_empty() {
					None
				} else {
					Some(artists)
				};
				manga.tags = if tags.is_empty() { None } else { Some(tags) };
				manga.description = if desc_parts.is_empty() {
					None
				} else {
					Some(desc_parts.join("\n\n"))
				};
				manga.status = MangaStatus::Completed;
				manga.content_rating = ContentRating::NSFW;
				manga.viewer = Viewer::RightToLeft;
				manga.url = Some(url.clone());
			}
		}

		if needs_chapters {
			let chapter_url = format!("{BASE_URL}/viewer?articleId={}&page=1", manga.key);
			manga.chapters = Some(vec![Chapter {
				key: manga.key.clone(),
				title: Some(String::from("Chapter")),
				chapter_number: Some(1.0),
				url: Some(chapter_url),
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
		let url = format!("{BASE_URL}/viewer?articleId={key}&page=1");
		let doc = Request::get(&url)?.html()?;

		let slides = extract_slides(&doc)
			.ok_or_else(|| AidokuError::message("Failed to extract viewer slides"))?;

		Ok(slides
			.into_iter()
			.map(|slide| Page {
				content: PageContent::url(make_absolute(&slide.src)),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for HentaiPaw {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let url = match listing.id.as_str() {
			"popular" => {
				format!("{BASE_URL}/articles/search?keyword=&type=popular&page={page}")
			}
			_ => format!("{BASE_URL}/?page={page}"),
		};
		let doc = Request::get(&url)?.html()?;
		Ok(parse_manga_list(&doc))
	}
}

impl Home for HentaiPaw {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular_doc =
			Request::get(format!("{BASE_URL}/articles/search?keyword=&type=popular&page=1"))?
				.html()?;
		let latest_doc = Request::get(format!("{BASE_URL}/?page=1"))?.html()?;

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

impl DynamicFilters for HentaiPaw {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		Ok(vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort")),
				can_ascend: false,
				options: vec![Cow::Borrowed("Popular"), Cow::Borrowed("Recent")],
				default: Some(SortFilterDefault {
					index: 0,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for HentaiPaw {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("hentaipaw.com") {
			return Ok(None);
		}
		if let Some(id) = extract_article_id(&url) {
			return Ok(Some(DeepLinkResult::Manga { key: id }));
		}
		Ok(None)
	}
}

fn parse_manga_list(doc: &Document) -> MangaPageResult {
	let mut entries = Vec::new();
	if let Some(cards) = doc.select("h1 ~ div.grid > a[href^=\"/articles/\"]") {
		for card in cards {
			let Some(href) = card.attr("href") else {
				continue;
			};
			let Some(key) = extract_article_id(&href) else {
				continue;
			};
			let title = card
				.select_first("div[title]")
				.and_then(|el| el.attr("title"))
				.unwrap_or_else(|| format!("Article {key}"));
			let cover = card.select_first("img").and_then(|el| img_src(&el));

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
		.select_first("nav[aria-label=pagination] a[aria-label=\"next page\"]")
		.is_some();

	MangaPageResult {
		entries,
		has_next_page,
	}
}

fn extract_article_id(url: &str) -> Option<String> {
	if let Some(idx) = url.find("articleId=") {
		let rest = &url[idx + "articleId=".len()..];
		let id = rest.split(['&', '#']).next().unwrap_or_default();
		if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
			return Some(id.to_string());
		}
	}
	if let Some(idx) = url.find("/articles/") {
		let rest = &url[idx + "/articles/".len()..];
		let id = rest.split(['/', '?', '#']).next().unwrap_or_default();
		if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
			return Some(id.to_string());
		}
	}
	None
}

fn img_src(el: &Element) -> Option<String> {
	let raw = el.attr("src")?;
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

fn extract_slides(doc: &Document) -> Option<Vec<Slide>> {
	let scripts = doc.select("script")?;
	for script in scripts {
		let Some(data) = script.data() else {
			continue;
		};
		if let Some(slides) = find_slides_in_json(&data) {
			return Some(slides);
		}
		if data.contains("\\\"slides\\\":") {
			let unescaped = data.replace("\\\"", "\"").replace("\\\\", "\\");
			if let Some(slides) = find_slides_in_json(&unescaped) {
				return Some(slides);
			}
		}
	}
	None
}

fn find_slides_in_json(text: &str) -> Option<Vec<Slide>> {
	let marker = "\"slides\":";
	let start = text.find(marker)? + marker.len();
	let rest = text[start..].trim_start();
	if !rest.starts_with('[') {
		return None;
	}
	let array_str = extract_balanced_array(rest)?;
	serde_json::from_str::<Vec<Slide>>(array_str).ok()
}

fn extract_balanced_array(s: &str) -> Option<&str> {
	let mut depth = 0usize;
	let mut in_string = false;
	let mut escaped = false;
	for (idx, ch) in s.char_indices() {
		if in_string {
			if escaped {
				escaped = false;
			} else if ch == '\\' {
				escaped = true;
			} else if ch == '"' {
				in_string = false;
			}
			continue;
		}
		match ch {
			'"' => in_string = true,
			'[' => depth += 1,
			']' => {
				depth -= 1;
				if depth == 0 {
					return Some(&s[..=idx]);
				}
			}
			_ => {}
		}
	}
	None
}

register_source!(
	HentaiPaw,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
