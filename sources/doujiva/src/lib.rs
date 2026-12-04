#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, Home,
	HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind, ListingProvider, Manga,
	MangaPageResult, MangaStatus, Page, PageContent, Result, Source, Viewer,
	alloc::{String, Vec, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::net::{Request, TimeUnit, set_rate_limit},
	prelude::*,
};
use serde::Deserialize;

const BASE_URL: &str = "https://doujiva.com";
const API_URL: &str = "https://doujiva.com/api/v1";
const PAGE_LIMIT: i32 = 24;

struct Doujiva;

#[derive(Deserialize)]
struct MangaListResponse {
	#[serde(default)]
	data: Vec<MangaDto>,
	meta: Option<Meta>,
	#[serde(default)]
	ok: bool,
}

#[derive(Deserialize)]
struct MangaDetailResponse {
	data: Option<MangaDto>,
	#[serde(default)]
	ok: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
	#[serde(default)]
	total_pages: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MangaDto {
	slug: String,
	title: String,
	description: Option<String>,
	cover_url: Option<String>,
	language: Option<String>,
	media_type: Option<String>,
	#[serde(default)]
	page_count: i32,
	status: Option<String>,
	#[serde(default)]
	tags: Vec<TagDto>,
	#[serde(default)]
	chapters: Vec<ChapterDto>,
	source_name: Option<String>,
}

#[derive(Deserialize)]
struct TagDto {
	name: String,
	category: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChapterDto {
	id: String,
	number: f32,
	title: Option<String>,
	created_at: Option<String>,
}

#[derive(Deserialize)]
struct ChapterPagesResponse {
	#[serde(default)]
	data: Vec<ChapterPageDto>,
	#[serde(default)]
	ok: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChapterPageDto {
	image_url: String,
}

impl Source for Doujiva {
	fn new() -> Self {
		set_rate_limit(2, 1, TimeUnit::Seconds);
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		_filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let trimmed = query.unwrap_or_default().trim().to_string();
		if trimmed.is_empty() {
			return Ok(MangaPageResult {
				entries: Vec::new(),
				has_next_page: false,
			});
		}

		let encoded_q = encode_uri_component(&trimmed);
		let url = format!("{API_URL}/search?q={encoded_q}&page={page}&limit={PAGE_LIMIT}");
		let resp_text = Request::get(&url)?.string()?;
		let response: MangaListResponse = serde_json::from_str(&resp_text)
			.map_err(|_| AidokuError::message("Failed to parse search response"))?;

		if !response.ok || response.data.is_empty() {
			return Ok(MangaPageResult {
				entries: Vec::new(),
				has_next_page: false,
			});
		}

		let total_pages = response.meta.map(|m| m.total_pages).unwrap_or(1);
		let entries = response
			.data
			.into_iter()
			.filter_map(dto_to_manga)
			.collect();

		Ok(MangaPageResult {
			entries,
			has_next_page: page < total_pages,
		})
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let dto = fetch_manga_dto(&manga.key)?
			.ok_or_else(|| AidokuError::message("Doujiva manga not found"))?;

		if needs_details {
			if let Some(updated) = dto_to_manga_ref(&dto) {
				manga.title = updated.title;
				manga.cover = updated.cover;
				manga.authors = updated.authors;
				manga.tags = updated.tags;
				manga.description = updated.description;
				manga.status = updated.status;
				manga.content_rating = ContentRating::NSFW;
				manga.viewer = Viewer::RightToLeft;
				manga.url = Some(format!("{BASE_URL}/manga/{}", manga.key));
			}
		}

		if needs_chapters {
			let chapters = dto
				.chapters
				.iter()
				.map(|ch| {
					let num_str = format!("{}", ch.number);
					let num_clean = num_str.strip_suffix(".0").unwrap_or(&num_str);
					let mut title = format!("Chapter {num_clean}");
					if let Some(t) = ch.title.as_deref() {
						let trimmed = t.trim();
						if !trimmed.is_empty() {
							title.push_str(" - ");
							title.push_str(trimmed);
						}
					}
					let date_uploaded = ch
						.created_at
						.as_deref()
						.and_then(parse_iso8601_timestamp);
					Chapter {
						key: ch.id.clone(),
						title: Some(title),
						chapter_number: Some(ch.number),
						date_uploaded,
						url: Some(format!("{BASE_URL}/manga/{}/chapters/{}", manga.key, ch.id)),
						..Default::default()
					}
				})
				.collect();
			manga.chapters = Some(chapters);
		}

		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let url = format!("{API_URL}/manga/{}/chapters/{}", manga.key, chapter.key);
		let resp_text = Request::get(&url)?.string()?;
		let response: ChapterPagesResponse = serde_json::from_str(&resp_text)
			.map_err(|_| AidokuError::message("Failed to parse chapter pages"))?;

		if !response.ok {
			return Err(AidokuError::message("Failed to load chapter pages"));
		}

		Ok(response
			.data
			.into_iter()
			.map(|p| Page {
				content: PageContent::url(p.image_url),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for Doujiva {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		let sort = match listing.id.as_str() {
			"popular" => "popular-today",
			_ => "newest",
		};
		fetch_manga_list(page, sort)
	}
}

impl Home for Doujiva {
	fn get_home(&self) -> Result<HomeLayout> {
		let popular_entries = fetch_manga_list(1, "popular-today")
			.map(|res| res.entries.into_iter().map(Into::into).collect())
			.unwrap_or_default();
		let latest_entries = fetch_manga_list(1, "newest")
			.map(|res| res.entries.into_iter().map(Into::into).collect())
			.unwrap_or_default();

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

impl DeepLinkHandler for Doujiva {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("doujiva.com") {
			return Ok(None);
		}
		if let Some(idx) = url.find("/manga/") {
			let rest = &url[idx + "/manga/".len()..];
			let slug = rest.split(['/', '?', '#']).next().unwrap_or_default();
			if !slug.is_empty() {
				return Ok(Some(DeepLinkResult::Manga {
					key: slug.to_string(),
				}));
			}
		}
		Ok(None)
	}
}

fn fetch_manga_list(page: i32, sort: &str) -> Result<MangaPageResult> {
	let url = format!("{API_URL}/manga?sort={sort}&page={page}&limit={PAGE_LIMIT}");
	let resp_text = Request::get(&url)?.string()?;
	let response: MangaListResponse = serde_json::from_str(&resp_text)
		.map_err(|_| AidokuError::message("Failed to parse manga list"))?;

	if !response.ok || response.data.is_empty() {
		return Ok(MangaPageResult {
			entries: Vec::new(),
			has_next_page: false,
		});
	}

	let total_pages = response.meta.map(|m| m.total_pages).unwrap_or(1);
	let entries = response
		.data
		.into_iter()
		.filter_map(dto_to_manga)
		.collect();

	Ok(MangaPageResult {
		entries,
		has_next_page: page < total_pages,
	})
}

fn fetch_manga_dto(slug: &str) -> Result<Option<MangaDto>> {
	let url = format!("{API_URL}/manga/{slug}");
	let resp_text = Request::get(&url)?.string()?;
	let response: MangaDetailResponse = serde_json::from_str(&resp_text)
		.map_err(|_| AidokuError::message("Failed to parse manga details"))?;
	if !response.ok {
		return Ok(None);
	}
	Ok(response.data)
}

fn dto_to_manga(dto: MangaDto) -> Option<Manga> {
	dto_to_manga_ref(&dto)
}

fn dto_to_manga_ref(dto: &MangaDto) -> Option<Manga> {
	if dto.slug.trim().is_empty() || dto.title.trim().is_empty() {
		return None;
	}

	let mut tags: Vec<String> = Vec::new();
	let mut authors: Vec<String> = Vec::new();
	for tag in &dto.tags {
		let name = tag.name.trim();
		if name.is_empty() {
			continue;
		}
		match tag.category.as_str() {
			"TAG" | "PARODY" => {
				if !tags.iter().any(|t| t == name) {
					tags.push(name.to_string());
				}
			}
			"ARTIST" | "GROUP" => {
				if !authors.iter().any(|a| a == name) {
					authors.push(name.to_string());
				}
			}
			_ => {}
		}
	}

	let mut desc_parts: Vec<String> = Vec::new();
	if let Some(d) = dto.description.as_deref() {
		let trimmed = d.trim();
		if !trimmed.is_empty() {
			desc_parts.push(trimmed.to_string());
		}
	}
	if dto.page_count > 0 {
		desc_parts.push(format!("Pages: {}", dto.page_count));
	}
	if let Some(lang) = dto.language.as_deref() {
		let trimmed = lang.trim();
		if !trimmed.is_empty() {
			desc_parts.push(format!("Language: {trimmed}"));
		}
	}
	if let Some(mt) = dto.media_type.as_deref() {
		let trimmed = mt.trim();
		if !trimmed.is_empty() {
			desc_parts.push(format!("Type: {trimmed}"));
		}
	}
	if let Some(src) = dto.source_name.as_deref() {
		let trimmed = src.trim();
		if !trimmed.is_empty() {
			desc_parts.push(format!("Source: {trimmed}"));
		}
	}

	let status = match dto.status.as_deref().map(str::to_uppercase).as_deref() {
		Some("COMPLETED") => MangaStatus::Completed,
		Some("ONGOING") => MangaStatus::Ongoing,
		Some("HIATUS") | Some("ON_HIATUS") => MangaStatus::Hiatus,
		_ => MangaStatus::Unknown,
	};

	Some(Manga {
		key: dto.slug.clone(),
		title: dto.title.clone(),
		cover: dto
			.cover_url
			.as_deref()
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.map(String::from),
		authors: if authors.is_empty() {
			None
		} else {
			Some(authors)
		},
		tags: if tags.is_empty() { None } else { Some(tags) },
		description: if desc_parts.is_empty() {
			None
		} else {
			Some(desc_parts.join("\n"))
		},
		status,
		content_rating: ContentRating::NSFW,
		viewer: Viewer::RightToLeft,
		url: Some(format!("{BASE_URL}/manga/{}", dto.slug)),
		..Default::default()
	})
}

fn parse_iso8601_timestamp(s: &str) -> Option<i64> {
	let s = s.trim();
	let (date_part, time_part) = s.split_once('T')?;
	let mut d = date_part.split('-');
	let year: i64 = d.next()?.parse().ok()?;
	let month: i64 = d.next()?.parse().ok()?;
	let day: i64 = d.next()?.parse().ok()?;

	let time_clean = time_part
		.trim_end_matches('Z')
		.split(['.', '+', '-'])
		.next()?;
	let mut t = time_clean.split(':');
	let hour: i64 = t.next()?.parse().ok()?;
	let minute: i64 = t.next()?.parse().ok()?;
	let second: i64 = t.next().and_then(|v| v.parse().ok()).unwrap_or(0);

	let y = if month <= 2 { year - 1 } else { year };
	let era = if y >= 0 { y } else { y - 399 } / 400;
	let yoe = y - era * 400;
	let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	let days = era * 146097 + doe - 719468;
	Some(days * 86400 + hour * 3600 + minute * 60 + second)
}

register_source!(
	Doujiva,
	ListingProvider,
	Home,
	DeepLinkHandler
);
