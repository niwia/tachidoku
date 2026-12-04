#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter,
	FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind,
	ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, SelectFilter,
	Source, UpdateStrategy, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		defaults::defaults_get,
		html::Document,
		net::Request,
	},
	prelude::*,
};

const BASE_URL: &str = "https://rule34.xxx";

fn r34_get(url: &str) -> Result<Request> {
	let filter_ai = defaults_get::<bool>("filter_ai").unwrap_or(false);
	let cookie = if filter_ai {
		"filter_ai=1"
	} else {
		"filter_ai=0"
	};
	Ok(Request::get(url)?.header("Cookie", cookie))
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

fn query_param<'a>(url: &'a str, name: &str) -> Option<&'a str> {
	let query = url.split('?').nth(1)?.split('#').next()?;
	for pair in query.split('&') {
		if let Some((k, v)) = pair.split_once('=')
			&& k == name
		{
			return Some(v);
		}
	}
	None
}

fn entry_url(key: &str) -> Result<String> {
	let (kind, id) = key
		.split_once('/')
		.ok_or_else(|| AidokuError::message("Invalid entry key"))?;
	let action = if kind == "pool" { "show" } else { "view" };
	Ok(format!("{BASE_URL}/index.php?page={kind}&s={action}&id={id}"))
}

fn fetch_posts(page: i32, tags: &str) -> Result<MangaPageResult> {
	let combined = format!("{tags} -video");
	let encoded_tags = encode_uri_component(combined.trim());
	let pid = (page - 1).max(0) * 42;
	let url = format!("{BASE_URL}/index.php?page=post&s=list&tags={encoded_tags}&pid={pid}");
	let doc = r34_get(&url)?.html()?;

	let mut entries = Vec::new();
	if let Some(thumbs) = doc.select(".thumb") {
		for el in thumbs {
			let Some(href) = el.select_first("a").and_then(|a| a.attr("href")) else {
				continue;
			};
			let Some(id) = query_param(&href, "id") else {
				continue;
			};
			let img = el.select_first("img");
			let cover = img
				.as_ref()
				.and_then(|i| i.attr("src"))
				.map(|s| abs_url(&s));
			let tags_list = img
				.as_ref()
				.and_then(|i| i.attr("alt"))
				.map(|alt| {
					alt.split(' ')
						.filter(|t| {
							!t.is_empty()
								&& !t.starts_with("rating:")
								&& !t.starts_with("score:")
								&& !t.starts_with("user:")
						})
						.map(|t| t.replace('_', " "))
						.collect::<Vec<String>>()
				})
				.filter(|v| !v.is_empty());

			entries.push(Manga {
				key: format!("post/{id}"),
				title: format!("Post {id}"),
				cover,
				tags: tags_list,
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}

	let has_next_page = doc.select_first("#paginator a[alt=next]").is_some();
	Ok(MangaPageResult {
		entries,
		has_next_page,
	})
}

fn fetch_pools(page: i32) -> Result<MangaPageResult> {
	let pid = (page - 1).max(0) * 25;
	let url = format!("{BASE_URL}/index.php?page=pool&s=list&pid={pid}");
	let doc = r34_get(&url)?.html()?;

	let mut entries = Vec::new();
	if let Some(rows) = doc.select("#pool-index tbody tr") {
		for row in rows {
			let Some(link) = row.select_first("td a") else {
				continue;
			};
			let Some(href) = link.attr("href") else {
				continue;
			};
			let Some(id) = query_param(&href, "id") else {
				continue;
			};
			let title = link.text().unwrap_or_else(|| format!("Pool {id}"));
			entries.push(Manga {
				key: format!("pool/{id}"),
				title: title.trim().to_string(),
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}

	let has_next_page = doc.select_first("#paginator a[alt=next]").is_some();
	Ok(MangaPageResult {
		entries,
		has_next_page,
	})
}

fn original_image(doc: &Document) -> Result<String> {
	doc.select_first("a:contains(Original image)")
		.and_then(|el| el.attr("href"))
		.or_else(|| doc.select_first("img#image").and_then(|el| el.attr("src")))
		.map(|s| abs_url(&s))
		.ok_or_else(|| AidokuError::message("This post has no readable image."))
}

fn parse_date(s: &str) -> Option<i64> {
	// Format: "yyyy-MM-dd HH:mm:ss"
	let trimmed = s.trim();
	if trimmed.len() < 19 {
		return None;
	}
	let year: i64 = trimmed[0..4].parse().ok()?;
	let month: i64 = trimmed[5..7].parse().ok()?;
	let day: i64 = trimmed[8..10].parse().ok()?;
	let hour: i64 = trimmed[11..13].parse().ok()?;
	let min: i64 = trimmed[14..16].parse().ok()?;
	let sec: i64 = trimmed[17..19].parse().ok()?;
	Some(days_from_civil(year, month, day) * 86400 + hour * 3600 + min * 60 + sec)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
	let y = if m <= 2 { y - 1 } else { y };
	let era = if y >= 0 { y } else { y - 399 } / 400;
	let yoe = y - era * 400;
	let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	era * 146097 + doe - 719468
}

struct Rule34;

impl Source for Rule34 {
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
		let mut use_pools = false;

		for filter in filters {
			if let FilterValue::Select { id, value } = filter
				&& id == "catalogue"
			{
				use_pools = value == "pools";
			}
		}

		if use_pools {
			if !query_str.is_empty() {
				return Err(AidokuError::message(
					"The pool catalogue has no text search. Clear the search text.",
				));
			}
			return fetch_pools(page);
		}

		fetch_posts(page, &query_str)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let full_url = entry_url(&manga.key)?;
		let doc = r34_get(&full_url)?.html()?;
		let is_pool = manga.key.starts_with("pool/");

		if needs_details {
			if is_pool {
				manga.title = doc
					.select_first("#pool-show h4")
					.and_then(|el| el.text())
					.map(|s| s.trim().strip_prefix("Pool: ").unwrap_or(s.trim()).to_string())
					.unwrap_or_else(|| manga.key.clone());
				manga.description = doc
					.select_first("#pool-show > div")
					.and_then(|el| el.text())
					.map(|s| s.trim().to_string())
					.filter(|s| !s.is_empty());
				if manga.cover.is_none() {
					manga.cover = doc
						.select_first(".thumb img")
						.and_then(|el| el.attr("src"))
						.map(|s| abs_url(&s));
				}
			} else {
				let id = manga.key.split('/').nth(1).unwrap_or("");
				manga.title = format!("Post {id}");
				if let Some(artist_els) = doc.select("#tag-sidebar .tag-type-artist a[href*=page=post]") {
					let artists: Vec<String> = artist_els
						.filter_map(|el| el.text())
						.map(|s| s.trim().to_string())
						.filter(|s| !s.is_empty())
						.collect();
					if !artists.is_empty() {
						manga.artists = Some(artists);
					}
				}
				if let Some(tag_els) = doc.select("#tag-sidebar .tag a[href*=page=post]") {
					let tags: Vec<String> = tag_els
						.filter_map(|el| el.text())
						.map(|s| s.trim().to_string())
						.filter(|s| !s.is_empty())
						.collect();
					if !tags.is_empty() {
						manga.tags = Some(tags);
					}
				}
				if let Ok(orig) = original_image(&doc) {
					manga.cover = Some(orig);
				}

				let mut desc_parts = Vec::new();
				if let Some(rating) = doc
					.select_first("#stats li:contains(Rating:)")
					.and_then(|el| el.text())
				{
					let r = rating.trim();
					if !r.is_empty() {
						desc_parts.push(r.to_string());
					}
				}
				if let Some(score) = doc
					.select_first("#stats span[id^=psc]")
					.and_then(|el| el.text())
				{
					let s = score.trim();
					if !s.is_empty() {
						desc_parts.push(format!("Score: {s}"));
					}
				}
				if let Some(size) = doc
					.select_first("#stats li:contains(Size:)")
					.and_then(|el| el.text())
				{
					let s = size.trim().strip_prefix("Size:").unwrap_or(size.trim()).trim();
					if !s.is_empty() {
						desc_parts.push(format!("Size: {s}"));
					}
				}
				if let Some(uploader) = doc
					.select_first("#stats li:contains(Posted:) a")
					.and_then(|el| el.text())
				{
					let u = uploader.trim();
					if !u.is_empty() {
						desc_parts.push(format!("Uploader: {u}"));
					}
				}
				if let Some(title_val) = doc
					.select_first("input#title")
					.and_then(|el| el.attr("value"))
				{
					let t = title_val.trim();
					if !t.is_empty() {
						desc_parts.push(format!("Title: {t}"));
					}
				}
				if !desc_parts.is_empty() {
					manga.description = Some(desc_parts.join("\n"));
				}
			}

			manga.url = Some(full_url.clone());
			manga.status = MangaStatus::Completed;
			manga.update_strategy = UpdateStrategy::Never;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::LeftToRight;
		}

		if needs_chapters {
			let date_uploaded = if !is_pool {
				doc.select_first("#stats li:contains(Posted:)")
					.and_then(|el| el.own_text())
					.and_then(|t| {
						let stripped = t.trim().strip_prefix("Posted:").unwrap_or(t.trim()).trim();
						parse_date(stripped)
					})
			} else {
				None
			};

			manga.chapters = Some(vec![Chapter {
				key: manga.key.clone(),
				title: Some(String::from(if is_pool { "Pool" } else { "Post" })),
				chapter_number: Some(1.0),
				date_uploaded,
				url: Some(full_url),
				..Default::default()
			}]);
		}

		Ok(manga)
	}

	fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let full_url = entry_url(&chapter.key)?;
		let doc = r34_get(&full_url)?.html()?;

		if chapter.key.starts_with("pool/") {
			let mut post_urls = Vec::new();
			if let Some(thumbs) = doc.select("#pool-show .thumb") {
				for el in thumbs {
					let is_video = el
						.select_first("img")
						.and_then(|img| img.attr("alt"))
						.map(|alt| alt.split(' ').any(|t| t == "video"))
						.unwrap_or(false);
					if is_video {
						continue;
					}
					if let Some(href) = el.select_first("a").and_then(|a| a.attr("href")) {
						post_urls.push(abs_url(&href));
					}
				}
			}

			let mut reqs = Vec::with_capacity(post_urls.len());
			for u in &post_urls {
				reqs.push(r34_get(u)?);
			}
			let responses = Request::send_all(reqs);
			let mut pages = Vec::new();
			for resp_res in responses {
				if let Ok(resp) = resp_res
					&& let Ok(post_doc) = resp.get_html()
					&& let Ok(img_url) = original_image(&post_doc)
				{
					pages.push(Page {
						content: PageContent::url(img_url),
						..Default::default()
					});
				}
			}
			Ok(pages)
		} else {
			let img_url = original_image(&doc)?;
			Ok(vec![Page {
				content: PageContent::url(img_url),
				..Default::default()
			}])
		}
	}
}

impl ListingProvider for Rule34 {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		match listing.id.as_str() {
			"popular" => fetch_posts(page, "sort:score:desc"),
			"latest" => fetch_posts(page, "sort:updated:desc"),
			"pools" => fetch_pools(page),
			_ => Err(AidokuError::message("Unknown listing")),
		}
	}
}

impl Home for Rule34 {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular = fetch_posts(1, "sort:score:desc")?.entries;
		let latest = fetch_posts(1, "sort:updated:desc")?.entries;
		let pools = fetch_pools(1)?.entries;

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
				HomeComponent {
					title: Some(String::from("Pools")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: pools.into_iter().map(Into::into).collect(),
						listing: Some(Listing {
							id: String::from("pools"),
							name: String::from("Pools"),
							kind: ListingKind::Default,
						}),
					},
				},
			],
		})
	}
}

impl DynamicFilters for Rule34 {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		Ok(vec![
			SelectFilter {
				id: Cow::Borrowed("catalogue"),
				title: Some(Cow::Borrowed("Catalogue")),
				options: vec![Cow::Borrowed("Posts"), Cow::Borrowed("Pools")],
				ids: Some(vec![Cow::Borrowed("posts"), Cow::Borrowed("pools")]),
				default: Some(Cow::Borrowed("posts")),
				..Default::default()
			}
			.into(),
			Filter::note("Search posts using tags; use underscores within a tag and - to exclude a tag."),
		])
	}
}

impl DeepLinkHandler for Rule34 {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("rule34.xxx") || !url.contains("/index.php") {
			return Ok(None);
		}
		let Some(kind) = query_param(&url, "page") else {
			return Ok(None);
		};
		let Some(action) = query_param(&url, "s") else {
			return Ok(None);
		};
		if !((kind == "post" && action == "view") || (kind == "pool" && action == "show")) {
			return Ok(None);
		}
		let Some(id) = query_param(&url, "id") else {
			return Ok(None);
		};
		if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
			return Ok(None);
		}
		Ok(Some(DeepLinkResult::Manga {
			key: format!("{kind}/{id}"),
		}))
	}
}

register_source!(
	Rule34,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
