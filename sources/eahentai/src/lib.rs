#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter,
	FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind,
	ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, Result, SelectFilter,
	SortFilter, SortFilterDefault, Source, Viewer,
	alloc::{String, Vec, borrow::Cow, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::net::Request,
	prelude::*,
};
use serde::Deserialize;

const BASE_URL: &str = "https://eahentai.com";
const API_URL: &str = "https://eahentai.com/api/image";
const IMAGE_URL: &str = "https://i.eahentai.com/file/ea-gallery/";
const PAGE_SIZE: i32 = 42;

const SORT_LATEST: &str = "date_desc";
const SORT_ALL_TIME: &str = "views_alltime";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlbumListDto {
	items: Vec<AlbumDto>,
	total_pages: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlbumDto {
	#[serde(rename = "albumID")]
	album_id: i32,
	add_dt: Option<String>,
	thumbnail_uri: String,
	title: String,
	tags: Option<String>,
	characters: Option<String>,
	from: Option<String>,
	author: Option<String>,
	album_type: Option<String>,
	ai_description: Option<String>,
	#[serde(default)]
	images: Vec<ImageDto>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImageDto {
	image_uri: String,
	sort: i32,
}

struct EAHentai;

impl Source for EAHentai {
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
		let mut sort = SORT_ALL_TIME;
		let mut search_type = String::from("gallery");

		for filter in filters {
			match filter {
				FilterValue::Sort { id, index, .. } if id == "sort" => {
					sort = match index {
						0 => SORT_LATEST,
						1 => "views_daily",
						2 => "views_weekly",
						3 => "views_monthly",
						_ => SORT_ALL_TIME,
					};
				}
				FilterValue::Select { id, value } if id == "search_type" => {
					if !value.is_empty() {
						search_type = value;
					}
				}
				_ => {}
			}
		}

		if query_str.is_empty() {
			return if sort == SORT_LATEST {
				fetch_latest(page)
			} else {
				fetch_popular(page, sort)
			};
		}

		let page_idx = (page - 1).max(0);
		let url = format!(
			"{API_URL}/search/v2/?type={}&q={}&take={PAGE_SIZE}&page={page_idx}&orderby={sort}",
			encode_uri_component(&search_type),
			encode_uri_component(&query_str),
		);
		let data: AlbumListDto = api_get_json(&url)?;
		Ok(MangaPageResult {
			entries: data.items.into_iter().map(AlbumDto::into_manga).collect(),
			has_next_page: page < data.total_pages,
		})
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let album = fetch_album(&manga.key)?;

		if needs_details {
			manga.title = album.title.trim().to_string();
			manga.cover = Some(image_url(&album.thumbnail_uri));

			let authors = split_values(album.author.as_deref());
			manga.authors = if authors.is_empty() {
				None
			} else {
				Some(authors)
			};

			let mut tags = split_values(album.album_type.as_deref());
			tags.extend(split_values(album.tags.as_deref()));
			manga.tags = if tags.is_empty() { None } else { Some(tags) };

			manga.description = build_description(&album);
			manga.status = MangaStatus::Completed;
			manga.content_rating = ContentRating::NSFW;
			manga.viewer = Viewer::RightToLeft;
			manga.url = Some(format!("{BASE_URL}/a/{}", album.album_id));
		}

		if needs_chapters {
			let date_uploaded = album
				.add_dt
				.as_deref()
				.and_then(parse_iso_datetime_utc);
			manga.chapters = Some(vec![Chapter {
				key: manga.key.clone(),
				title: Some(String::from("Chapter")),
				chapter_number: Some(1.0),
				date_uploaded,
				url: Some(format!("{BASE_URL}/a/{}/0", manga.key)),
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
		let mut album = fetch_album(key)?;
		album.images.sort_by_key(|img| img.sort);
		Ok(album
			.images
			.into_iter()
			.map(|img| Page {
				content: PageContent::url(image_url(&img.image_uri)),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for EAHentai {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		match listing.id.as_str() {
			"latest" => fetch_latest(page),
			_ => fetch_popular(page, SORT_ALL_TIME),
		}
	}
}

impl Home for EAHentai {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular = fetch_popular(1, SORT_ALL_TIME)?
			.entries
			.into_iter()
			.map(Into::into)
			.collect();
		let latest = fetch_latest(1)?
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

impl DynamicFilters for EAHentai {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		Ok(vec![
			SortFilter {
				id: Cow::Borrowed("sort"),
				title: Some(Cow::Borrowed("Sort by")),
				can_ascend: false,
				options: vec![
					Cow::Borrowed("Latest"),
					Cow::Borrowed("Popular today"),
					Cow::Borrowed("Popular this week"),
					Cow::Borrowed("Popular this month"),
					Cow::Borrowed("Popular all time"),
				],
				default: Some(SortFilterDefault {
					index: 4,
					ascending: false,
				}),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("search_type"),
				title: Some(Cow::Borrowed("Search in")),
				options: vec![
					Cow::Borrowed("Everything"),
					Cow::Borrowed("Artists"),
					Cow::Borrowed("Characters"),
					Cow::Borrowed("Parodies"),
					Cow::Borrowed("Categories"),
				],
				ids: Some(vec![
					Cow::Borrowed("gallery"),
					Cow::Borrowed("artist"),
					Cow::Borrowed("character"),
					Cow::Borrowed("series"),
					Cow::Borrowed("albumType"),
				]),
				default: Some(Cow::Borrowed("gallery")),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for EAHentai {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("eahentai.com") {
			return Ok(None);
		}
		if let Some(after) = url.split("/a/").nth(1) {
			let id = after.split(['/', '?', '#']).next().unwrap_or_default();
			if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
				return Ok(Some(DeepLinkResult::Manga {
					key: id.to_string(),
				}));
			}
		}
		Ok(None)
	}
}

impl AlbumDto {
	fn into_manga(self) -> Manga {
		Manga {
			key: self.album_id.to_string(),
			title: self.title.trim().to_string(),
			cover: Some(image_url(&self.thumbnail_uri)),
			content_rating: ContentRating::NSFW,
			..Default::default()
		}
	}
}

fn api_get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T> {
	let data = Request::get(url)?
		.header("X-Requested-With", "XMLHttpRequest")
		.header("Referer", &format!("{BASE_URL}/"))
		.data()?;
	serde_json::from_slice(&data).map_err(|_| AidokuError::message("Failed to parse JSON response"))
}

fn fetch_popular(page: i32, sort: &str) -> Result<MangaPageResult> {
	let page_idx = (page - 1).max(0);
	let url = format!("{API_URL}/popular/?page={page_idx}&take={PAGE_SIZE}&orderby={sort}");
	let albums: Vec<AlbumDto> = api_get_json(&url)?;
	let has_next_page = albums.len() as i32 == PAGE_SIZE;
	Ok(MangaPageResult {
		entries: albums.into_iter().map(AlbumDto::into_manga).collect(),
		has_next_page,
	})
}

fn fetch_latest(page: i32) -> Result<MangaPageResult> {
	let page_idx = (page - 1).max(0);
	let url = format!("{API_URL}/latest/?page={page_idx}&take={PAGE_SIZE}");
	let data: AlbumListDto = api_get_json(&url)?;
	Ok(MangaPageResult {
		entries: data.items.into_iter().map(AlbumDto::into_manga).collect(),
		has_next_page: page < data.total_pages,
	})
}

fn fetch_album(id: &str) -> Result<AlbumDto> {
	let url = format!("{API_URL}/album/{id}");
	let mut albums: Vec<AlbumDto> = api_get_json(&url)?;
	if albums.is_empty() {
		return Err(AidokuError::message("Album not found"));
	}
	Ok(albums.remove(0))
}

fn image_url(uri: &str) -> String {
	let encoded: Vec<String> = uri.split('/').map(form_encode_component).collect();
	format!("{IMAGE_URL}{}", encoded.join("/"))
}

fn form_encode_component(s: &str) -> String {
	const HEX: &[u8; 16] = b"0123456789ABCDEF";
	let mut out = String::with_capacity(s.len());
	for &b in s.as_bytes() {
		if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'*') {
			out.push(b as char);
		} else if b == b' ' {
			out.push('+');
		} else {
			out.push('%');
			out.push(HEX[(b >> 4) as usize] as char);
			out.push(HEX[(b & 0x0F) as usize] as char);
		}
	}
	out
}

fn split_values(raw: Option<&str>) -> Vec<String> {
	raw.unwrap_or_default()
		.split('|')
		.map(|s| s.trim())
		.filter(|s| !s.is_empty())
		.map(ToString::to_string)
		.collect()
}

fn build_description(album: &AlbumDto) -> Option<String> {
	let mut parts = Vec::new();
	if let Some(desc) = album.ai_description.as_deref() {
		let trimmed = desc.trim();
		if !trimmed.is_empty() {
			parts.push(trimmed.to_string());
		}
	}
	let parodies = split_values(album.from.as_deref());
	if !parodies.is_empty() {
		parts.push(format!("**Parodies**: {}", parodies.join(", ")));
	}
	let characters = split_values(album.characters.as_deref());
	if !characters.is_empty() {
		parts.push(format!("**Characters**: {}", characters.join(", ")));
	}
	if parts.is_empty() {
		None
	} else {
		Some(parts.join("\n\n"))
	}
}

fn parse_iso_datetime_utc(s: &str) -> Option<i64> {
	// Expected format: YYYY-MM-DDTHH:MM:SS(.fff)?(Z)?
	let (date_part, time_part) = s.split_once('T')?;
	let mut date_iter = date_part.split('-');
	let year: i64 = date_iter.next()?.parse().ok()?;
	let month: i64 = date_iter.next()?.parse().ok()?;
	let day: i64 = date_iter.next()?.parse().ok()?;

	let time_clean = time_part.split(['.', 'Z', '+', '-']).next()?;
	let mut time_iter = time_clean.split(':');
	let hour: i64 = time_iter.next()?.parse().ok()?;
	let minute: i64 = time_iter.next()?.parse().ok()?;
	let second: i64 = time_iter.next().unwrap_or("0").parse().ok()?;

	// Howard Hinnant's days_from_civil
	let y = if month <= 2 { year - 1 } else { year };
	let era = if y >= 0 { y } else { y - 399 } / 400;
	let yoe = y - era * 400;
	let m_adj = if month > 2 { month - 3 } else { month + 9 };
	let doy = (153 * m_adj + 2) / 5 + day - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	let days = era * 146097 + doe - 719468;

	Some(days * 86400 + hour * 3600 + minute * 60 + second)
}

register_source!(
	EAHentai,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
