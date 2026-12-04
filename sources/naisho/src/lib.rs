#![no_std]
use aidoku::{
	AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, DynamicFilters, Filter,
	FilterValue, Home, HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind,
	ListingProvider, Manga, MangaPageResult, MangaStatus, MultiSelectFilter, Page, PageContent,
	Result, SelectFilter, Source, TextFilter, Viewer,
	alloc::{String, Vec, borrow::Cow, collections::BTreeMap, format, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::{Document, Element, Html},
		net::{Request, TimeUnit, set_rate_limit},
	},
	prelude::*,
};
use core::cell::RefCell;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const BASE_URL: &str = "https://naisho.moe";

struct SyncCell<T>(RefCell<T>);
unsafe impl<T> Sync for SyncCell<T> {}

#[derive(Clone)]
struct GridState {
	url: String,
	page: i32,
	update: String,
	token: String,
	snapshot: String,
}

struct GridPage {
	state: GridState,
	posts: Vec<PostDto>,
	has_more: bool,
}

struct Naisho {
	grid_state: SyncCell<Option<GridState>>,
}

#[derive(Serialize)]
struct UpdateDto<'a> {
	#[serde(rename = "_token")]
	token: &'a str,
	components: Vec<ComponentUpdateDto<'a>>,
}

#[derive(Serialize)]
struct ComponentUpdateDto<'a> {
	snapshot: &'a str,
	updates: BTreeMap<String, String>,
	calls: Vec<CallDto<'a>>,
}

#[derive(Serialize)]
struct CallDto<'a> {
	method: &'a str,
	params: Vec<String>,
	metadata: MetadataDto<'a>,
}

#[derive(Serialize)]
struct MetadataDto<'a> {
	island: Option<IslandDto<'a>>,
}

#[derive(Serialize)]
struct IslandDto<'a> {
	name: &'a str,
	mode: &'a str,
}

#[derive(Deserialize)]
struct UpdateResultDto {
	components: Vec<ComponentResultDto>,
}

#[derive(Deserialize)]
struct ComponentResultDto {
	snapshot: String,
	effects: EffectsDto,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EffectsDto {
	#[serde(default)]
	dispatches: Vec<DispatchDto>,
	#[serde(default)]
	island_fragments: Vec<String>,
}

#[derive(Deserialize)]
struct DispatchDto {
	name: String,
	params: Value,
}

#[derive(Deserialize)]
struct PostsDto {
	items: Vec<PostDto>,
}

#[derive(Deserialize)]
struct PostDto {
	slug: String,
	name: String,
	cover: Option<String>,
}

#[derive(Deserialize)]
struct ToastDto {
	message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GridSnapshotDto {
	data: GridDataDto,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GridDataDto {
	has_more: bool,
}

#[derive(Deserialize)]
struct PageSnapshotDto {
	memo: MemoDto,
}

#[derive(Deserialize)]
struct MemoDto {
	islands: Vec<IslandNameDto>,
}

#[derive(Deserialize)]
struct IslandNameDto {
	name: String,
}

#[derive(Deserialize)]
struct PageDto {
	src: String,
}

const CATEGORIES: &[(&str, &str)] = &[
	("Doujinshi", "1"),
	("Manga", "2"),
	("Artist CG", "3"),
	("Game CG", "4"),
	("Western", "5"),
	("Non-H", "6"),
	("Image Set", "7"),
	("Cosplay", "8"),
	("Misc", "9"),
	("Asian Porn", "10"),
];

const LANGUAGES: &[(&str, &str)] = &[
	("All", ""),
	("Japanese", "jp"),
	("English", "gb"),
	("Korean", "kr"),
	("Russian", "ru"),
	("Chinese", "cn"),
	("French", "fr"),
	("Italian", "it"),
	("Spanish", "es"),
	("Portuguese", "pt"),
	("German", "de"),
	("Thai", "th"),
	("Arabic", "sa"),
	("Turkish", "tr"),
	("Hebrew", "il"),
	("Tagalog", "ph"),
	("Ukrainian", "ua"),
	("Bulgarian", "bg"),
	("Dutch", "nl"),
	("Mongolian", "mn"),
	("Vietnamese", "vn"),
	("Macedonian", "mk"),
	("Polish", "pl"),
	("Hungarian", "hu"),
	("Norwegian", "no"),
	("Indonesian", "id"),
	("Lithuanian", "lt"),
	("Serbian", "rs"),
	("Persian", "ir"),
	("Croatian", "hr"),
	("Czech", "cz"),
	("Slovak", "sk"),
	("Romanian", "ro"),
	("Finnish", "fi"),
	("Greek", "gr"),
	("Swedish", "se"),
	("Latin", "va"),
	("Albanian", "al"),
	("Burmese", "mm"),
	("Catalan", "es-ct"),
	("Cebuano", "ceb"),
	("Danish", "dk"),
	("Estonian", "ee"),
	("Hindi", "in"),
	("Icelandic", "is"),
	("Javanese", "jv"),
	("Khmer", "kh"),
	("Slovenian", "si"),
];

const TAG_NAMESPACES: &[&str] = &[
	"artist",
	"character",
	"cosplayer",
	"female",
	"group",
	"language",
	"location",
	"male",
	"mixed",
	"other",
	"parody",
	"reclass",
	"temp",
];

impl Source for Naisho {
	fn new() -> Self {
		set_rate_limit(15, 1, TimeUnit::Minutes);
		Self {
			grid_state: SyncCell(RefCell::new(None)),
		}
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let text = query.unwrap_or_default().trim().to_string();
		let mut selected_cats: Vec<String> = Vec::new();
		let mut selected_lang: Option<String> = None;
		let mut raw_tags: String = String::new();

		for filter in filters {
			match filter {
				FilterValue::MultiSelect { id, included, .. } if id == "categories" => {
					selected_cats = included;
				}
				FilterValue::Select { id, value } if id == "language" => {
					if !value.is_empty() {
						selected_lang = Some(value);
					}
				}
				FilterValue::Text { id, value } if id == "tags" => {
					raw_tags = value;
				}
				_ => {}
			}
		}

		let mut tags: Vec<String> = raw_tags
			.split(',')
			.map(|s| s.trim().to_string())
			.filter(|s| !s.is_empty())
			.collect();

		let mut params: Vec<(String, String)> = Vec::new();
		if is_namespaced_tag(&text) {
			tags.push(text);
		} else if !text.is_empty() {
			params.push((String::from("search"), text));
		}

		if let Some(lang) = selected_lang {
			params.push((String::from("lang"), lang));
		}

		for (idx, cat_id) in selected_cats.iter().enumerate() {
			params.push((format!("cats[{idx}]"), cat_id.clone()));
		}

		for (idx, tag) in tags.iter().enumerate() {
			let excluded = tag.starts_with('-');
			let name = tag.strip_prefix('-').unwrap_or(tag).to_string();
			params.push((format!("tags[{idx}][name]"), name));
			params.push((
				format!("tags[{idx}][excluded]"),
				String::from(if excluded { "1" } else { "0" }),
			));
		}

		let url = if params.is_empty() {
			format!("{BASE_URL}/g")
		} else {
			let qs: Vec<String> = params
				.into_iter()
				.map(|(k, v)| format!("{}={}", encode_uri_component(&k), encode_uri_component(&v)))
				.collect();
			format!("{BASE_URL}/g?{}", qs.join("&"))
		};

		self.get_grid(&url, page)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let url = format!("{BASE_URL}/g/{}", manga.key);
		let doc = Request::get(&url)?.html()?;
		let article = doc
			.select_first("article")
			.ok_or_else(|| AidokuError::message("Missing article element"))?;

		if needs_details {
			let gallery_title = article
				.select_first("header h1")
				.and_then(|el| el.text())
				.map(|s| s.trim().to_string())
				.unwrap_or_else(|| manga.key.clone());
			manga.title = gallery_title.clone();

			if let Some(cover) = article.select_first("section img").and_then(|el| img_src(&el)) {
				manga.cover = Some(cover);
			}

			let mut tag_rows: Vec<(String, Vec<String>)> = Vec::new();
			if let Some(rows) = article.select("section div.flex-wrap") {
				for row in rows {
					let Some(ns) = row.select_first("span").and_then(|el| el.text()) else {
						continue;
					};
					let Some(buttons) = row.select("button") else {
						continue;
					};
					let mut items = Vec::new();
					for btn in buttons {
						if let Some(t) = btn.text() {
							let trimmed = t.trim();
							if !trimmed.is_empty() {
								items.push(trimmed.to_string());
							}
						}
					}
					if !items.is_empty() {
						tag_rows.push((ns.trim().to_string(), items));
					}
				}
			}

			let artists = find_row(&tag_rows, "Artist");
			let groups = find_row(&tag_rows, "Group");
			manga.authors = if !groups.is_empty() {
				Some(groups)
			} else if !artists.is_empty() {
				Some(artists)
			} else {
				None
			};

			let mut namespaced_tags: Vec<String> = Vec::new();
			let mut desc_parts: Vec<String> = Vec::new();
			for (ns, items) in &tag_rows {
				if ns == "Category" || ns == "Language" {
					desc_parts.push(format!("**{ns}**: {}", items.join(", ")));
				} else {
					let ns_lower = ns.to_lowercase();
					for item in items {
						namespaced_tags.push(format!("{ns_lower}:{item}"));
					}
				}
			}

			if let Some(pages) = article
				.select_first("section span:contains(Pages) + span")
				.and_then(|el| el.text())
			{
				let trimmed = pages.trim();
				if !trimmed.is_empty() {
					desc_parts.push(format!("**Pages**: {trimmed}"));
				}
			}

			if let Some(alt) = article.select_first("header span").and_then(|el| el.text()) {
				let trimmed = alt.trim();
				if !trimmed.is_empty() && trimmed != gallery_title {
					desc_parts.push(format!("**Alternative title**: {trimmed}"));
				}
			}

			manga.tags = if namespaced_tags.is_empty() {
				None
			} else {
				Some(namespaced_tags)
			};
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

		if needs_chapters {
			let date_uploaded = article
				.select_first("time")
				.and_then(|el| el.attr("datetime"))
				.and_then(|dt| parse_utc_datetime(&dt));
			manga.chapters = Some(vec![Chapter {
				key: manga.key.clone(),
				title: Some(String::from("Gallery")),
				chapter_number: Some(1.0),
				date_uploaded,
				url: Some(format!("{BASE_URL}/g/{}/1", manga.key)),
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
		let url = format!("{BASE_URL}/g/{key}/1");
		let doc = Request::get(&url)?.html()?;
		let reader = doc
			.select_first("[wire:name=pages::post-reader]")
			.ok_or_else(|| AidokuError::message("Missing post-reader element"))?;
		let x_data = reader
			.attr("x-data")
			.ok_or_else(|| AidokuError::message("Missing x-data attribute"))?;

		let pages_json_escaped = extract_pages_json(&x_data)
			.ok_or_else(|| AidokuError::message("Failed to find pages in x-data"))?;
		let quoted = format!("\"{pages_json_escaped}\"");
		let unescaped: String = serde_json::from_str(&quoted)
			.map_err(|_| AidokuError::message("Failed to unescape pages JSON"))?;
		let pages: Vec<PageDto> = serde_json::from_str(&unescaped)
			.map_err(|_| AidokuError::message("Failed to parse pages JSON"))?;

		Ok(pages
			.into_iter()
			.map(|p| Page {
				content: PageContent::url(make_absolute(&p.src)),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for Naisho {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		match listing.id.as_str() {
			"trending" => fetch_trending(),
			_ => self.get_grid(&format!("{BASE_URL}/g"), page),
		}
	}
}

impl Home for Naisho {
	fn get_home(&self) -> Result<HomeLayout> {
		let trending_entries = fetch_trending()
			.map(|res| res.entries.into_iter().map(Into::into).collect())
			.unwrap_or_default();
		let latest_entries = self
			.get_grid(&format!("{BASE_URL}/g"), 1)
			.map(|res| res.entries.into_iter().map(Into::into).collect())
			.unwrap_or_default();

		Ok(HomeLayout {
			components: vec![
				HomeComponent {
					title: Some(String::from("Trending")),
					subtitle: None,
					value: HomeComponentValue::Scroller {
						entries: trending_entries,
						listing: Some(Listing {
							id: String::from("trending"),
							name: String::from("Trending"),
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

impl DynamicFilters for Naisho {
	fn get_dynamic_filters(&self) -> Result<Vec<Filter>> {
		let cat_options: Vec<Cow<'static, str>> =
			CATEGORIES.iter().map(|(name, _)| Cow::Borrowed(*name)).collect();
		let cat_ids: Vec<Cow<'static, str>> =
			CATEGORIES.iter().map(|(_, id)| Cow::Borrowed(*id)).collect();

		let lang_options: Vec<Cow<'static, str>> =
			LANGUAGES.iter().map(|(name, _)| Cow::Borrowed(*name)).collect();
		let lang_ids: Vec<Cow<'static, str>> =
			LANGUAGES.iter().map(|(_, id)| Cow::Borrowed(*id)).collect();

		Ok(vec![
			MultiSelectFilter {
				id: Cow::Borrowed("categories"),
				title: Some(Cow::Borrowed("Categories")),
				options: cat_options,
				ids: Some(cat_ids),
				..Default::default()
			}
			.into(),
			SelectFilter {
				id: Cow::Borrowed("language"),
				title: Some(Cow::Borrowed("Language")),
				options: lang_options,
				ids: Some(lang_ids),
				..Default::default()
			}
			.into(),
			Filter::note("Tags with their namespace, separated by commas; a leading - excludes one (female:glasses, -male:yaoi)"),
			TextFilter {
				id: Cow::Borrowed("tags"),
				title: Some(Cow::Borrowed("Tags")),
				placeholder: Some(Cow::Borrowed("female:glasses, -male:yaoi")),
				..Default::default()
			}
			.into(),
		])
	}
}

impl DeepLinkHandler for Naisho {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		if !url.contains("naisho.moe") {
			return Ok(None);
		}
		if let Some(slug) = extract_gallery_slug(&url) {
			return Ok(Some(DeepLinkResult::Manga { key: slug }));
		}
		Ok(None)
	}
}

impl Naisho {
	fn get_grid(&self, url: &str, page: i32) -> Result<MangaPageResult> {
		let cached = self.grid_state.0.borrow().clone();
		let mut result = match cached {
			Some(state) if state.url == url && state.page == page - 1 => load_more(&state)?,
			_ => open_grid(url)?,
		};

		while result.state.page < page {
			result = load_more(&result.state)?;
		}

		*self.grid_state.0.borrow_mut() = Some(result.state);
		let entries = result
			.posts
			.into_iter()
			.map(|post| Manga {
				key: post.slug,
				title: post.name,
				cover: post.cover.map(|c| make_absolute(&c)),
				content_rating: ContentRating::NSFW,
				..Default::default()
			})
			.collect();

		Ok(MangaPageResult {
			entries,
			has_next_page: result.has_more,
		})
	}
}

fn fetch_trending() -> Result<MangaPageResult> {
	let url = format!("{BASE_URL}/trending");
	let doc = Request::get(&url)?.html()?;
	let snapshot = doc
		.select_first("[wire:name=pages::trending]")
		.and_then(|el| el.attr("wire:snapshot"))
		.ok_or_else(|| AidokuError::message("Missing trending snapshot"))?;
	let page_snap: PageSnapshotDto = serde_json::from_str(&snapshot)
		.map_err(|_| AidokuError::message("Invalid trending snapshot"))?;
	let island_name = page_snap
		.memo
		.islands
		.first()
		.map(|i| i.name.as_str())
		.ok_or_else(|| AidokuError::message("Missing trending island"))?;

	let script = doc
		.select_first("script[data-update-uri]")
		.ok_or_else(|| AidokuError::message("Missing livewire script"))?;
	let update_uri = script
		.attr("data-update-uri")
		.ok_or_else(|| AidokuError::message("Missing data-update-uri"))?;
	let csrf = script
		.attr("data-csrf")
		.ok_or_else(|| AidokuError::message("Missing data-csrf"))?;

	let call = CallDto {
		method: "__lazyLoadIsland",
		params: Vec::new(),
		metadata: MetadataDto {
			island: Some(IslandDto {
				name: island_name,
				mode: "morph",
			}),
		},
	};
	let result = livewire_call(&update_uri, &csrf, &url, &snapshot, call)?;

	let mut entries = Vec::new();
	for fragment in result.effects.island_fragments {
		let frag_doc = Html::parse_fragment(&fragment)?;
		if let Some(cards) = frag_doc.select("div[wire:key^=post-]") {
			for card in cards {
				let Some(link) = card.select_first("a[title]") else {
					continue;
				};
				let Some(href) = link.attr("href") else {
					continue;
				};
				let Some(key) = extract_gallery_slug(&href) else {
					continue;
				};
				let title = link
					.attr("title")
					.unwrap_or_else(|| key.clone());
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
	}

	Ok(MangaPageResult {
		entries,
		has_next_page: false,
	})
}

fn open_grid(url: &str) -> Result<GridPage> {
	let doc = Request::get(url)?.html()?;
	let script = doc
		.select_first("script[data-update-uri]")
		.ok_or_else(|| AidokuError::message("Missing livewire script"))?;
	let update_uri = script
		.attr("data-update-uri")
		.ok_or_else(|| AidokuError::message("Missing data-update-uri"))?;
	let csrf = script
		.attr("data-csrf")
		.ok_or_else(|| AidokuError::message("Missing data-csrf"))?;
	let grid = doc
		.select_first("[wire:name=post-grid]")
		.ok_or_else(|| AidokuError::message("Missing post-grid element"))?;
	let snapshot = grid
		.attr("wire:snapshot")
		.ok_or_else(|| AidokuError::message("Missing wire:snapshot"))?;
	let x_init = grid
		.attr("x-init")
		.ok_or_else(|| AidokuError::message("Missing x-init"))?;
	let lazy_load = extract_lazy_load(&x_init)
		.ok_or_else(|| AidokuError::message("Failed to extract __lazyLoad arg"))?;

	let state = GridState {
		url: url.to_string(),
		page: 0,
		update: make_absolute(&update_uri),
		token: csrf,
		snapshot,
	};
	grid_call(&state, "__lazyLoad", vec![lazy_load])
}

fn load_more(state: &GridState) -> Result<GridPage> {
	grid_call(state, "loadMore", Vec::new())
}

fn grid_call(state: &GridState, method: &str, params: Vec<String>) -> Result<GridPage> {
	let call = CallDto {
		method,
		params,
		metadata: MetadataDto { island: None },
	};
	let result = livewire_call(&state.update, &state.token, &state.url, &state.snapshot, call)?;

	let posts_dispatch = result
		.effects
		.dispatches
		.iter()
		.find(|d| d.name == "posts-loaded");
	let Some(dispatch) = posts_dispatch else {
		let msg = result
			.effects
			.dispatches
			.iter()
			.find(|d| d.name == "toast")
			.and_then(|d| serde_json::from_value::<ToastDto>(d.params.clone()).ok())
			.map(|t| t.message)
			.unwrap_or_else(|| String::from("Failed to load posts"));
		return Err(AidokuError::message(msg));
	};

	let posts: PostsDto = serde_json::from_value(dispatch.params.clone())
		.map_err(|_| AidokuError::message("Invalid posts-loaded payload"))?;
	let snap: GridSnapshotDto = serde_json::from_str(&result.snapshot)
		.map_err(|_| AidokuError::message("Invalid grid snapshot"))?;

	Ok(GridPage {
		state: GridState {
			url: state.url.clone(),
			page: state.page + 1,
			update: state.update.clone(),
			token: state.token.clone(),
			snapshot: result.snapshot,
		},
		posts: posts.items,
		has_more: snap.data.has_more,
	})
}

fn livewire_call(
	update_uri: &str,
	token: &str,
	referer: &str,
	snapshot: &str,
	call: CallDto<'_>,
) -> Result<ComponentResultDto> {
	let body = serde_json::to_string(&UpdateDto {
		token,
		components: vec![ComponentUpdateDto {
			snapshot,
			updates: BTreeMap::new(),
			calls: vec![call],
		}],
	})
	.map_err(|_| AidokuError::message("Failed to serialize Livewire payload"))?;

	let url = make_absolute(update_uri);
	let resp = Request::post(&url)?
		.header("X-Livewire", "1")
		.header("Content-Type", "application/json")
		.header("Referer", referer)
		.body(body)
		.string()?;

	let parsed: UpdateResultDto = serde_json::from_str(&resp)
		.map_err(|_| AidokuError::message("Failed to parse Livewire response"))?;
	parsed
		.components
		.into_iter()
		.next()
		.ok_or_else(|| AidokuError::message("Empty Livewire response components"))
}

fn extract_lazy_load(x_init: &str) -> Option<String> {
	let marker = "__lazyLoad('";
	let start = x_init.find(marker)? + marker.len();
	let rest = &x_init[start..];
	let end = rest.find('\'')?;
	Some(rest[..end].to_string())
}

fn extract_pages_json(x_data: &str) -> Option<&str> {
	let marker = "pages: JSON.parse('";
	let start = x_data.find(marker)? + marker.len();
	let rest = &x_data[start..];
	let end = rest.find('\'')?;
	Some(&rest[..end])
}

fn extract_gallery_slug(url: &str) -> Option<String> {
	let idx = url.find("/g/")?;
	let rest = &url[idx + "/g/".len()..];
	let slug = rest.split(['/', '?', '#']).next().unwrap_or_default();
	if slug.is_empty() {
		None
	} else {
		Some(slug.to_string())
	}
}

fn is_namespaced_tag(text: &str) -> bool {
	let s = text.strip_prefix('-').unwrap_or(text);
	let Some((ns, val)) = s.split_once(':') else {
		return false;
	};
	!val.is_empty() && TAG_NAMESPACES.contains(&ns)
}

fn find_row(rows: &[(String, Vec<String>)], name: &str) -> Vec<String> {
	rows.iter()
		.find(|(k, _)| k == name)
		.map(|(_, v)| v.clone())
		.unwrap_or_default()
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

fn parse_utc_datetime(s: &str) -> Option<i64> {
	// Format: "YYYY-MM-DD HH:MM" (or with ":SS")
	let s = s.trim();
	let (date_part, time_part) = s.split_once([' ', 'T'])?;
	let mut d = date_part.split('-');
	let year: i64 = d.next()?.parse().ok()?;
	let month: i64 = d.next()?.parse().ok()?;
	let day: i64 = d.next()?.parse().ok()?;
	let mut t = time_part.split(':');
	let hour: i64 = t.next()?.parse().ok()?;
	let minute: i64 = t.next()?.parse().ok()?;

	// Howard Hinnant's civil_from_days inverse
	let y = if month <= 2 { year - 1 } else { year };
	let era = if y >= 0 { y } else { y - 399 } / 400;
	let yoe = y - era * 400;
	let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
	let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
	let days = era * 146097 + doe - 719468;
	Some(days * 86400 + hour * 3600 + minute * 60)
}

register_source!(
	Naisho,
	ListingProvider,
	Home,
	DynamicFilters,
	DeepLinkHandler
);
