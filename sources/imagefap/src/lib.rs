#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter,
	FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind,
	ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, SelectFilter,
	SortFilter, SortFilterDefault, Source, UpdateStrategy, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::{Document, Element},
		net::{Request, TimeUnit, set_rate_limit},
	},
	prelude::*,
};

const BASE_URL: &str = "https://www.imagefap.com";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const CATEGORIES: &[(&str, &str)] = &[
	("", "All Categories"),
	("70", "AI Generated"),
	("2", "Amateur"),
	("3", "Anal"),
	("66", "Animated GIFS"),
	("4", "Anime / Cartoon"),
	("39", "Arabian"),
	("5", "Asian"),
	("25", "Asses"),
	("6", "BBW"),
	("57", "Big cocks"),
	("8", "Big Tits"),
	("52", "Bizarre"),
	("7", "Black / Ebony"),
	("46", "Blondes"),
	("9", "Bondage / S&M"),
	("53", "Bukkake"),
	("54", "Captions"),
	("24", "CD / TV"),
	("32", "Celebrities"),
	("58", "CFNM"),
	("26", "Computer Generated"),
	("62", "Creampie"),
	("55", "Crossdressing"),
	("11", "Cumshot"),
	("12", "Double Penetration"),
	("44", "Downblouse"),
	("61", "Facial"),
	("50", "Fakes"),
	("36", "Feet"),
	("13", "Fetish"),
	("64", "Filthy Porn"),
	("42", "Flashing"),
	("45", "Funny/Oops"),
	("15", "Gang Bang"),
	("59", "Gaping / Stretching"),
	("16", "Gay"),
	("38", "Gothic"),
	("68", "Granny"),
	("40", "Hairy"),
	("63", "Handjob"),
	("29", "Hardcore"),
	("60", "Homemade"),
	("35", "Insertion"),
	("17", "Interracial"),
	("37", "Lactating"),
	("18", "Latina/Latino"),
	("1", "Lesbian"),
	("19", "Masturbation"),
	("20", "Mature"),
	("21", "Miscellaneous"),
	("69", "Old Men"),
	("22", "Oral"),
	("23", "Orgy / Groupsex"),
	("43", "Outdoors"),
	("56", "Panties"),
	("47", "Pornstars"),
	("33", "Pregnant"),
	("14", "Redhead"),
	("48", "Screencaps"),
	("65", "Shemale"),
	("30", "Softcore"),
	("51", "Squirting"),
	("34", "Swingers"),
	("28", "Teen"),
	("67", "Uniforms"),
	("41", "Upskirt"),
	("10", "Vintage"),
	("27", "Voyeur"),
];

struct ImageFap;

impl Source for ImageFap {
	fn new() -> Self {
		set_rate_limit(4, 1, TimeUnit::Seconds);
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
		let mut order = "0";
		let mut category = String::new();
		let mut filter_size = String::new();
		let mut filter_date = String::new();
		let mut exact_match = false;

		for filter in filters {
			match filter {
				FilterValue::Sort {
					id,
					index,
					ascending,
				} if id == "sort" => {
					sort_index = index;
					order = if ascending { "1" } else { "0" };
				}
				FilterValue::Select { id, value } if id == "category" => {
					category = value;
				}
				FilterValue::Select { id, value } if id == "size" => {
					filter_size = value;
				}
				FilterValue::Select { id, value } if id == "date" => {
					filter_date = value;
				}
				FilterValue::Check { id, value } if id == "exact" => {
					exact_match = value == 1;
				}
				_ => {}
			}
		}

		let mut url = if sort_index == 0 && !query_str.is_empty() {
			format!(
				"{BASE_URL}/gallery.php?search={}&submitbutton=Search%21&page={page}",
				encode_uri_component(&query_str)
			)
		} else {
			let sort = match sort_index {
				2 => "quality",
				3 => "pics",
				_ => "date",
			};
			let mut u = format!(
				"{BASE_URL}/gallery.php?type=1&gen=0&page={page}&sort={sort}&order={order}"
			);
			if !query_str.is_empty() {
				u.push_str("&search=");
				u.push_str(&encode_uri_component(&query_str));
			}
			u
		};
		if !category.is_empty() {
			url.push_str("&f=");
			url.push_str(&encode_uri_component(&category));
		}
		if !filter_size.is_empty() {
			url.push_str("&filter_size=");
			url.push_str(&encode_uri_component(&filter_size));
		}
		if !filter_date.is_empty() {
			url.push_str("&filter_date=");
			url.push_str(&encode_uri_component(&filter_date));
		}

		let doc = get_html(&url)?;
		let mut result = parse_gallery_list(&doc);
		if exact_match && !query_str.is_empty() {
			let words: Vec<String> = query_str
				.to_lowercase()
				.split_whitespace()
				.map(String::from)
				.collect();
			result.entries.retain(|m| {
				let title_lower = m.title.to_lowercase();
				words.iter().all(|w| title_lower.contains(w.as_str()))
			});
		}
		Ok(result)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let url = format!("{BASE_URL}/gallery.php?gid={}", manga.key);
		let doc = get_html(&url)?;

		if needs_details {
			if let Some(title) = extract_gallery_title(&doc) {
				manga.title = title;
			}

			if let Some(cover) = doc
				.select_first("a[href*='/photo/'] img")
				.and_then(|el| img_src(&el))
			{
				manga.cover = Some(cover);
			}

			let uploader = extract_uploader(&doc);
			manga.authors = uploader.clone().map(|u| vec![u]);

			let tags = extract_tags(&doc);
			if !tags.is_empty() {
				manga.tags = Some(tags.clone());
			}

			manga.description = build_description(&manga.key, uploader.as_deref(), &tags, &doc);
			manga.status = MangaStatus::Completed;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::LeftToRight;
			manga.update_strategy = UpdateStrategy::Never;
			manga.url = Some(url.clone());
		}

		if needs_chapters {
			let uploader = extract_uploader(&doc);
			manga.chapters = Some(vec![Chapter {
				key: manga.key.clone(),
				title: Some(String::from("Gallery")),
				chapter_number: Some(1.0),
				scanlators: uploader.map(|u| vec![u]),
				url: Some(url),
				..Default::default()
			}]);
		}

		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let gid = if chapter.key.is_empty() {
			&manga.key
		} else {
			&chapter.key
		};
		let gallery_url = format!("{BASE_URL}/gallery.php?gid={gid}");
		let doc = get_html(&gallery_url)?;

		let first_photo_id = doc
			.select_first("a[href*='/photo/']")
			.and_then(|el| el.attr("href"))
			.and_then(|href| extract_photo_id(&href))
			.ok_or_else(|| AidokuError::message("No photos found in gallery"))?;

		let max_page = extract_max_gallery_page(&doc);
		let mut reqs = Vec::with_capacity((max_page + 1) as usize);
		for p in 0..=max_page {
			let idx = p * 24;
			let photo_url = format!("{BASE_URL}/photo/{first_photo_id}/?gid={gid}&idx={idx}");
			reqs.push(Request::get(&photo_url)?.header("User-Agent", USER_AGENT));
		}

		let responses = Request::send_all(reqs);
		let mut seen_ids: Vec<String> = Vec::new();
		let mut pages: Vec<Page> = Vec::new();

		for resp_res in responses {
			let Ok(resp) = resp_res else {
				continue;
			};
			let Ok(photo_doc) = resp.get_html() else {
				continue;
			};
			if let Some(anchors) = photo_doc.select("a[original]") {
				for a in anchors {
					let Some(full_url) = a.attr("original") else {
						continue;
					};
					let trimmed = full_url.trim();
					if trimmed.is_empty() {
						continue;
					}
					let img_id = a.attr("imageid").unwrap_or_else(|| trimmed.to_string());
					if seen_ids.iter().any(|s| s == &img_id) {
						continue;
					}
					seen_ids.push(img_id);
					pages.push(Page {
						content: PageContent::url(trimmed.to_string()),
						..Default::default()
					});
				}
			}
		}

		if pages.is_empty() {
			return Err(AidokuError::message("Failed to extract gallery images"));
		}

		Ok(pages)
	}
}

impl ListingProvider for ImageFap {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let sort = match listing.id.as_str() {
			"quality" => "quality",
			"pics" => "pics",
			_ => "date",
		};
		let url = format!("{BASE_URL}/gallery.php?type=1&gen=0&page={page}&sort={sort}&order=0");
		let doc = get_html(&url)?;
		Ok(parse_gallery_list(&doc))
	}
}

impl Home for ImageFap {
	fn get_home(&self) -> Result<HomeLayout> {
		let reqs = vec![
			Request::get(format!(
				"{BASE_URL}/gallery.php?type=1&gen=0&page=1&sort=date&order=0"
			))?
			.header("User-Agent", USER_AGENT),
			Request::get(format!(
				"{BASE_URL}/gallery.php?type=1&gen=0&page=1&sort=quality&order=0"
			))?
			.header("User-Agent", USER_AGENT),
			Request::get(format!(
				"{BASE_URL}/gallery.php?type=1&gen=0&page=1&sort=pics&order=0"
			))?
			.header("User-Agent", USER_AGENT),
		];
		let mut resps = Request::send_all(reqs).into_iter();

		let latest_entries = resps
			.next()
			.and_then(|r| r.ok())
			.and_then(|r| r.get_html().ok())
			.map(|d| parse_gallery_list(&d).entries)
			.unwrap_or_default()
			.into_iter()
			.map(|m| m.into())
			.collect();

		let quality_entries = resps
			.next()
			.and_then(|r| r.ok())
			.and_then(|r| r.get_html().ok())
			.map(|d| parse_gallery_list(&d).entries)
			.unwrap_or_default()
			.into_iter()
			.map(|m| m.into())
			.collect();

		let pics_entries = resps
			.next()
			.and_then(|r| r.ok())
			.and_then(|r| r.get_html().ok())
			.map(|d| parse_gallery_list(&d).entries)
			.unwrap_or_default()
			.into_iter()
			.map(|m| m.into())
			.collect();

		Ok(HomeLayout {
			components: vec![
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
					title: Some(String::from("Top Quality")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: quality_entries,
						listing: Some(Listing {
							id: String::from("quality"),
							name: String::from("Top Quality"),
							kind: ListingKind::Default,
						}),
					},
				},
				HomeComponent {
					title: Some(String::from("Most Images")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: pics_entries,
						listing: Some(Listing {
							id: String::from("pics"),
							name: String::from("Most Images"),
							kind: ListingKind::Default,
						}),
					},
				},
			],
		})
	}
}

impl DynamicFilters for ImageFap {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let cat_ids: Vec<Cow<'static, str>> =
			CATEGORIES.iter().map(|(id, _)| Cow::Borrowed(*id)).collect();
		let cat_names: Vec<Cow<'static, str>> = CATEGORIES
			.iter()
			.map(|(_, name)| Cow::Borrowed(*name))
			.collect();

		Ok(vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort By")),
				can_ascend: true,
				options: vec![
					Cow::Borrowed("Relevance"),
					Cow::Borrowed("Added"),
					Cow::Borrowed("Quality"),
					Cow::Borrowed("Images"),
				],
				default: Some(SortFilterDefault {
					index: 0,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
			aidoku::CheckFilter {
				id: Cow::Borrowed("exact"),
				title: Some(Cow::Borrowed("Exact Match")),
				name: Some(Cow::Borrowed("Require all search words in title")),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("category"),
				title: Some(Cow::Borrowed("Category")),
				is_genre: true,
				uses_tag_style: false,
				options: cat_names,
				ids: Some(cat_ids),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("size"),
				title: Some(Cow::Borrowed("Gallery Size")),
				options: vec![
					Cow::Borrowed("Any size"),
					Cow::Borrowed("Small"),
					Cow::Borrowed("Medium"),
					Cow::Borrowed("Large"),
					Cow::Borrowed("Huge"),
				],
				ids: Some(vec![
					Cow::Borrowed(""),
					Cow::Borrowed("small"),
					Cow::Borrowed("medium"),
					Cow::Borrowed("large"),
					Cow::Borrowed("huge"),
				]),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("date"),
				title: Some(Cow::Borrowed("Date Added")),
				options: vec![
					Cow::Borrowed("Anytime"),
					Cow::Borrowed("Today"),
					Cow::Borrowed("This week"),
					Cow::Borrowed("This month"),
				],
				ids: Some(vec![
					Cow::Borrowed(""),
					Cow::Borrowed("today"),
					Cow::Borrowed("week"),
					Cow::Borrowed("month"),
				]),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for ImageFap {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("imagefap.com") {
			return Ok(None);
		}
		if let Some(gid) = extract_gid(&url) {
			return Ok(Some(DeepLinkResult::Manga { key: gid }));
		}
		Ok(None)
	}
}

fn get_html(url: &str) -> Result<Document> {
	Ok(Request::get(url)?.header("User-Agent", USER_AGENT).html()?)
}

fn parse_gallery_list(doc: &Document) -> MangaPageResult {
	let mut entries = Vec::new();
	if let Some(rows) = doc.select("tr[id]") {
		for row in rows {
			let Some(id_attr) = row.attr("id") else {
				continue;
			};
			let key = id_attr.trim();
			if key.is_empty() || !key.chars().all(|c| c.is_ascii_digit()) {
				continue;
			}
			let title = row
				.select_first("a.gal_title")
				.and_then(|el| el.text())
				.map(|s| s.trim().to_string())
				.filter(|s| !s.is_empty())
				.unwrap_or_else(|| format!("Gallery {key}"));

			let cover = row
				.next()
				.and_then(|next_tr| next_tr.select_first("img.gal_thumb, img"))
				.and_then(|img| img_src(&img));

			entries.push(Manga {
				key: key.to_string(),
				title,
				cover,
				content_rating: ContentRating::NSFW,
				..Default::default()
			});
		}
	}

	let has_next_page = doc
		.select("a")
		.map(|anchors| {
			anchors.into_iter().any(|a| {
				a.text()
					.map(|t| t.trim().eq_ignore_ascii_case(":: next ::"))
					.unwrap_or(false)
			})
		})
		.unwrap_or(false);

	MangaPageResult {
		entries,
		has_next_page,
	}
}

fn extract_gallery_title(doc: &Document) -> Option<String> {
	doc.select_first("font[size='4']")
		.or_else(|| doc.select_first("title"))
		.and_then(|el| el.text())
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty())
}

fn extract_uploader(doc: &Document) -> Option<String> {
	let text = doc.select_first("#menubar")?.text()?;
	let after = text.split("Uploaded by").nth(1)?;
	let user = after.split_whitespace().next()?.trim();
	if user.is_empty() {
		None
	} else {
		Some(user.to_string())
	}
}

fn extract_tags(doc: &Document) -> Vec<String> {
	let mut tags = Vec::new();
	if let Some(els) = doc.select("a[href*='/pics/']") {
		for el in els {
			if let Some(t) = el.text() {
				let trimmed = t.trim();
				if !trimmed.is_empty() && !tags.iter().any(|x| x == trimmed) {
					tags.push(trimmed.to_string());
				}
			}
		}
	}
	tags
}

fn build_description(
	gid: &str,
	uploader: Option<&str>,
	tags: &[String],
	doc: &Document,
) -> Option<String> {
	let mut parts = Vec::new();
	if let Some(u) = uploader {
		parts.push(format!("**Uploader**: {u}"));
	}
	if !tags.is_empty() {
		parts.push(format!("**Categories**: {}", tags.join(", ")));
	}
	let max_page = extract_max_gallery_page(doc);
	if max_page > 0 {
		parts.push(format!("**Gallery Pages**: {}", max_page + 1));
	}
	parts.push(format!("**Gallery ID**: {gid}"));
	Some(parts.join("\n\n"))
}

fn extract_max_gallery_page(doc: &Document) -> i32 {
	let mut max_p = 0;
	if let Some(anchors) = doc.select("a[href*='page=']") {
		for a in anchors {
			if let Some(href) = a.attr("href") {
				if let Some(after) = href.split("page=").nth(1) {
					let num_str = after.split('&').next().unwrap_or_default();
					if let Ok(p) = num_str.parse::<i32>() {
						if p > max_p {
							max_p = p;
						}
					}
				}
			}
		}
	}
	max_p
}

fn extract_gid(url: &str) -> Option<String> {
	if let Some(after) = url.split("gid=").nth(1) {
		let id = after.split(&['&', '#'][..]).next().unwrap_or_default();
		if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
			return Some(id.to_string());
		}
	}
	if let Some(after) = url.split("/pictures/").nth(1) {
		let id = after.split(&['/', '?', '#'][..]).next().unwrap_or_default();
		if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
			return Some(id.to_string());
		}
	}
	None
}

fn extract_photo_id(href: &str) -> Option<String> {
	let after = href.split("/photo/").nth(1)?;
	let id = after.split(&['/', '?', '#'][..]).next().unwrap_or_default();
	if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
		Some(id.to_string())
	} else {
		None
	}
}

fn img_src(el: &Element) -> Option<String> {
	let raw = el
		.attr("data-src")
		.or_else(|| el.attr("src"))
		.map(|s| s.trim().to_string())?;
	if raw.is_empty() || raw.starts_with("data:") {
		return None;
	}
	if raw.starts_with("//") {
		Some(format!("https:{raw}"))
	} else if raw.starts_with('/') {
		Some(format!("{BASE_URL}{raw}"))
	} else {
		Some(raw)
	}
}

register_source!(
	ImageFap,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
