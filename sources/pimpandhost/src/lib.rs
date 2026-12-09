#![no_std]
use aidoku::{
    AidokuError, Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, Home,
    HomeComponent, HomeComponentValue, HomeLayout, Listing, ListingKind, ListingProvider, Manga,
    MangaPageResult, MangaStatus, Page, PageContent, Result, Source, UpdateStrategy, Viewer,
    alloc::{String, Vec, format, string::ToString, vec},
    helpers::uri::encode_uri_component,
    imports::{
        html::Document,
        net::{Request, TimeUnit, set_rate_limit},
    },
    prelude::*,
};

const BASE_URL: &str = "https://pimpandhost.com";
const IMAGE_SELECTOR: &str =
    "#album-page .image-list-container a.image-wrapper[href*='/image/'][data-src]";

struct PimpAndHost;

impl Source for PimpAndHost {
    fn new() -> Self {
        set_rate_limit(3, 1, TimeUnit::Seconds);
        Self
    }

    fn get_search_manga_list(
        &self,
        query: Option<String>,
        page: i32,
        _filters: Vec<FilterValue>,
    ) -> Result<MangaPageResult> {
        let query = query.unwrap_or_default();
        let query = query.trim();
        if query.is_empty() {
            return trending(page);
        }
        if let Some(key) = album_id(query).or_else(|| numeric_id(query)) {
            return Ok(MangaPageResult {
                entries: vec![self.get_manga_update(
                    Manga {
                        key,
                        ..Default::default()
                    },
                    true,
                    false,
                )?],
                has_next_page: false,
            });
        }
        // The query endpoint accepts arbitrary text without constructing a search slug.
        let doc = get_html(&format!(
            "{BASE_URL}/site/search?cat=a&q={}&page={}",
            encode_uri_component(query),
            page.max(1)
        ))?;
        Ok(parse_albums(&doc))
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
        let key = numeric_id(&manga.key).ok_or_else(|| AidokuError::message("Invalid album ID"))?;
        let url = format!("{BASE_URL}/album/{key}");
        let doc = get_html(&format!("{url}?sort=title"))?;
        let title = doc
            .select_first(".album-page-title")
            .and_then(|e| e.text())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AidokuError::message("Album unavailable or private"))?;
        let uploader = doc
            .select_first(".author-header .username-link__container a")
            .and_then(|e| e.text())
            .map(|s| s.trim().to_string());
        if needs_details {
            manga.title = title.trim().to_string();
            manga.cover = doc
                .select_first(IMAGE_SELECTOR)
                .and_then(|e| e.attr("data-src"))
                .map(|s| absolute_url(&s));
            manga.authors = uploader.clone().map(|s| vec![s]);
            manga.status = MangaStatus::Completed;
            manga.content_rating = ContentRating::NSFW;
            manga.viewer = Viewer::LeftToRight;
            manga.update_strategy = UpdateStrategy::Always;
            manga.url = Some(url.clone());
        }
        if needs_chapters {
            manga.chapters = Some(vec![Chapter {
                key,
                title: Some(String::from("Album")),
                chapter_number: Some(1.0),
                scanlators: uploader.map(|s| vec![s]),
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
        let key = numeric_id(key).ok_or_else(|| AidokuError::message("Invalid album ID"))?;
        let mut pages = Vec::new();
        let mut seen = Vec::new();
        let mut page = 1;
        loop {
            // Explicitly retain the sort on every request: pagination links omit it.
            let doc = get_html(&format!("{BASE_URL}/album/{key}?sort=title&page={page}"))?;
            let before = pages.len();
            if let Some(images) = doc.select(IMAGE_SELECTOR) {
                for image in images {
                    let Some(src) = image.attr("data-src").filter(|s| !s.trim().is_empty()) else {
                        continue;
                    };
                    let url = absolute_url(&src);
                    if seen.contains(&url) {
                        continue;
                    }
                    seen.push(url.clone());
                    pages.push(Page {
                        content: PageContent::url(url),
                        ..Default::default()
                    });
                }
            }
            if pages.len() == before {
                if pages.is_empty() {
                    return Err(AidokuError::message("Album page returned no images"));
                }
                break;
            }
            if !has_next_page(&doc) {
                break;
            }
            page += 1;
        }
        Ok(pages)
    }
}

impl ListingProvider for PimpAndHost {
    fn get_manga_list(&self, _listing: Listing, page: i32) -> Result<MangaPageResult> {
        trending(page)
    }
}

impl Home for PimpAndHost {
    fn get_home(&self) -> Result<HomeLayout> {
        Ok(HomeLayout {
            components: vec![HomeComponent {
                title: Some(String::from("Trending Albums")),
                subtitle: None,
                value: HomeComponentValue::Scroller {
                    entries: trending(1)?.entries.into_iter().map(Into::into).collect(),
                    listing: Some(Listing {
                        id: String::from("trending"),
                        name: String::from("Trending Albums"),
                        kind: ListingKind::Default,
                    }),
                },
            }],
        })
    }
}

impl DeepLinkHandler for PimpAndHost {
    fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
        Ok(album_id(&url).map(|key| DeepLinkResult::Manga { key }))
    }
}

fn get_html(url: &str) -> Result<Document> {
    Ok(Request::get(url)?.header("Referer", BASE_URL).html()?)
}

fn trending(page: i32) -> Result<MangaPageResult> {
    let doc = get_html(&format!(
        "{BASE_URL}/site/trending-albums?page={}&per-page=50",
        page.max(1)
    ))?;
    Ok(parse_albums(&doc))
}

fn parse_albums(doc: &Document) -> MangaPageResult {
    let mut entries: Vec<Manga> = Vec::new();
    if let Some(blocks) = doc.select(".image-block") {
        for block in blocks {
            let Some(link) = block.select_first("a[href*='/album/']") else {
                continue;
            };
            let Some(key) = link.attr("href").and_then(|s| album_id(&s)) else {
                continue;
            };
            if entries.iter().any(|m| m.key == key) {
                continue;
            }
            let title = block
                .select_first(".content-header")
                .and_then(|e| e.text())
                .or_else(|| link.attr("aria-label"))
                .unwrap_or_else(|| format!("Album {key}"));
            let cover = link
                .attr("data-src")
                .or_else(|| link.select_first("img").and_then(|e| e.attr("src")))
                .map(|s| absolute_url(&s));
            entries.push(Manga {
                key,
                title: title.trim().to_string(),
                cover,
                content_rating: ContentRating::NSFW,
                ..Default::default()
            });
        }
    }
    MangaPageResult {
        entries,
        has_next_page: has_next_page(doc),
    }
}

fn has_next_page(doc: &Document) -> bool {
    doc.select_first(".pagination .next:not(.disabled) a[href]")
        .is_some()
}

fn numeric_id(value: &str) -> Option<String> {
    if !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()) {
        Some(value.to_string())
    } else {
        None
    }
}

fn album_id(url: &str) -> Option<String> {
    let path = url
        .strip_prefix(BASE_URL)
        .or_else(|| url.strip_prefix("http://pimpandhost.com"))
        .or_else(|| url.strip_prefix("https://www.pimpandhost.com"))
        .unwrap_or(url);
    let id = path
        .strip_prefix("/album/")?
        .split(['?', '#', '/'])
        .next()?;
    numeric_id(id)
}

fn absolute_url(url: &str) -> String {
    if url.starts_with("//") {
        format!("https:{url}")
    } else if url.starts_with('/') {
        format!("{BASE_URL}{url}")
    } else {
        url.to_string()
    }
}

register_source!(PimpAndHost, ListingProvider, Home, DeepLinkHandler);
