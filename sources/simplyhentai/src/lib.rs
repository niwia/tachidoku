#![no_std]
use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter, FilterValue,
	Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind, ListingProvider,
	Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, SortFilter, SortFilterDefault,
	Source, TextFilter, UpdateStrategy, Viewer,
	alloc::{String, Vec, borrow::Cow, format, vec},
	helpers::uri::encode_uri_component,
	imports::{defaults::defaults_get, net::Request},
	prelude::*,
};
use serde::Deserialize;

const BASE_URL: &str = "https://www.simply-hentai.com";
const API_URL: &str = "https://api.simply-hentai.com/v3";

#[derive(Deserialize)]
struct SHList<T> {
	pagination: SHPagination,
	data: T,
}

#[derive(Deserialize)]
struct SHPagination {
	next: Option<i32>,
}

#[derive(Deserialize)]
struct SHWrapper {
	object: SHObject,
}

#[derive(Deserialize)]
struct SHDataAlbum {
	albums: Vec<SHObject>,
}

#[derive(Deserialize)]
struct SHObject {
	preview: SHImage,
	series: SHTag,
	slug: String,
	title: String,
}

impl SHObject {
	fn into_manga(self) -> Manga {
		let key = format!("{}/{}", self.series.slug, self.slug);
		Manga {
			key: key.clone(),
			title: self.title,
			cover: Some(self.preview.sizes.thumb),
			url: Some(format!("{BASE_URL}/{key}")),
			content_rating: ContentRating::NSFW,
			..Default::default()
		}
	}
}

#[derive(Deserialize)]
struct SHImage {
	page_num: i32,
	sizes: SHSizes,
}

#[derive(Deserialize)]
struct SHSizes {
	full: String,
	thumb: String,
}

#[derive(Deserialize)]
struct SHTag {
	slug: String,
	title: String,
}

#[derive(Deserialize)]
struct SHAlbum {
	data: SHData,
}

#[derive(Deserialize)]
struct SHData {
	artists: Vec<SHTag>,
	characters: Vec<SHTag>,
	created_at: String,
	description: Option<String>,
	preview: SHImage,
	series: SHTag,
	slug: String,
	tags: Vec<SHTag>,
	title: String,
	translators: Vec<SHTag>,
}

#[derive(Deserialize)]
struct SHAlbumPages {
	data: SHPagesData,
}

#[derive(Deserialize)]
struct SHPagesData {
	pages: Vec<SHImage>,
}

struct SimplyHentai;

impl Source for SimplyHentai {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let query_str = query.unwrap_or_default();
		let lang_cap = capitalize_first(get_lang_name());

		let mut params: Vec<String> = vec![
			format!("query={}", encode_uri_component(query_str.trim())),
			format!("page={page}"),
			format!("filter[language][0]={}", encode_uri_component(&lang_cap)),
		];

		let mut blacklist = String::new();

		for filter in filters {
			match filter {
				FilterValue::Sort { id, index, .. } if id == "sort" => {
					let order = match index {
						1 => "upload-date",
						2 => "popularity",
						_ => "",
					};
					params.push(format!("sort={order}"));
				}
				FilterValue::Text { id, value } => {
					let trimmed = value.trim();
					if trimmed.is_empty() {
						continue;
					}
					match id.as_str() {
						"series" => {
							params.push(format!(
								"filter[series_title][0]={}",
								encode_uri_component(trimmed)
							));
						}
						"tags" | "artists" | "translators" | "characters" => {
							for (idx, item) in trimmed
								.split(',')
								.map(str::trim)
								.filter(|s| !s.is_empty())
								.enumerate()
							{
								params.push(format!(
									"filter[{id}][{idx}]={}",
									encode_uri_component(item)
								));
							}
						}
						"blacklist" => {
							blacklist = String::from(trimmed);
						}
						_ => {}
					}
				}
				_ => {}
			}
		}

		params.push(format!("blacklist={}", encode_uri_component(&blacklist)));

		let url = format!("{API_URL}/search/complex?{}", params.join("&"));
		let res: SHList<Vec<SHWrapper>> = Request::get(&url)?.json_owned()?;

		Ok(MangaPageResult {
			entries: res
				.data
				.into_iter()
				.map(|w| w.object.into_manga())
				.collect(),
			has_next_page: res.pagination.next.is_some(),
		})
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let slug = extract_slug(&manga.key);
		let url = format!("{API_URL}/manga/{slug}");
		let album = Request::get(&url)?.json_owned::<SHAlbum>()?.data;
		let path = format!("{}/{}", album.series.slug, album.slug);

		if needs_details {
			manga.key = path.clone();
			manga.title = album.title.clone();
			manga.cover = Some(album.preview.sizes.thumb.clone());
			manga.url = Some(format!("{BASE_URL}/{path}"));

			let artists: Vec<String> = album.artists.iter().map(|a| a.title.clone()).collect();
			if !artists.is_empty() {
				manga.artists = Some(artists.clone());
				manga.authors = Some(artists);
			} else {
				manga.artists = None;
				manga.authors = None;
			}

			let tags: Vec<String> = album.tags.iter().map(|t| t.title.clone()).collect();
			manga.tags = if tags.is_empty() { None } else { Some(tags) };

			let mut desc_parts = Vec::new();
			if let Some(ref d) = album.description {
				let trimmed = d.trim();
				if !trimmed.is_empty() {
					desc_parts.push(String::from(trimmed));
				}
			}
			if !album.series.title.is_empty() {
				desc_parts.push(format!("**Series**: {}", album.series.title));
			}
			if !album.characters.is_empty() {
				let chars: Vec<&str> = album.characters.iter().map(|c| c.title.as_str()).collect();
				desc_parts.push(format!("**Characters**: {}", chars.join(", ")));
			}
			manga.description = if desc_parts.is_empty() {
				None
			} else {
				Some(desc_parts.join("\n\n"))
			};

			manga.status = MangaStatus::Completed;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::RightToLeft;
			manga.update_strategy = UpdateStrategy::Never;
		}

		if needs_chapters {
			let scanlators: Vec<String> = album
				.translators
				.iter()
				.map(|t| t.title.clone())
				.collect();
			let date_uploaded = parse_iso8601(&album.created_at);

			manga.chapters = Some(vec![Chapter {
				key: album.slug.clone(),
				title: Some(String::from("Chapter")),
				chapter_number: Some(1.0),
				date_uploaded,
				scanlators: if scanlators.is_empty() {
					None
				} else {
					Some(scanlators)
				},
				url: Some(format!("{BASE_URL}/{path}/all-pages")),
				..Default::default()
			}]);
		}

		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let slug = if !chapter.key.is_empty() {
			extract_slug(&chapter.key)
		} else {
			extract_slug(&manga.key)
		};
		let url = format!("{API_URL}/manga/{slug}/pages");
		let mut pages = Request::get(&url)?
			.json_owned::<SHAlbumPages>()?
			.data
			.pages;
		pages.sort_by_key(|p| p.page_num);

		Ok(pages
			.into_iter()
			.map(|p| Page {
				content: PageContent::url(p.sizes.full),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for SimplyHentai {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let sort = match listing.id.as_str() {
			"latest" => Some("newest"),
			_ => None,
		};
		get_language_list(page, sort)
	}
}

impl Home for SimplyHentai {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular = get_language_list(1, None)?
			.entries
			.into_iter()
			.map(|m| m.into())
			.collect();
		let latest = get_language_list(1, Some("newest"))?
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

impl DynamicFilters for SimplyHentai {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		Ok(vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort by")),
				can_ascend: false,
				options: vec![
					Cow::Borrowed("Relevance"),
					Cow::Borrowed("Upload Date"),
					Cow::Borrowed("Popularity"),
				],
				default: Some(SortFilterDefault {
					index: 0,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("series"),
				title: Some(Cow::Borrowed("Series")),
				..Default::default()
			}
			.into(),
			Filter::note("Separate multiple tags/artists/translators/characters with commas (,)"),
			TextFilter {
				id: Cow::Borrowed("tags"),
				title: Some(Cow::Borrowed("Tags")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("artists"),
				title: Some(Cow::Borrowed("Artists")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("translators"),
				title: Some(Cow::Borrowed("Translators")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("characters"),
				title: Some(Cow::Borrowed("Characters")),
				..Default::default()
			}
			.into(),
			TextFilter {
				id: Cow::Borrowed("blacklist"),
				title: Some(Cow::Borrowed("Blacklist")),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for SimplyHentai {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		let without_scheme = url
			.strip_prefix("https://")
			.or_else(|| url.strip_prefix("http://"))
			.unwrap_or(&url);
		let mut parts = without_scheme.split('/');
		let host = parts.next().unwrap_or_default();
		let host_clean = host.strip_prefix("www.").unwrap_or(host);
		if host_clean != "simply-hentai.com" && host_clean != "doujin.sexy" {
			return Ok(None);
		}
		let Some(series_slug) = parts.next().filter(|s| !s.is_empty()) else {
			return Ok(None);
		};
		let Some(album_slug) = parts
			.next()
			.map(|s| s.split(&['?', '#'][..]).next().unwrap_or_default())
			.filter(|s| !s.is_empty())
		else {
			return Ok(None);
		};

		let resp = Request::get(format!("{API_URL}/manga/{album_slug}"))?.send()?;
		if resp.status_code() == 404 {
			return Ok(None);
		}
		if let Ok(album) = resp.get_json_owned::<SHAlbum>() {
			if album.data.series.slug == series_slug {
				return Ok(Some(DeepLinkResult::Manga {
					key: format!("{series_slug}/{album_slug}"),
				}));
			}
		}
		Ok(None)
	}
}

fn get_language_list(page: i32, sort: Option<&str>) -> Result<MangaPageResult> {
	let lang_name = get_lang_name();
	let mut url = format!("{API_URL}/tag/{lang_name}?type=language&page={page}");
	if let Some(s) = sort {
		url.push_str("&sort=");
		url.push_str(s);
	}
	let res: SHList<SHDataAlbum> = Request::get(&url)?.json_owned()?;
	Ok(MangaPageResult {
		entries: res
			.data
			.albums
			.into_iter()
			.map(SHObject::into_manga)
			.collect(),
		has_next_page: res.pagination.next.is_some(),
	})
}

fn get_lang_name() -> &'static str {
	let langs = defaults_get::<Vec<String>>("languages").unwrap_or_default();
	let code = langs.first().map(String::as_str).unwrap_or("en");
	match code {
		"en" => "english",
		"ja" => "japanese",
		"zh" => "chinese",
		"ko" => "korean",
		"es" => "spanish",
		"ru" => "russian",
		"fr" => "french",
		"de" => "german",
		"it" => "italian",
		"pl" => "polish",
		_ => "english",
	}
}

fn capitalize_first(s: &str) -> String {
	let mut chars = s.chars();
	match chars.next() {
		None => String::new(),
		Some(first) => {
			let mut out = String::with_capacity(s.len());
			for c in first.to_uppercase() {
				out.push(c);
			}
			out.push_str(chars.as_str());
			out
		}
	}
}

fn extract_slug(key: &str) -> &str {
	key.trim_matches('/').rsplit('/').next().unwrap_or(key)
}

fn parse_iso8601(s: &str) -> Option<i64> {
	// Expected prefix: YYYY-MM-DDTHH:MM:SS
	let bytes = s.as_bytes();
	if bytes.len() < 19 {
		return None;
	}
	let year: i64 = s[0..4].parse().ok()?;
	let month: i64 = s[5..7].parse().ok()?;
	let day: i64 = s[8..10].parse().ok()?;
	let hour: i64 = s[11..13].parse().ok()?;
	let min: i64 = s[14..16].parse().ok()?;
	let sec: i64 = s[17..19].parse().ok()?;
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

register_source!(
	SimplyHentai,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
