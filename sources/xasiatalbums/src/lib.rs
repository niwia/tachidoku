#![no_std]
use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter, FilterValue,
	Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind, ListingProvider,
	Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, SelectFilter, Source, Viewer,
	alloc::{String, Vec, borrow::Cow, collections::BTreeSet, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::net::Request,
	prelude::*,
};

const BASE_URL: &str = "https://www.xasiat.com";
const ITEMS_PER_PAGE: usize = 12;

const CATEGORIES: &[(&str, &str)] = &[
	("Allgravure", "albums/tags/allgravure"),
	("Amateur", "albums/categories/amateur3"),
	("Artgravia", "albums/tags/artgravia"),
	("Bejean On Line", "albums/tags/bejean-on-line"),
	("Big Comic Spirits", "albums/tags/big-comic-spirits"),
	("Bikini", "albums/tags/bikini"),
	("Black", "albums/tags/black"),
	("Bluecake", "albums/tags/bluecake"),
	("Bunny", "albums/tags/bunny"),
	("China & Taiwan", "albums/categories/china-taiwan"),
	("Cosplay", "albums/tags/cosplay"),
	("Djawa", "albums/tags/djawa"),
	("Espacia Korea", "albums/tags/espacia-korea"),
	("Fantia", "albums/tags/fantia"),
	("Flash", "albums/tags/flash"),
	("Friday", "albums/tags/friday"),
	("Friday Digital Photobook", "albums/tags/friday-digital-photobook"),
	("Friday Gold", "albums/tags/friday-gold"),
	("Gals", "albums/tags/gals"),
	("Girls", "albums/tags/girls"),
	("Girlz-High", "albums/tags/girlz-high"),
	("Graphis", "albums/tags/graphis"),
	("Gravure Idols", "albums/categories/gravure-idols"),
	("Japan", "albums/tags/japan"),
	("Japanese", "albums/tags/japanese"),
	("JAV & AV Models", "albums/categories/jav"),
	("JAV Amateur", "albums/categories/jav-amateur"),
	("JVID", "albums/tags/jvid"),
	("Korean", "albums/tags/korean"),
	("Leehee Express", "albums/tags/leehee-express"),
	("Loozy", "albums/tags/loozy"),
	("Lovepop", "albums/tags/lovepop"),
	("Maid", "albums/tags/maid"),
	("Night", "albums/tags/night"),
	("Nude", "albums/tags/nude"),
	("Onlyfans", "albums/tags/onlyfans"),
	("Patreon", "albums/tags/patreon"),
	("Photobook", "albums/tags/photobook"),
	("Pure Media", "albums/tags/pure-media"),
	("School", "albums/tags/school"),
	("Shonen Magazine", "albums/tags/shonen-magazine"),
	("Shonen Sunday", "albums/tags/shonen-sunday"),
	("South Korea", "albums/categories/korea"),
	("Southeast Asia", "albums/categories/southeast-asia"),
	("Summertime", "albums/tags/summertime"),
	("Swimsuit", "albums/tags/swimsuit"),
	("Teen", "albums/tags/teen"),
	("Tiny Body", "albums/tags/tiny-body"),
	("Uniform", "albums/tags/uniform"),
	("Weekly Playboy", "albums/tags/weekly-playboy"),
	("Western Girls", "albums/categories/western-girls"),
	("Xiaoyu", "albums/tags/xiaoyu"),
	("Xiuren", "albums/tags/xiuren"),
	("Yanmaga Web", "albums/tags/yanmaga-web"),
	("Young Champion", "albums/tags/young-champion"),
	("Young Jump", "albums/tags/young-jump"),
	("Young Magazine", "albums/tags/young-magazine"),
	("Yuuhui", "albums/tags/yuuhui"),
];

struct XAsiatAlbums;

impl Source for XAsiatAlbums {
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
			return search_query(
				"search/search/",
				"list_albums_albums_list_search_result",
				page,
				&[("q", &query_str)],
			);
		}

		let mut category = String::new();
		for filter in filters {
			if let FilterValue::Select { id, value } = filter {
				if id == "category" {
					category = value;
				}
			}
		}

		if !category.is_empty() {
			search_query(&category, "list_albums_common_albums_list", page, &[])
		} else {
			search_query(
				"albums/",
				"list_albums_common_albums_list",
				page,
				&[("sort_by", "post_date")],
			)
		}
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let key = normalize_key(&manga.key);
		let url = format!("{BASE_URL}/{key}/");
		let doc = Request::get(&url)?
			.header("X-Requested-With", "XMLHttpRequest")
			.html()?;

		if needs_details {
			if let Some(title) = doc
				.select_first(".entry-title")
				.and_then(|e| e.text())
				.map(|t| t.trim().to_string())
				.filter(|t| !t.is_empty())
			{
				manga.title = title;
			}

			manga.description = doc
				.select_first("meta[property=og:description]")
				.and_then(|e| e.attr("content"))
				.map(|t| t.trim().to_string())
				.filter(|t| !t.is_empty());

			if let Some(og_image) = doc
				.select_first("meta[property=og:image]")
				.and_then(|e| e.attr("content"))
				.map(|t| t.trim().to_string())
				.filter(|t| !t.is_empty())
			{
				manga.cover = Some(resolve_url(&og_image));
			}

			let mut tags = Vec::new();
			if let Some(links) = doc.select(".info-content a") {
				for a in links {
					let text = a.text().unwrap_or_default().trim().to_string();
					let href = a.attr("href").unwrap_or_default();
					if !text.is_empty() && href.contains("/albums/") {
						tags.push(text);
					}
				}
			}
			if !tags.is_empty() {
				manga.tags = Some(tags);
			}

			manga.url = Some(url);
			manga.status = MangaStatus::Completed;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::LeftToRight;
		}

		if needs_chapters {
			manga.chapters = Some(vec![Chapter {
				key,
				title: Some(String::from("Photobook")),
				chapter_number: Some(1.0),
				..Default::default()
			}]);
		}

		Ok(manga)
	}

	fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let key = normalize_key(&chapter.key);
		let url = format!("{BASE_URL}/{key}/");
		let doc = Request::get(&url)?
			.header("X-Requested-With", "XMLHttpRequest")
			.html()?;

		let mut seen = BTreeSet::new();
		let mut pages = Vec::new();
		if let Some(links) = doc.select("a.item[href], a[href*='/get_image/']") {
			for link in links {
				if let Some(href) = link.attr("href") {
					let href = href.trim();
					if !href.is_empty() && href.contains("/get_image/") {
						let full = resolve_url(href);
						if seen.insert(full.clone()) {
							pages.push(Page {
								content: PageContent::url(full),
								..Default::default()
							});
						}
					}
				}
			}
		}

		Ok(pages)
	}
}

impl ListingProvider for XAsiatAlbums {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		match listing.id.as_str() {
			"latest" => search_query(
				"albums/",
				"list_albums_common_albums_list",
				page,
				&[("sort_by", "post_date")],
			),
			_ => search_query(
				"albums/",
				"list_albums_common_albums_list",
				page,
				&[("sort_by", "album_viewed_week")],
			),
		}
	}
}

impl Home for XAsiatAlbums {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular = search_query(
			"albums/",
			"list_albums_common_albums_list",
			1,
			&[("sort_by", "album_viewed_week")],
		)?
		.entries
		.into_iter()
		.map(Into::into)
		.collect();

		let latest = search_query(
			"albums/",
			"list_albums_common_albums_list",
			1,
			&[("sort_by", "post_date")],
		)?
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

impl DynamicFilters for XAsiatAlbums {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let mut options: Vec<Cow<'static, str>> = Vec::with_capacity(CATEGORIES.len() + 1);
		let mut ids: Vec<Cow<'static, str>> = Vec::with_capacity(CATEGORIES.len() + 1);
		options.push(Cow::Borrowed("None"));
		ids.push(Cow::Borrowed(""));
		for &(name, path) in CATEGORIES {
			options.push(Cow::Borrowed(name));
			ids.push(Cow::Borrowed(path));
		}

		Ok(vec![
			SelectFilter {
				id: Cow::Borrowed("category"),
				title: Some(Cow::Borrowed("Category")),
				options,
				ids: Some(ids),
				default: Some(Cow::Borrowed("")),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for XAsiatAlbums {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("xasiat.com") || !url.contains("/albums/") {
			return Ok(None);
		}
		let key = normalize_key(&url);
		if key.is_empty() {
			return Ok(None);
		}
		Ok(Some(DeepLinkResult::Manga { key }))
	}
}

fn search_query(
	path: &str,
	block_id: &str,
	page: i32,
	params: &[(&str, &str)],
) -> Result<MangaPageResult> {
	let page = page.max(1) as usize;
	let offset = ((page - 1) * ITEMS_PER_PAGE) + 1;
	let clean_path = path.trim_matches('/');

	let mut url = format!(
		"{BASE_URL}/{clean_path}/?mode=async&function=get_block&block_id={}&from={offset}",
		encode_uri_component(block_id),
	);
	if block_id.contains("search") {
		url.push_str(&format!("&from_albums={offset}"));
	}
	for &(k, v) in params {
		url.push_str(&format!(
			"&{}={}",
			encode_uri_component(k),
			encode_uri_component(v)
		));
	}

	let doc = Request::get(&url)?
		.header("X-Requested-With", "XMLHttpRequest")
		.html()?;

	let mut seen = BTreeSet::new();
	let mut entries = Vec::new();
	if let Some(links) = doc.select(".list-albums .item a[href]") {
		for link in links {
			let Some(href) = link.attr("href") else {
				continue;
			};
			let href = href.trim();
			if href.is_empty() || !href.contains("/albums/") {
				continue;
			}
			let key = normalize_key(href);
			if key.is_empty() || !seen.insert(key.clone()) {
				continue;
			}

			let img = link.select_first("img");
			let title = link
				.attr("title")
				.map(|t| t.trim().to_string())
				.filter(|t| !t.is_empty())
				.or_else(|| {
					img.as_ref()
						.and_then(|i| i.attr("alt"))
						.map(|t| t.trim().to_string())
						.filter(|t| !t.is_empty())
				})
				.unwrap_or_default();

			let cover = img.and_then(|i| {
				i.attr("data-original")
					.map(|s| s.trim().to_string())
					.filter(|s| !s.is_empty())
					.or_else(|| {
						i.attr("src")
							.map(|s| s.trim().to_string())
							.filter(|s| !s.is_empty())
					})
					.map(|s| resolve_url(&s))
			});

			entries.push(Manga {
				key: key.clone(),
				title,
				cover,
				url: Some(format!("{BASE_URL}/{key}/")),
				status: MangaStatus::Completed,
				content_rating: ContentRating::NSFW,
				viewer: Viewer::LeftToRight,
				..Default::default()
			});
		}
	}

	let has_next_link = doc
		.select(".pagination a[href], .pages a[href], .pager a[href]")
		.map(|els| {
			els.into_iter().any(|el| {
				el.text()
					.map(|t| t.to_ascii_lowercase().contains("next"))
					.unwrap_or(false)
			})
		})
		.unwrap_or(false);
	let has_next_page = has_next_link || entries.len() >= ITEMS_PER_PAGE;

	Ok(MangaPageResult {
		entries,
		has_next_page,
	})
}

fn normalize_key(input: &str) -> String {
	input
		.split('?')
		.next()
		.unwrap_or("")
		.trim()
		.trim_start_matches("https://www.xasiat.com")
		.trim_start_matches("http://www.xasiat.com")
		.trim_start_matches("https://xasiat.com")
		.trim_start_matches("http://xasiat.com")
		.trim_matches('/')
		.to_string()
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
	XAsiatAlbums,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
