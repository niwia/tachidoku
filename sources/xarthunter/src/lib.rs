#![no_std]
use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter, FilterValue,
	Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind, ListingProvider,
	Manga, MangaPageResult, MangaStatus, MultiSelectFilter, Page, PageContent, Result,
	SelectFilter, Source, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::Element,
		net::Request,
	},
	prelude::*,
};
use serde::Serialize;

const BASE_URL: &str = "https://www.xarthunter.com";
const GRID_PAGE_SIZE: usize = 20;

#[derive(Serialize)]
struct GridFilter<'a> {
	content: &'a str,
	quality: &'a str,
	label: &'a str,
	ord: &'a str,
}

struct XArtHunter;

impl Source for XArtHunter {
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
		if !query_str.is_empty() {
			let encoded = encode_uri_component(&query_str);
			let url = format!("{BASE_URL}/search/post/{encoded}/mpage/{page}/");
			let doc = Request::get(&url)?.html()?;
			let mut entries = Vec::new();
			if let Some(figures) = doc.select(".list-gallery:not(.static) figure") {
				for fig in figures {
					if fig.select_first(".icon-play").is_some() {
						continue;
					}
					if let Some(manga) = manga_from_element(&fig) {
						entries.push(manga);
					}
				}
			}
			let has_next_page = doc.select_first(".pagination-a li.next").is_some();
			return Ok(MangaPageResult {
				entries,
				has_next_page,
			});
		}

		let mut order = String::from("0");
		let mut quality = String::from("0");
		let mut tags: Vec<String> = Vec::new();

		for filter in filters {
			match filter {
				FilterValue::Select { id, value } if id == "order" => {
					order = value;
				}
				FilterValue::Select { id, value } if id == "quality" => {
					quality = value;
				}
				FilterValue::MultiSelect { id, included, .. } if id == "tags" => {
					tags = included;
				}
				_ => {}
			}
		}

		let label = if tags.is_empty() {
			String::from("0")
		} else {
			tags.join("+")
		};

		let grid_filter = GridFilter {
			content: "pix",
			quality: &quality,
			label: &label,
			ord: &order,
		};
		let content = serde_json::to_string(&grid_filter).unwrap_or_default();
		get_grid_page(page, &content, "filter")
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let slug = normalize_key(&manga.key);
		let url = format!("{BASE_URL}/{slug}/");
		let doc = Request::get(&url)?.html()?;

		if needs_details {
			if let Some(title) = doc
				.select_first("header h1")
				.and_then(|el| el.text())
				.map(|t| t.trim().to_string())
				.filter(|t| !t.is_empty())
			{
				manga.title = title;
			}

			if manga.cover.as_deref().unwrap_or("").is_empty() {
				manga.cover = doc
					.select_first(".list-gallery a[href^=https://cdn.] img")
					.and_then(|img| img_attr(&img));
			}

			if let Some(link_btn) = doc.select_first("p.link-btn") {
				let artists: Vec<String> = link_btn
					.select("a[href*=/model/]")
					.map(|els| {
						els.filter_map(|e| e.text())
							.map(|t| t.trim().to_string())
							.filter(|t| !t.is_empty())
							.collect()
					})
					.unwrap_or_default();
				if !artists.is_empty() {
					manga.artists = Some(artists);
				}

				if let Some(author) = link_btn
					.select_first("a")
					.and_then(|e| e.text())
					.map(|t| t.trim().to_string())
					.filter(|t| !t.is_empty())
				{
					manga.authors = Some(vec![author]);
				}

				let tags: Vec<String> = link_btn
					.select("a[href*=/tag/]")
					.map(|els| {
						els.filter_map(|e| e.text())
							.map(|t| t.trim().to_string())
							.filter(|t| !t.is_empty())
							.collect()
					})
					.unwrap_or_default();
				if !tags.is_empty() {
					manga.tags = Some(tags);
				}
			}

			manga.description = doc
				.select_first("#content > p")
				.and_then(|e| e.text())
				.map(|t| t.trim().to_string())
				.filter(|t| !t.is_empty());

			manga.url = Some(url);
			manga.status = MangaStatus::Completed;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::LeftToRight;
		}

		if needs_chapters {
			manga.chapters = Some(vec![Chapter {
				key: slug,
				title: Some(String::from("Gallery")),
				chapter_number: Some(1.0),
				..Default::default()
			}]);
		}

		Ok(manga)
	}

	fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let slug = normalize_key(&chapter.key);
		let url = format!("{BASE_URL}/{slug}/");
		let doc = Request::get(&url)?.html()?;
		let mut pages = Vec::new();
		if let Some(links) = doc.select(".list-gallery a[href^=https://cdn.]") {
			for link in links {
				if let Some(href) = link.attr("href") {
					let href = href.trim();
					if !href.is_empty() {
						pages.push(Page {
							content: PageContent::url(resolve_url(href)),
							..Default::default()
						});
					}
				}
			}
		}
		Ok(pages)
	}
}

impl ListingProvider for XArtHunter {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		match listing.id.as_str() {
			"latest" => get_grid_page(page, "updates", "newest"),
			_ => get_grid_page(page, "updates", "trending"),
		}
	}
}

impl Home for XArtHunter {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular = get_grid_page(1, "updates", "trending")?
			.entries
			.into_iter()
			.map(Into::into)
			.collect();
		let latest = get_grid_page(1, "updates", "newest")?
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
						entries: popular,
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
						entries: latest,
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

impl DynamicFilters for XArtHunter {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let mut filters: Vec<Filter> = vec![
			SelectFilter {
				id: Cow::Borrowed("order"),
				title: Some(Cow::Borrowed("Order")),
				options: vec![
					Cow::Borrowed("Any Order"),
					Cow::Borrowed("Popular"),
					Cow::Borrowed("Newest"),
				],
				ids: Some(vec![
					Cow::Borrowed("0"),
					Cow::Borrowed("popular"),
					Cow::Borrowed("newest"),
				]),
				default: Some(Cow::Borrowed("0")),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("quality"),
				title: Some(Cow::Borrowed("Quality")),
				options: vec![Cow::Borrowed("All Quality"), Cow::Borrowed("HD")],
				ids: Some(vec![Cow::Borrowed("0"), Cow::Borrowed("hd")]),
				default: Some(Cow::Borrowed("0")),
				..Default::default()
			}
			.into(),
		];

		if let Ok(doc) = Request::get(format!("{BASE_URL}/sort/newest/"))?.html() {
			if let Some(labels) = doc.select("#filter-a section[data-slot=tags] label") {
				let mut options: Vec<Cow<'static, str>> = Vec::new();
				let mut ids: Vec<Cow<'static, str>> = Vec::new();
				for label in labels {
					let name = label
						.select_first(".txt")
						.and_then(|e| e.text())
						.map(|t| t.trim().to_string())
						.unwrap_or_default();
					let value = label
						.select_first("input")
						.and_then(|e| e.attr("value"))
						.map(|v| v.trim().to_string())
						.unwrap_or_default();
					if !name.is_empty() && !value.is_empty() {
						options.push(Cow::Owned(name));
						ids.push(Cow::Owned(value));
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

impl DeepLinkHandler for XArtHunter {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("xarthunter.com") {
			return Ok(None);
		}
		let path = url
			.split("xarthunter.com")
			.nth(1)
			.unwrap_or("")
			.split('?')
			.next()
			.unwrap_or("");
		let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
		if segments.len() == 1 {
			return Ok(Some(DeepLinkResult::Manga {
				key: segments[0].to_string(),
			}));
		}
		Ok(None)
	}
}

fn get_grid_page(page: i32, content: &str, sort: &str) -> Result<MangaPageResult> {
	let url = format!(
		"{BASE_URL}/gridapi/?content={}&sort={}&mpage={page}",
		encode_uri_component(content),
		encode_uri_component(sort),
	);
	let doc = Request::get(&url)?
		.header("X-Requested-With", "XMLHttpRequest")
		.html()?;

	let mut entries = Vec::new();
	let mut figure_count = 0usize;
	if let Some(figures) = doc.select("figure") {
		for fig in figures {
			figure_count += 1;
			if fig.select_first(".icon-play").is_some() {
				continue;
			}
			if let Some(manga) = manga_from_element(&fig) {
				entries.push(manga);
			}
		}
	}

	Ok(MangaPageResult {
		entries,
		has_next_page: figure_count >= GRID_PAGE_SIZE,
	})
}

fn manga_from_element(element: &Element) -> Option<Manga> {
	let link = element.select_first("a")?;
	let href = link.attr("href")?;
	let key = normalize_key(&href);
	if key.is_empty() {
		return None;
	}

	let title = link
		.attr("title")
		.map(|t| t.trim().to_string())
		.filter(|t| !t.is_empty())
		.or_else(|| {
			let models: Vec<String> = element
				.select("a[href*=/model/]")?
				.filter_map(|e| e.text())
				.map(|t| t.trim().to_string())
				.filter(|t| !t.is_empty())
				.collect();
			if models.is_empty() {
				None
			} else {
				Some(models.join(", "))
			}
		})?;

	let cover = element.select_first("img").and_then(|img| img_attr(&img));

	Some(Manga {
		key: key.clone(),
		title,
		cover,
		url: Some(format!("{BASE_URL}/{key}/")),
		status: MangaStatus::Completed,
		content_rating: ContentRating::NSFW,
		viewer: Viewer::LeftToRight,
		..Default::default()
	})
}

fn img_attr(img: &Element) -> Option<String> {
	if let Some(srcset) = img.attr("srcset") {
		if let Some(first) = srcset.trim().split_whitespace().next() {
			if !first.is_empty() {
				return Some(resolve_url(first));
			}
		}
	}
	for attr in ["data-cfsrc", "data-src", "data-lazy-src", "src"] {
		if let Some(val) = img.attr(attr) {
			let val = val.trim();
			if !val.is_empty() {
				return Some(resolve_url(val));
			}
		}
	}
	None
}

fn normalize_key(input: &str) -> String {
	let trimmed = input
		.trim()
		.trim_start_matches("https://www.xarthunter.com")
		.trim_start_matches("http://www.xarthunter.com")
		.trim_start_matches("https://xarthunter.com")
		.trim_start_matches("http://xarthunter.com")
		.trim_matches('/');
	trimmed.to_string()
}

fn resolve_url(url: &str) -> String {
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

register_source!(
	XArtHunter,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
