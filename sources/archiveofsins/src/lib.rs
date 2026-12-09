#![no_std]
use aidoku::{
	AidokuError, Chapter, CheckFilter, ContentRating, DeepLinkHandler, DeepLinkResult,
	DynamicFilters, Filter, FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout,
	Listing, ListingKind, ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent,
	Result, SelectFilter, SortFilter, SortFilterDefault, Source, TextFilter, UpdateStrategy,
	Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		defaults::{DefaultValue, defaults_get, defaults_set},
		html::{Document, Element},
		net::{Request, TimeUnit, set_rate_limit},
	},
	prelude::*,
};

const BASE_URL: &str = "https://archiveofsins.com";

const BOARDS: &[(&str, &str)] = &[
	("_", "All Boards"),
	("s", "/s/ - Sexy Beautiful Women"),
	("h", "/h/ - Hentai"),
	("hc", "/hc/ - Hardcore"),
	("u", "/u/ - Yuri"),
	("r", "/r/ - Adult Requests"),
	("hm", "/hm/ - Handsome Men"),
	("i", "/i/ - Oekaki"),
	("lgbt", "/lgbt/ - LGBT"),
	("soc", "/soc/ - Cams & Meetups"),
	("t", "/t/ - Torrents"),
	("talk", "/talk/ - Discussions"),
];

struct ArchiveOfSins;

impl Source for ArchiveOfSins {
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
		let query_str = query.unwrap_or_default().trim().to_string();

		if let Some(key) = extract_thread_key(&query_str) {
			let manga = self.get_manga_update(
				Manga {
					key,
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

		let mut board = String::from("_");
		let mut media_filter = String::from("image");
		let mut post_type = String::new();
		let mut group_by_threads = false;
		let mut sort_asc = false;
		let mut subject = String::new();
		let mut filename = String::new();

		for filter in filters {
			match filter {
				FilterValue::Select { id, value } if id == "board" => {
					if !value.is_empty() {
						board = value;
					}
				}
				FilterValue::Select { id, value } if id == "media" => {
					media_filter = value;
				}
				FilterValue::Select { id, value } if id == "post_type" => {
					post_type = value;
				}
				FilterValue::Check { id, value } if id == "group_threads" => {
					group_by_threads = value == 1;
				}
				FilterValue::Sort { id, index, .. } if id == "sort" => {
					sort_asc = index == 1;
				}
				FilterValue::Text { id, value } if id == "subject" => {
					subject = value.trim().to_string();
				}
				FilterValue::Text { id, value } if id == "filename" => {
					filename = value.trim().to_string();
				}
				_ => {}
			}
		}

		let page = page.max(1);
		let images_only = media_filter == "image";

		// Browse board directly when no search text/subject/filename is given
		if query_str.is_empty() && subject.is_empty() && filename.is_empty() {
			let browse_board = if board == "_" { "s" } else { board.as_str() };
			let url = if page == 1 {
				format!("{BASE_URL}/{browse_board}/")
			} else {
				format!("{BASE_URL}/{browse_board}/page/{page}/")
			};
			let doc = get_html(&url)?;
			return Ok(parse_posts_as_threads(&doc, images_only));
		}

		let doc = if page == 1 {
			let mut params: Vec<String> = Vec::new();
			if !query_str.is_empty() {
				params.push(format!("text={}", encode_uri_component(&query_str)));
			}
			if !subject.is_empty() {
				params.push(format!("subject={}", encode_uri_component(&subject)));
			}
			if !filename.is_empty() {
				params.push(format!("filename={}", encode_uri_component(&filename)));
			}
			if board != "_" {
				params.push(format!("boards[]={}", encode_uri_component(&board)));
			}
			if !media_filter.is_empty() {
				params.push(format!("filter={}", encode_uri_component(&media_filter)));
			}
			if !post_type.is_empty() {
				params.push(format!("type={}", encode_uri_component(&post_type)));
			}
			if group_by_threads {
				params.push(String::from("results=thread"));
			}
			if sort_asc {
				params.push(String::from("order=asc"));
			}
			params.push(String::from("submit_search_global=Search+on+all+boards"));

			let endpoint = format!("{BASE_URL}/{board}/search/");
			let resp = Request::post(&endpoint)?
				.header("Referer", BASE_URL)
				.header("Content-Type", "application/x-www-form-urlencoded")
				.body(params.join("&"))
				.send()?;
			let final_url = resp.get_url().unwrap_or(endpoint);
			defaults_set("last_search_url", DefaultValue::String(final_url));
			resp.get_html()?
		} else {
			let base_search = defaults_get::<String>("last_search_url").unwrap_or_default();
			if base_search.is_empty() {
				return Ok(MangaPageResult {
					entries: Vec::new(),
					has_next_page: false,
				});
			}
			let trimmed = base_search.trim_end_matches('/');
			let page_url = format!("{trimmed}/page/{page}/");
			get_html(&page_url)?
		};

		Ok(parse_posts_as_threads(&doc, images_only))
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		if !needs_details && !needs_chapters {
			return Ok(manga);
		}
		let (board, thread_id) = split_thread_key(&manga.key)
			.ok_or_else(|| AidokuError::message("Invalid thread key"))?;
		let url = format!("{BASE_URL}/{board}/thread/{thread_id}/");
		let doc = get_html(&url)?;

		if needs_details {
			if let Some(op) = doc.select_first("article.post") {
				let title = extract_post_title(&op)
					.unwrap_or_else(|| format!("/{board}/ Thread #{thread_id}"));
				manga.title = title;
				manga.cover = extract_post_thumb(&op).or_else(|| extract_first_thread_image(&doc));
				manga.authors = op
					.select_first(".post_author")
					.and_then(|e| e.text())
					.map(|s| s.trim().to_string())
					.filter(|s| !s.is_empty())
					.map(|a| vec![a]);
				manga.tags = Some(vec![format!("/{board}/")]);

				let op_text = extract_post_text(&op);
				let img_count = count_thread_images(&doc);
				let mut desc_parts = vec![format!("**Board**: /{board}/")];
				desc_parts.push(format!("**Images/GIFs**: {img_count}"));
				if let Some(t) = op_text {
					desc_parts.push(t);
				}
				manga.description = Some(desc_parts.join("\n\n"));
			}
			manga.status = MangaStatus::Completed;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::LeftToRight;
			manga.update_strategy = UpdateStrategy::Always;
			manga.url = Some(url.clone());
		}

		if needs_chapters {
			manga.chapters = Some(vec![Chapter {
				key: manga.key.clone(),
				title: Some(format!("/{board}/ #{thread_id}")),
				chapter_number: Some(1.0),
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
		let (board, thread_id) =
			split_thread_key(key).ok_or_else(|| AidokuError::message("Invalid thread key"))?;
		let url = format!("{BASE_URL}/{board}/thread/{thread_id}/");
		let doc = get_html(&url)?;

		let mut image_pages: Vec<Page> = Vec::new();
		let mut text_pages: Vec<Page> = Vec::new();
		let mut seen_urls: Vec<String> = Vec::new();

		if let Some(posts) = doc.select("article.post") {
			for post in posts {
				let comment = extract_post_text(&post);
				if let Some(full_url) = extract_post_image_url(&post) {
					if !seen_urls.iter().any(|u| u == &full_url) {
						seen_urls.push(full_url.clone());
						image_pages.push(Page {
							content: PageContent::url(full_url),
							has_description: comment.is_some(),
							description: comment.clone(),
							..Default::default()
						});
					}
				} else if let Some(txt) = comment {
					let author = post
						.select_first(".post_author")
						.and_then(|e| e.text())
						.unwrap_or_else(|| String::from("Anonymous"));
					let pid = post.attr("id").unwrap_or_default();
					text_pages.push(Page {
						content: PageContent::text(format!("### {author} (No.{pid})\n\n{txt}")),
						..Default::default()
					});
				}
			}
		}

		if !image_pages.is_empty() {
			return Ok(image_pages);
		}
		if !text_pages.is_empty() {
			return Ok(text_pages);
		}

		Err(AidokuError::message(
			"No readable images or posts found in thread",
		))
	}
}

impl ListingProvider for ArchiveOfSins {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let board = if listing.id.is_empty() {
			"s"
		} else {
			listing.id.as_str()
		};
		let page = page.max(1);
		let url = if page == 1 {
			format!("{BASE_URL}/{board}/")
		} else {
			format!("{BASE_URL}/{board}/page/{page}/")
		};
		let doc = get_html(&url)?;
		Ok(parse_posts_as_threads(&doc, true))
	}
}

impl Home for ArchiveOfSins {
	fn get_home(&self) -> Result<HomeLayout> {
		let reqs = vec![
			Request::get(format!("{BASE_URL}/s/"))?,
			Request::get(format!("{BASE_URL}/h/"))?,
		];
		let mut resps = Request::send_all(reqs).into_iter();

		let s_entries = resps
			.next()
			.and_then(|r| r.ok())
			.and_then(|r| r.get_html().ok())
			.map(|d| parse_posts_as_threads(&d, true).entries)
			.unwrap_or_default()
			.into_iter()
			.map(Into::into)
			.collect();

		let h_entries = resps
			.next()
			.and_then(|r| r.ok())
			.and_then(|r| r.get_html().ok())
			.map(|d| parse_posts_as_threads(&d, true).entries)
			.unwrap_or_default()
			.into_iter()
			.map(Into::into)
			.collect();

		Ok(HomeLayout {
			components: vec![
				HomeComponent {
					title: Some(String::from("/s/ - Sexy Beautiful Women")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: s_entries,
						listing: Some(Listing {
							id: String::from("s"),
							name: String::from("/s/ - Sexy Beautiful Women"),
							kind: ListingKind::Default,
						}),
					},
				},
				HomeComponent {
					title: Some(String::from("/h/ - Hentai")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: h_entries,
						listing: Some(Listing {
							id: String::from("h"),
							name: String::from("/h/ - Hentai"),
							kind: ListingKind::Default,
						}),
					},
				},
			],
		})
	}
}

impl DynamicFilters for ArchiveOfSins {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let board_ids: Vec<Cow<'static, str>> =
			BOARDS.iter().map(|(id, _)| Cow::Borrowed(*id)).collect();
		let board_names: Vec<Cow<'static, str>> =
			BOARDS.iter().map(|(_, name)| Cow::Borrowed(*name)).collect();

		Ok(vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Order")),
				can_ascend: false,
				options: vec![
					Cow::Borrowed("Latest Posts First"),
					Cow::Borrowed("Oldest Posts First"),
				],
				default: Some(SortFilterDefault {
					index: 0,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("board"),
				title: Some(Cow::Borrowed("Board")),
				is_genre: true,
				options: board_names,
				ids: Some(board_ids),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("media"),
				title: Some(Cow::Borrowed("Media")),
				options: vec![
					Cow::Borrowed("Only With Images"),
					Cow::Borrowed("All Posts"),
					Cow::Borrowed("Only Without Images"),
				],
				ids: Some(vec![
					Cow::Borrowed("image"),
					Cow::Borrowed(""),
					Cow::Borrowed("text"),
				]),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("post_type"),
				title: Some(Cow::Borrowed("Post Type")),
				options: vec![
					Cow::Borrowed("All"),
					Cow::Borrowed("Only Opening Posts"),
					Cow::Borrowed("Only Reply Posts"),
				],
				ids: Some(vec![
					Cow::Borrowed(""),
					Cow::Borrowed("op"),
					Cow::Borrowed("posts"),
				]),
				..Default::default()
			}
			.into(),
			CheckFilter {
				id: Cow::Borrowed("group_threads"),
				title: Some(Cow::Borrowed("Grouped By Threads")),
				name: Some(Cow::Borrowed("Show one result per thread")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("subject"),
				title: Some(Cow::Borrowed("Subject")),
				placeholder: Some(Cow::Borrowed("Thread subject")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("filename"),
				title: Some(Cow::Borrowed("Filename")),
				placeholder: Some(Cow::Borrowed("e.g. ariel.jpg")),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for ArchiveOfSins {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("archiveofsins.com") {
			return Ok(None);
		}
		Ok(extract_thread_key(&url).map(|key| DeepLinkResult::Manga { key }))
	}
}

fn get_html(url: &str) -> Result<Document> {
	Ok(Request::get(url)?.header("Referer", BASE_URL).html()?)
}

fn parse_posts_as_threads(doc: &Document, images_only: bool) -> MangaPageResult {
	let mut entries: Vec<Manga> = Vec::new();
	if let Some(posts) = doc.select("article.post") {
		for post in posts {
			let Some(thread_href) = post
				.select_first("a[href*='/thread/']")
				.and_then(|e| e.attr("href"))
			else {
				continue;
			};
			let Some(key) = extract_thread_key(&thread_href) else {
				continue;
			};
			if entries.iter().any(|m| m.key == key) {
				continue;
			}
			let has_readable_image = extract_post_image_url(&post).is_some();
			if images_only && !has_readable_image {
				continue;
			}
			let board = post
				.attr("data-board")
				.unwrap_or_else(|| key.split('/').next().unwrap_or_default().to_string());
			let title = extract_post_title(&post)
				.map(|t| format!("[/{board}/] {t}"))
				.unwrap_or_else(|| format!("/{board}/ Thread"));
			let cover = extract_post_thumb(&post).or_else(|| extract_post_image_url(&post));

			entries.push(Manga {
				key,
				title,
				cover,
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}

	let has_next_page = doc
		.select(".paginate a, .pagination a")
		.map(|els| {
			els.into_iter()
				.any(|a| a.text().map(|t| t.contains("Next")).unwrap_or(false))
		})
		.unwrap_or(false);

	MangaPageResult {
		entries,
		has_next_page,
	}
}

fn extract_thread_key(url: &str) -> Option<String> {
	let after = url.split("/thread/").nth(1)?;
	let thread_id = after.split(['/', '?', '#']).next()?;
	if thread_id.is_empty() || !thread_id.chars().all(|c| c.is_ascii_digit()) {
		return None;
	}
	let before = url.split("/thread/").next()?;
	let board = before.trim_end_matches('/').rsplit('/').next()?;
	if board.is_empty() || board.contains('.') || board.contains(':') {
		return None;
	}
	Some(format!("{board}/{thread_id}"))
}

fn split_thread_key(key: &str) -> Option<(&str, &str)> {
	let (board, thread_id) = key.split_once('/')?;
	if board.is_empty() || thread_id.is_empty() {
		return None;
	}
	Some((board, thread_id))
}

fn is_supported_image(url: &str) -> bool {
	let lower = url.split(['?', '#']).next().unwrap_or(url).to_lowercase();
	lower.ends_with(".jpg")
		|| lower.ends_with(".jpeg")
		|| lower.ends_with(".png")
		|| lower.ends_with(".webp")
		|| lower.ends_with(".gif")
}

fn extract_post_image_url(post: &Element) -> Option<String> {
	let href = post
		.select_first("a.thread_image_link")
		.and_then(|e| e.attr("href"))?;
	let trimmed = href.trim();
	if trimmed.is_empty() || !is_supported_image(trimmed) {
		return None;
	}
	Some(abs_url(trimmed))
}

fn extract_post_thumb(post: &Element) -> Option<String> {
	let src = post
		.select_first("img.post_image")
		.and_then(|e| e.attr("src"))?;
	let trimmed = src.trim();
	if trimmed.is_empty() || trimmed.starts_with("./") {
		return None;
	}
	Some(abs_url(trimmed))
}

fn extract_first_thread_image(doc: &Document) -> Option<String> {
	doc.select("article.post")?
		.into_iter()
		.find_map(|p| extract_post_thumb(&p).or_else(|| extract_post_image_url(&p)))
}

fn count_thread_images(doc: &Document) -> usize {
	doc.select("article.post")
		.map(|els| {
			els.into_iter()
				.filter(|p| extract_post_image_url(p).is_some())
				.count()
		})
		.unwrap_or(0)
}

fn extract_post_title(post: &Element) -> Option<String> {
	if let Some(title) = post
		.select_first("h2.post_title")
		.and_then(|e| e.text())
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty())
	{
		return Some(title);
	}
	extract_post_text(post).map(|t| {
		let mut chars = t.chars();
		let clipped: String = chars.by_ref().take(72).collect();
		if chars.next().is_some() {
			format!("{clipped}...")
		} else {
			clipped
		}
	})
}

fn extract_post_text(post: &Element) -> Option<String> {
	let text = post.select_first(".text")?.text()?;
	let trimmed = text.trim();
	if trimmed.is_empty() {
		None
	} else {
		Some(trimmed.to_string())
	}
}

fn abs_url(url: &str) -> String {
	if url.starts_with("//") {
		format!("https:{url}")
	} else if url.starts_with('/') {
		format!("{BASE_URL}{url}")
	} else {
		url.to_string()
	}
}

register_source!(
	ArchiveOfSins,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
