//! Browsing the FitGirl site through the page fetcher: search, one post, and
//! pictures.
//!
//! The site's WordPress REST API answers a search with ten posts and their
//! full HTML in one request, so a result card, the post page and the import
//! links all come from that one reply. The rules that keep the site calm:
//!
//! - **Serial.** Search and post requests run one at a time, pictures at most
//!   three at a time. The limits live in state shared by every clone of the
//!   fetcher.
//! - **Cached.** Search pages and post bodies are kept for ten minutes,
//!   pictures under a 48 MiB budget (see [`crate::browse::cache`]).
//! - **Trusted.** The request goes through the page check like any page. Each
//!   post's own `link` is checked again, since a reply is not trusted just
//!   because the request was. A picture is fetched only when a post named it.
//!
//! The caches sit behind one [`Mutex`] that is never held across an `await`.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::percent_decode_str;
use reqwest::header::HeaderMap;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Semaphore;
use url::Url;

use super::{
    MAX_BODY_BYTES, MAX_IMAGE_BYTES, PageFetcher, PageKind, error_kind, page_kind, read_limited,
    read_response, sniff_image,
};
use crate::browse::cache::{
    CACHE_TTL, IMAGE_CACHE_BYTES, ImageCache, POST_CACHE_CAPACITY, REGISTRY_CAPACITY,
    SEARCH_CACHE_CAPACITY, TtlCache, UrlRegistry,
};
use crate::browse::{
    BrowseImage, ListEntry, ListHit, ListPage, ListSource, PostCard, PostDetail, SearchPage,
    TopList, page_detail, parse_lists, parse_post,
};
use crate::import::ImportError;
use crate::trust::{self, Untrusted};

/// The site the REST API lives on, when no test origin is set.
const SITE_ORIGIN: &str = "https://fitgirl-repacks.site";

/// The REST route that lists posts.
const POSTS_PATH: &str = "/wp-json/wp/v2/posts";

/// The post fields we ask for; nothing else is sent back.
const FIELDS: &str = "id,link,date,title,content";

/// Posts per search page (the site's own page size).
const PER_PAGE: &str = "10";

/// The highest page number a search may ask for.
const MAX_PAGE: u32 = 500;

/// The highest page number a top list may ask for.
const MAX_LIST_PAGE: u32 = 20;

/// Entries per top-list page.
const LIST_PAGE_SIZE: usize = 10;

/// How many popular pages are kept (today/week/month, and the year).
const LIST_CACHE_CAPACITY: usize = 2;

/// The longest search text, in characters.
const MAX_QUERY_CHARS: usize = 100;

/// The largest search reply we read: ten posts have measured up to about 2 MB.
const MAX_SEARCH_BYTES: u64 = 8 * 1024 * 1024;

/// How many pictures are fetched at the same time.
const MAX_PARALLEL_IMAGES: usize = 3;

/// The error code WordPress gives for a page past the last one.
const PAGE_PAST_END: &str = "rest_post_invalid_page_number";

/// The lists of one popular page, in rank order, shared between callers.
type SourceLists = Arc<Vec<(TopList, Vec<ListEntry>)>>;

/// What the app remembers of one post between requests.
#[derive(Debug)]
struct CachedPost {
    /// The title as the site sent it (may hold entities).
    title: String,
    /// The post date as the site sent it.
    date: String,
    /// The post body HTML.
    content: String,
}

/// The caches and the picture registry, all behind one lock.
struct Caches {
    /// `(lowercased query, page)` to the page of cards.
    searches: TtlCache<(String, u32), SearchPage>,
    /// A popular page to its lists, in rank order.
    lists: TtlCache<ListSource, SourceLists>,
    /// `(list, page)` to the page of ranked cards.
    list_pages: TtlCache<(TopList, u32), ListPage>,
    /// Post address to the post as the site sent it.
    posts: TtlCache<String, Arc<CachedPost>>,
    images: ImageCache,
    registry: UrlRegistry,
}

/// Browse state shared by every clone of a [`PageFetcher`].
pub(super) struct BrowseState {
    caches: Mutex<Caches>,
    /// One search or post request at a time.
    rest: Semaphore,
    /// At most [`MAX_PARALLEL_IMAGES`] picture requests at a time.
    images: Semaphore,
}

impl BrowseState {
    /// Empty caches and full request limits.
    pub(super) fn new() -> BrowseState {
        BrowseState {
            caches: Mutex::new(Caches {
                searches: TtlCache::new(SEARCH_CACHE_CAPACITY, CACHE_TTL),
                lists: TtlCache::new(LIST_CACHE_CAPACITY, CACHE_TTL),
                list_pages: TtlCache::new(SEARCH_CACHE_CAPACITY, CACHE_TTL),
                posts: TtlCache::new(POST_CACHE_CAPACITY, CACHE_TTL),
                images: ImageCache::new(IMAGE_CACHE_BYTES),
                registry: UrlRegistry::new(REGISTRY_CAPACITY),
            }),
            rest: Semaphore::new(1),
            images: Semaphore::new(MAX_PARALLEL_IMAGES),
        }
    }

    /// The caches. A panic elsewhere cannot leave them half-changed (every
    /// change is one call), so a poisoned lock is still safe to use.
    fn lock(&self) -> MutexGuard<'_, Caches> {
        self.caches.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One post of a REST reply, as the site sends it.
#[derive(Deserialize)]
struct RestPost {
    link: String,
    date: String,
    title: Rendered,
    content: Rendered,
}

/// A WordPress field that holds rendered HTML.
#[derive(Deserialize)]
struct Rendered {
    rendered: String,
}

/// A post of a reply that passed the link check, parsed.
struct Fetched {
    /// The cache key (the post address without query or fragment).
    key: String,
    post: Arc<CachedPost>,
    detail: PostDetail,
}

impl PageFetcher {
    /// One page of the site's search, or of the latest posts when `query` is
    /// empty. A query is ordered by relevance, the latest posts by date.
    ///
    /// The query is trimmed and cut to 100 characters. `page` starts at 1 and
    /// is at most 500, else `NotFound`. Posts that are not games (digests) are
    /// left out of `hits`, so a page can hold fewer than ten. A page past the
    /// last one is an empty page, not an error. Repeating a search within ten
    /// minutes makes no request.
    pub async fn search(&self, query: &str, page: u32) -> Result<SearchPage, ImportError> {
        let result: Result<SearchPage, ImportError> = self.search_inner(query, page).await;
        if let Err(error) = &result {
            self.log_failure("browse search failed", &self.rest_host(), error);
        }
        result
    }

    /// One post, from the cache when it is there, else by its slug.
    ///
    /// `url` must be a post address on a trusted page host. A post that has no
    /// facts (not a game) is still returned, with empty facts.
    pub async fn post(&self, url: &Url) -> Result<PostDetail, ImportError> {
        let result: Result<PostDetail, ImportError> = self.post_inner(url).await;
        if let Err(error) = &result {
            self.log_failure("browse post failed", &self.rest_host(), error);
        }
        result
    }

    /// A picture that a post named, as a `data:` URL.
    ///
    /// Only an address that [`PageFetcher::search`] or [`PageFetcher::post`]
    /// read from a post is fetched; any other is `Untrusted`. The picture
    /// follows the cover rule (`https` on a domain name on every hop, at most
    /// 5 MiB, a PNG, JPEG, WebP or GIF by its first bytes).
    pub async fn image(&self, url: &Url) -> Result<BrowseImage, ImportError> {
        let result: Result<BrowseImage, ImportError> = self.image_inner(url).await;
        if let Err(error) = &result {
            self.log_failure(
                "browse image failed",
                url.host_str().unwrap_or("(none)"),
                error,
            );
        }
        result
    }

    /// Lets `image` fetch `url` without a post having named it. For tests
    /// only: a post's picture addresses are always `https`, which a test
    /// server cannot serve.
    #[doc(hidden)]
    pub fn register_image(&self, url: Url) {
        self.browse.lock().registry.add(url);
    }

    /// Reads the post at `url` for an import: its HTML and its parsed detail.
    ///
    /// A post the app already read while browsing comes from the cache and
    /// makes no request (its addresses passed the page check as a reply's own
    /// link, so a hit needs no second check). Any other address is fetched
    /// like a page (page check on every hop, 4 MiB cap). The detail is `None`
    /// when the page has no `div.entry-content`.
    ///
    /// Only the detail's cover and screenshots (already `https`) join the
    /// picture registry; nothing else on the page can be fetched later.
    pub(super) async fn read_post(
        &self,
        url: &Url,
    ) -> Result<(String, Option<PostDetail>), ImportError> {
        let key: String = post_key(url);
        let (html, detail): (String, Option<PostDetail>) = match self.cached_post(&key) {
            Some(cached) => tokio::task::spawn_blocking(move || {
                let detail: PostDetail = detail_of(&key, &cached);
                (cached.content.clone(), Some(detail))
            })
            .await
            .map_err(|_| ImportError::BadResponse)?,
            None => {
                let body: Vec<u8> = self.get_body(url, false).await?;
                let html: String = String::from_utf8_lossy(&body).into_owned();
                // Reading a page of several MiB is too much work for an
                // async worker; the page text comes back with the detail.
                tokio::task::spawn_blocking(move || {
                    let detail: Option<PostDetail> = page_detail(&key, &html);
                    (html, detail)
                })
                .await
                .map_err(|_| ImportError::BadResponse)?
            }
        };
        if let Some(detail) = &detail {
            self.refresh_pictures(detail.card.cover.iter().chain(&detail.screenshots));
        }
        Ok((html, detail))
    }

    async fn search_inner(&self, query: &str, page: u32) -> Result<SearchPage, ImportError> {
        if page == 0 || page > MAX_PAGE {
            return Err(ImportError::NotFound);
        }
        let query: String = query
            .trim()
            .chars()
            .take(MAX_QUERY_CHARS)
            .collect::<String>()
            .trim_end()
            .to_owned();
        let key: (String, u32) = (query.to_lowercase(), page);
        if let Some(cached) = self.cached_search(&key) {
            self.refresh_covers(&cached);
            return Ok(cached);
        }

        let _turn = self
            .browse
            .rest
            .acquire()
            .await
            .map_err(|_| ImportError::Network)?;
        // A search that was waiting for its turn may have been answered by
        // the one ahead of it.
        if let Some(cached) = self.cached_search(&key) {
            self.refresh_covers(&cached);
            return Ok(cached);
        }

        let mut url: Url = self.rest_posts_url()?;
        {
            let mut pairs = url.query_pairs_mut();
            if !query.is_empty() {
                pairs
                    .append_pair("search", &query)
                    .append_pair("orderby", "relevance");
            }
            pairs
                .append_pair("per_page", PER_PAGE)
                .append_pair("page", &page.to_string())
                .append_pair("_fields", FIELDS);
        }
        let (status, headers, body): (u16, HeaderMap, Vec<u8>) =
            self.rest_get(&url, MAX_SEARCH_BYTES, &[200, 400]).await?;

        let result: SearchPage = if status == 400 {
            page_past_the_end(&headers, &body, page)?
        } else {
            let fetched: Vec<Fetched> = parse_off_thread(body).await?;
            self.remember(&fetched);
            SearchPage {
                hits: fetched
                    .into_iter()
                    .filter(|item: &Fetched| item.detail.is_game())
                    .map(|item: Fetched| item.detail.card)
                    .collect(),
                page,
                total_pages: header_number(&headers, "x-wp-totalpages")
                    .ok_or(ImportError::BadResponse)?,
                total: header_number(&headers, "x-wp-total").ok_or(ImportError::BadResponse)?,
            }
        };
        self.browse
            .lock()
            .searches
            .insert(key, result.clone(), Instant::now());
        Ok(result)
    }

    fn cached_search(&self, key: &(String, u32)) -> Option<SearchPage> {
        self.browse.lock().searches.get(key, Instant::now())
    }

    /// One page of a top list: ten ranked games, cards and all.
    ///
    /// The list itself (slugs in rank order) is read from the site's popular
    /// page once per ten minutes, shared by the today, week, month and year
    /// lists of that page. The ten posts of the page then come in one request
    /// by slug, in rank order. `page` starts at 1 and is at most 20, else
    /// `NotFound`. A page past the end of the list is empty. A post that was
    /// not returned, or is not a game, is left out; the others keep their rank.
    pub async fn top_list(&self, list: TopList, page: u32) -> Result<ListPage, ImportError> {
        let result: Result<ListPage, ImportError> = self.top_list_inner(list, page).await;
        if let Err(error) = &result {
            self.log_failure("browse list failed", &self.rest_host(), error);
        }
        result
    }

    async fn top_list_inner(&self, list: TopList, page: u32) -> Result<ListPage, ImportError> {
        if page == 0 || page > MAX_LIST_PAGE {
            return Err(ImportError::NotFound);
        }
        if let Some(cached) = self.cached_list_page(list, page) {
            self.refresh_list_covers(&cached);
            return Ok(cached);
        }

        // One turn covers the list page and the posts request.
        let _turn = self
            .browse
            .rest
            .acquire()
            .await
            .map_err(|_| ImportError::Network)?;
        if let Some(cached) = self.cached_list_page(list, page) {
            self.refresh_list_covers(&cached);
            return Ok(cached);
        }

        let lists: SourceLists = self.source_lists(list.source()).await?;
        let entries: &Vec<ListEntry> = lists
            .iter()
            .find(|(found, _)| *found == list)
            .map(|(_, entries)| entries)
            .ok_or(ImportError::BadResponse)?;
        // At most 200 entries, so these fit in a `u32`.
        let total: u32 = u32::try_from(entries.len()).map_err(|_| ImportError::BadResponse)?;
        let first: usize = (page as usize - 1) * LIST_PAGE_SIZE;
        let wanted: &[ListEntry] = entries
            .get(first..(first + LIST_PAGE_SIZE).min(entries.len()))
            .unwrap_or(&[]);

        let mut hits: Vec<ListHit> = Vec::new();
        if !wanted.is_empty() {
            let slugs: Vec<String> = wanted
                .iter()
                .filter_map(|entry: &ListEntry| last_segment(&entry.url))
                .collect();
            let mut url: Url = self.rest_posts_url()?;
            url.query_pairs_mut()
                .append_pair("slug", &slugs.join(","))
                .append_pair("orderby", "include_slugs")
                .append_pair("per_page", PER_PAGE)
                .append_pair("_fields", FIELDS);
            let (_, _, body): (u16, HeaderMap, Vec<u8>) =
                self.rest_get(&url, MAX_SEARCH_BYTES, &[200]).await?;
            let fetched: Vec<Fetched> = parse_off_thread(body).await?;
            self.remember(&fetched);
            for (offset, entry) in wanted.iter().enumerate() {
                let key: String = post_key(&entry.url);
                let found: Option<&Fetched> = fetched
                    .iter()
                    .find(|item: &&Fetched| item.key == key && item.detail.is_game());
                if let Some(item) = found {
                    hits.push(ListHit {
                        rank: u32::try_from(first + offset + 1)
                            .map_err(|_| ImportError::BadResponse)?,
                        card: item.detail.card.clone(),
                    });
                }
            }
        }

        let result: ListPage = ListPage {
            hits,
            page,
            total_pages: total.div_ceil(LIST_PAGE_SIZE as u32),
            total,
        };
        self.browse
            .lock()
            .list_pages
            .insert((list, page), result.clone(), Instant::now());
        Ok(result)
    }

    /// The lists of one popular page, from the cache or by one request. The
    /// caller holds the request turn.
    async fn source_lists(&self, source: ListSource) -> Result<SourceLists, ImportError> {
        let cached: Option<SourceLists> = self.browse.lock().lists.get(&source, Instant::now());
        if let Some(lists) = cached {
            return Ok(lists);
        }

        let mut url: Url = self.rest_posts_url()?;
        url.set_path(source.path());
        let (_, _, body): (u16, HeaderMap, Vec<u8>) =
            self.rest_get(&url, MAX_BODY_BYTES, &[200]).await?;
        let parsed: Vec<(TopList, Vec<ListEntry>)> =
            tokio::task::spawn_blocking(move || parse_lists(&String::from_utf8_lossy(&body)))
                .await
                .map_err(|_| ImportError::BadResponse)?;
        // A page with no list at all is not worth remembering.
        if parsed.is_empty() {
            return Err(ImportError::BadResponse);
        }
        let lists: SourceLists = Arc::new(parsed);
        self.browse
            .lock()
            .lists
            .insert(source, Arc::clone(&lists), Instant::now());
        Ok(lists)
    }

    fn cached_list_page(&self, list: TopList, page: u32) -> Option<ListPage> {
        self.browse
            .lock()
            .list_pages
            .get(&(list, page), Instant::now())
    }

    /// Makes the covers of a cached list page known again.
    fn refresh_list_covers(&self, page: &ListPage) {
        self.refresh_pictures(
            page.hits
                .iter()
                .filter_map(|hit: &ListHit| hit.card.cover.as_ref()),
        );
    }

    async fn post_inner(&self, url: &Url) -> Result<PostDetail, ImportError> {
        // The address names the post, it is not a request target, so the
        // production rule applies whatever check this fetcher was built with.
        trust::check_page_trusted(url).map_err(untrusted)?;
        if page_kind(url) != Some(PageKind::Post) {
            return Err(ImportError::NotFound);
        }
        let key: String = post_key(url);
        if let Some(cached) = self.cached_post(&key) {
            return self.cached_detail(key, cached).await;
        }
        let slug: String = last_segment(url).ok_or(ImportError::NotFound)?;

        let _turn = self
            .browse
            .rest
            .acquire()
            .await
            .map_err(|_| ImportError::Network)?;
        if let Some(cached) = self.cached_post(&key) {
            return self.cached_detail(key, cached).await;
        }

        let mut request_url: Url = self.rest_posts_url()?;
        request_url
            .query_pairs_mut()
            .append_pair("slug", &slug)
            .append_pair("_fields", FIELDS);
        let (_, _, body): (u16, HeaderMap, Vec<u8>) = self
            .rest_get(&request_url, MAX_SEARCH_BYTES, &[200])
            .await?;
        let fetched: Vec<Fetched> = parse_off_thread(body).await?;
        self.remember(&fetched);
        // Only the post that was asked for: the slug is the last path
        // segment, so `/other/reka/` must not answer with `/reka/`.
        fetched
            .into_iter()
            .find(|item: &Fetched| item.key == key)
            .map(|item: Fetched| item.detail)
            .ok_or(ImportError::NotFound)
    }

    /// A cached post parsed, with its pictures made known again.
    async fn cached_detail(
        &self,
        key: String,
        cached: Arc<CachedPost>,
    ) -> Result<PostDetail, ImportError> {
        let detail: PostDetail = tokio::task::spawn_blocking(move || detail_of(&key, &cached))
            .await
            .map_err(|_| ImportError::BadResponse)?;
        let card: &PostCard = &detail.card;
        self.refresh_pictures(card.cover.iter().chain(&detail.screenshots));
        Ok(detail)
    }

    /// Makes the covers of a cached search page known again.
    fn refresh_covers(&self, page: &SearchPage) {
        self.refresh_pictures(
            page.hits
                .iter()
                .filter_map(|card: &PostCard| card.cover.as_ref()),
        );
    }

    fn cached_post(&self, key: &str) -> Option<Arc<CachedPost>> {
        self.browse
            .lock()
            .posts
            .get(&key.to_owned(), Instant::now())
    }

    async fn image_inner(&self, url: &Url) -> Result<BrowseImage, ImportError> {
        let cached: Option<BrowseImage> = {
            let mut caches: MutexGuard<'_, Caches> = self.browse.lock();
            if !caches.registry.contains(url) {
                return Err(ImportError::Untrusted {
                    host: url.host_str().unwrap_or("(none)").to_owned(),
                });
            }
            caches.images.get(url.as_str())
        };
        if let Some(image) = cached {
            return Ok(image);
        }
        (self.image_check)(url).map_err(untrusted)?;

        let _slot = self
            .browse
            .images
            .acquire()
            .await
            .map_err(|_| ImportError::Network)?;
        // The picture may have been fetched while this call waited.
        if let Some(image) = self.browse.lock().images.get(url.as_str()) {
            return Ok(image);
        }
        let bytes: Vec<u8> =
            read_limited(self.image_client.get(url.clone()), MAX_IMAGE_BYTES).await?;
        let mime: &'static str = match sniff_image(&bytes).ok_or(ImportError::NotAnImage)? {
            "png" => "image/png",
            "jpg" => "image/jpeg",
            "webp" => "image/webp",
            _ => "image/gif",
        };
        let image: BrowseImage = BrowseImage {
            mime,
            data_url: format!("data:{mime};base64,{}", STANDARD.encode(&bytes)),
        };
        self.browse
            .lock()
            .images
            .insert(url.as_str().to_owned(), image.clone());
        Ok(image)
    }

    /// Puts the posts of a reply in the post cache and their picture
    /// addresses in the registry.
    fn remember(&self, fetched: &[Fetched]) {
        let now: Instant = Instant::now();
        let mut caches: MutexGuard<'_, Caches> = self.browse.lock();
        for item in fetched {
            caches
                .posts
                .insert(item.key.clone(), Arc::clone(&item.post), now);
            let card: &PostCard = &item.detail.card;
            register_pictures(
                &mut caches.registry,
                card.cover.iter().chain(&item.detail.screenshots),
            );
        }
    }

    /// Makes the pictures of an answer that came from a cache known again, so
    /// a picture the registry has forgotten since can still be fetched.
    fn refresh_pictures<'a>(&self, pictures: impl Iterator<Item = &'a String>) {
        register_pictures(&mut self.browse.lock().registry, pictures);
    }

    /// GETs `url` after the page check and returns the status (one of
    /// `accepted`), the headers and the body.
    async fn rest_get(
        &self,
        url: &Url,
        max: u64,
        accepted: &[u16],
    ) -> Result<(u16, HeaderMap, Vec<u8>), ImportError> {
        (self.check)(url).map_err(untrusted)?;
        read_response(self.client.get(url.clone()), max, accepted).await
    }

    /// The posts route, on the test origin or the FitGirl site, with no query.
    fn rest_posts_url(&self) -> Result<Url, ImportError> {
        let mut url: Url = match &self.rest_origin {
            Some(origin) => origin.clone(),
            None => Url::parse(SITE_ORIGIN).map_err(|_| ImportError::Network)?,
        };
        url.set_path(POSTS_PATH);
        url.set_query(None);
        url.set_fragment(None);
        Ok(url)
    }

    /// The host browse requests go to, for logs.
    fn rest_host(&self) -> String {
        match self.rest_posts_url() {
            Ok(url) => url.host_str().unwrap_or("(none)").to_owned(),
            Err(_) => "(none)".to_owned(),
        }
    }

    /// Logs a failed browse call: the host and the error kind, never a query,
    /// a post path or a picture address.
    fn log_failure(&self, message: &'static str, host: &str, error: &ImportError) {
        tracing::warn!(host = host, error = error_kind(error), "{message}");
    }
}

/// Adds the addresses that parse as URLs to the registry.
fn register_pictures<'a>(registry: &mut UrlRegistry, pictures: impl Iterator<Item = &'a String>) {
    for picture in pictures {
        if let Ok(url) = Url::parse(picture) {
            registry.add(url);
        }
    }
}

/// [`parse_reply`] on a blocking thread: reading ten large posts is too much
/// work to do on an async worker. A task that did not finish is a bad reply.
async fn parse_off_thread(body: Vec<u8>) -> Result<Vec<Fetched>, ImportError> {
    tokio::task::spawn_blocking(move || parse_reply(&body))
        .await
        .map_err(|_| ImportError::BadResponse)?
}

/// The answer to a page past the last one: an empty page. Any other 400 is an
/// error.
fn page_past_the_end(
    headers: &HeaderMap,
    body: &[u8],
    page: u32,
) -> Result<SearchPage, ImportError> {
    let reply: Value = serde_json::from_slice(body).map_err(|_| ImportError::Http(400))?;
    if reply["code"].as_str() != Some(PAGE_PAST_END) {
        return Err(ImportError::Http(400));
    }
    // The pager counts pages up to the one before this: the UI then shows no
    // "load more". The headers are not always sent with a 400, and when they
    // are missing the total of matches is unknown here, so it is 0.
    Ok(SearchPage {
        hits: Vec::new(),
        page,
        total_pages: header_number(headers, "x-wp-totalpages").unwrap_or(page - 1),
        total: header_number(headers, "x-wp-total").unwrap_or(0),
    })
}

/// Reads a REST reply (a JSON array of posts) into the posts whose own link
/// is a trusted post address; the others are skipped.
fn parse_reply(body: &[u8]) -> Result<Vec<Fetched>, ImportError> {
    let posts: Vec<RestPost> =
        serde_json::from_slice(body).map_err(|_| ImportError::BadResponse)?;
    let mut fetched: Vec<Fetched> = Vec::new();
    for post in posts {
        let Some(url) = trusted_post_link(&post.link) else {
            continue;
        };
        let cached: CachedPost = CachedPost {
            title: post.title.rendered,
            date: post.date,
            content: post.content.rendered,
        };
        fetched.push(Fetched {
            key: post_key(&url),
            detail: detail_of(url.as_str(), &cached),
            post: Arc::new(cached),
        });
    }
    Ok(fetched)
}

/// The parsed post for a cached one.
fn detail_of(link: &str, post: &CachedPost) -> PostDetail {
    parse_post(link, &post.title, &post.date, &post.content)
}

/// `link` as a URL, when it is a post on a trusted page host.
fn trusted_post_link(link: &str) -> Option<Url> {
    let url: Url = Url::parse(link).ok()?;
    trust::check_page_trusted(&url).ok()?;
    (page_kind(&url) == Some(PageKind::Post)).then_some(url)
}

/// The cache key of a post: its address without query and fragment.
fn post_key(url: &Url) -> String {
    let mut key: Url = url.clone();
    key.set_query(None);
    key.set_fragment(None);
    key.into()
}

/// The last non-empty path segment of `url`, percent-decoded.
fn last_segment(url: &Url) -> Option<String> {
    let segment: &str = url
        .path_segments()?
        .rev()
        .find(|segment: &&str| !segment.is_empty())?;
    Some(percent_decode_str(segment).decode_utf8_lossy().into_owned())
}

/// A header read as a whole number.
fn header_number(headers: &HeaderMap, name: &str) -> Option<u32> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn untrusted(error: Untrusted) -> ImportError {
    ImportError::Untrusted { host: error.host }
}
