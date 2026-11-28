//! Browse tests: search, post and picture fetching against a local mock
//! server. The REST requests are pointed at the mock server with
//! `with_rest_origin`; the posts of the fixture keep their real
//! `fitgirl-repacks.site` links, which pass the production link check.

use std::time::{Duration, Instant};

use fitgal_core::browse::{ListPage, TopList, parse_lists};
use fitgal_core::import::ImportError;
use fitgal_core::import::fetcher::PageFetcher;
use fitgal_core::trust::Untrusted;
use serde_json::{Value, json};
use url::Url;
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::loopback_only;

const SEARCH_JSON: &str = include_str!("../fixtures/browse-search.json");
const POST_PAGE: &str = include_str!("../fixtures/post-page.html");
const POSTS_PATH: &str = "/wp-json/wp/v2/posts";
const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];

/// Allows `http` and `https` on `127.0.0.1`, so an upgraded picture address
/// passes the check and the request itself fails.
fn loopback_any_scheme(url: &Url) -> Result<(), Untrusted> {
    let host: &str = url.host_str().unwrap_or("(none)");
    if matches!(url.scheme(), "http" | "https") && host == "127.0.0.1" {
        Ok(())
    } else {
        Err(Untrusted {
            host: host.to_owned(),
        })
    }
}

fn fetcher_for(server: &MockServer) -> PageFetcher {
    PageFetcher::with_checks(loopback_only, loopback_any_scheme)
        .unwrap()
        .with_rest_origin(Url::parse(&server.uri()).unwrap())
}

fn json_response(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .insert_header("content-type", "application/json")
        .insert_header("x-wp-totalpages", "3")
        .insert_header("x-wp-total", "25")
        .set_body_string(body)
}

async fn mount_search(server: &MockServer, body: &str) {
    Mock::given(method("GET"))
        .and(path(POSTS_PATH))
        .respond_with(json_response(body))
        .mount(server)
        .await;
}

fn post_json(link: &str, content: &str) -> Value {
    json!({
        "id": 1,
        "link": link,
        "date": "2026-10-28T01:37:57",
        "title": { "rendered": "A game" },
        "content": { "rendered": content },
    })
}

/// A post body with a facts paragraph and `cover` as its first image.
fn game_content(cover: &str) -> String {
    format!(
        r#"<p><img src="{cover}"><br>Genres/Tags: <a href="/g">RPG</a><br>Repack Size: 1 GB</p>"#
    )
}

fn reka() -> Url {
    Url::parse("https://fitgirl-repacks.site/reka/").unwrap()
}

#[tokio::test]
async fn search_sends_the_expected_query() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(POSTS_PATH))
        .and(query_param("search", "witcher"))
        .and(query_param("per_page", "10"))
        .and(query_param("page", "2"))
        .and(query_param("_fields", "id,link,date,title,content"))
        .respond_with(json_response(SEARCH_JSON))
        .expect(1)
        .mount(&server)
        .await;
    let page = fetcher_for(&server).search("  witcher ", 2).await.unwrap();
    assert_eq!(page.page, 2);
}

#[tokio::test]
async fn a_search_asks_for_relevance_order() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(POSTS_PATH))
        .and(query_param("search", "witcher"))
        .and(query_param("orderby", "relevance"))
        .respond_with(json_response(SEARCH_JSON))
        .expect(1)
        .mount(&server)
        .await;
    fetcher_for(&server).search("witcher", 1).await.unwrap();
}

#[tokio::test]
async fn the_latest_posts_keep_date_order() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(POSTS_PATH))
        .and(query_param_is_missing("orderby"))
        .respond_with(json_response(SEARCH_JSON))
        .expect(1)
        .mount(&server)
        .await;
    fetcher_for(&server).search("", 1).await.unwrap();
}

#[tokio::test]
async fn an_empty_query_sends_no_search_parameter() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(POSTS_PATH))
        .and(query_param_is_missing("search"))
        .respond_with(json_response(SEARCH_JSON))
        .expect(1)
        .mount(&server)
        .await;
    fetcher_for(&server).search("   ", 1).await.unwrap();
}

#[tokio::test]
async fn special_characters_in_the_query_arrive_as_one_encoded_value() {
    let server = MockServer::start().await;
    mount_search(&server, SEARCH_JSON).await;
    let query: &str = "a&b #1 %2F \"q\" héros";
    fetcher_for(&server).search(query, 1).await.unwrap();

    let requests: Vec<Request> = server.received_requests().await.unwrap();
    let pairs: Vec<(String, String)> = requests[0]
        .url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let searches: Vec<&(String, String)> = pairs.iter().filter(|pair| pair.0 == "search").collect();
    assert_eq!(searches.len(), 1);
    assert_eq!(searches[0].1, query);
    assert_eq!(pairs.len(), 5, "no other parameter may appear: {pairs:?}");
}

#[tokio::test]
async fn a_long_query_is_cut_to_100_characters() {
    let server = MockServer::start().await;
    mount_search(&server, SEARCH_JSON).await;
    let query: String = "é".repeat(150);
    fetcher_for(&server).search(&query, 1).await.unwrap();

    let requests: Vec<Request> = server.received_requests().await.unwrap();
    let sent: String = requests[0]
        .url
        .query_pairs()
        .find(|(key, _)| key == "search")
        .map(|(_, value)| value.into_owned())
        .unwrap();
    assert_eq!(sent.chars().count(), 100);
}

#[tokio::test]
async fn paging_comes_from_the_headers() {
    let server = MockServer::start().await;
    mount_search(&server, SEARCH_JSON).await;
    let page = fetcher_for(&server).search("", 1).await.unwrap();
    assert_eq!((page.page, page.total_pages, page.total), (1, 3, 25));
}

#[tokio::test]
async fn a_digest_post_is_left_out_of_the_hits() {
    let server = MockServer::start().await;
    mount_search(&server, SEARCH_JSON).await;
    let page = fetcher_for(&server).search("", 1).await.unwrap();
    assert_eq!(page.hits.len(), 2);
    assert!(page.hits.iter().all(|card| !card.url.contains("digest")));
}

#[tokio::test]
async fn a_post_with_an_off_host_link_is_skipped() {
    let server = MockServer::start().await;
    let body: String = json!([
        post_json("https://evil.example/game/", &game_content("/a.png")),
        post_json(
            "https://fitgirl-repacks.site/good/",
            &game_content("/b.png")
        ),
    ])
    .to_string();
    mount_search(&server, &body).await;
    let page = fetcher_for(&server).search("", 1).await.unwrap();
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].url, "https://fitgirl-repacks.site/good/");
}

#[tokio::test]
async fn a_page_past_the_end_is_an_empty_last_page() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(400).set_body_string(
            r#"{"code":"rest_post_invalid_page_number","message":"x","data":{"status":400}}"#,
        ))
        .mount(&server)
        .await;
    let page = fetcher_for(&server).search("zzz", 99).await.unwrap();
    assert!(page.hits.is_empty());
    assert_eq!(page.page, 99);
    // The last real page is the one before; the total is unknown here.
    assert_eq!(page.total_pages, 98);
    assert_eq!(page.total, 0);
}

#[tokio::test]
async fn any_other_http_400_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(400).set_body_string(r#"{"code":"other"}"#))
        .mount(&server)
        .await;
    let error = fetcher_for(&server).search("", 1).await.unwrap_err();
    assert_eq!(error, ImportError::Http(400));
}

#[tokio::test]
async fn zero_results_are_an_empty_valid_page() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-wp-totalpages", "0")
                .insert_header("x-wp-total", "0")
                .set_body_string("[]"),
        )
        .mount(&server)
        .await;
    let page = fetcher_for(&server).search("nothing", 1).await.unwrap();
    assert_eq!((page.hits.len(), page.total_pages, page.total), (0, 0, 0));
}

#[tokio::test]
async fn a_non_json_reply_is_a_clear_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>DDoS-Guard</html>"))
        .mount(&server)
        .await;
    let error = fetcher_for(&server).search("", 1).await.unwrap_err();
    assert_eq!(error, ImportError::BadResponse);

    let blocked = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403).set_body_string("<html>blocked</html>"))
        .mount(&blocked)
        .await;
    let error = fetcher_for(&blocked).search("", 1).await.unwrap_err();
    assert_eq!(error, ImportError::Http(403));
}

#[tokio::test]
async fn an_empty_reply_is_a_bad_response() {
    let server = MockServer::start().await;
    mount_search(&server, "").await;
    let error = fetcher_for(&server).search("", 1).await.unwrap_err();
    assert_eq!(error, ImportError::BadResponse);
}

#[tokio::test]
async fn a_json_object_instead_of_an_array_is_bad_response() {
    let server = MockServer::start().await;
    mount_search(&server, r#"{"code":"rest_forbidden","message":"no"}"#).await;
    let error = fetcher_for(&server).search("", 1).await.unwrap_err();
    assert_eq!(error, ImportError::BadResponse);
}

#[tokio::test]
async fn a_redirect_to_an_untrusted_host_stops_without_a_request() {
    let untouched = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&untouched)
        .await;
    let target: String = format!("http://localhost:{}/loot", untouched.address().port());

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
        .mount(&server)
        .await;
    let error = fetcher_for(&server).search("", 1).await.unwrap_err();
    assert_eq!(
        error,
        ImportError::Untrusted {
            host: "localhost".to_owned()
        }
    );
}

#[tokio::test]
async fn the_request_url_goes_through_the_page_check() {
    // The production check trusts only the FitGirl hosts, not the mock server.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = PageFetcher::new()
        .unwrap()
        .with_rest_origin(Url::parse(&server.uri()).unwrap());
    let error = fetcher.search("", 1).await.unwrap_err();
    assert!(matches!(error, ImportError::Untrusted { .. }), "{error:?}");
}

#[tokio::test]
async fn pages_outside_1_to_500_are_not_found_without_a_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    assert_eq!(
        fetcher.search("", 0).await.unwrap_err(),
        ImportError::NotFound
    );
    assert_eq!(
        fetcher.search("", 501).await.unwrap_err(),
        ImportError::NotFound
    );
}

#[tokio::test]
async fn a_repeated_search_is_served_from_the_cache() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_response(SEARCH_JSON))
        .expect(1)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let first = fetcher.search("Witcher", 1).await.unwrap();
    // Same search by another clone, in other letters and with spaces.
    let second = fetcher.clone().search("  witcher ", 1).await.unwrap();
    assert_eq!(first, second);
}

#[tokio::test]
async fn post_is_served_from_the_cache_after_a_search() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_response(SEARCH_JSON))
        .expect(1)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    fetcher.search("", 1).await.unwrap();
    let detail = fetcher.post(&reka()).await.unwrap();
    assert!(detail.card.title.starts_with("REKA"));
}

#[tokio::test]
async fn a_cache_miss_asks_for_the_slug() {
    let server = MockServer::start().await;
    let reply: Vec<Value> = serde_json::from_str::<Vec<Value>>(SEARCH_JSON)
        .unwrap()
        .into_iter()
        .filter(|post| post["link"] == "https://fitgirl-repacks.site/reka/")
        .collect();
    Mock::given(method("GET"))
        .and(path(POSTS_PATH))
        .and(query_param("slug", "reka"))
        .and(query_param("_fields", "id,link,date,title,content"))
        .respond_with(json_response(&Value::from(reply).to_string()))
        .expect(1)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let detail = fetcher.post(&reka()).await.unwrap();
    assert!(detail.card.title.starts_with("REKA"));
    // The second call is a cache hit: the mock allows one request only.
    fetcher.post(&reka()).await.unwrap();
}

#[tokio::test]
async fn a_missing_post_is_not_found() {
    let server = MockServer::start().await;
    mount_search(&server, "[]").await;
    let error = fetcher_for(&server).post(&reka()).await.unwrap_err();
    assert_eq!(error, ImportError::NotFound);
}

#[tokio::test]
async fn a_post_on_an_untrusted_host_is_refused_without_a_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let url: Url = Url::parse("https://example.com/reka/").unwrap();
    let error = fetcher_for(&server).post(&url).await.unwrap_err();
    assert_eq!(
        error,
        ImportError::Untrusted {
            host: "example.com".to_owned()
        }
    );
}

#[tokio::test]
async fn fetch_post_after_a_search_makes_no_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_response(SEARCH_JSON))
        .expect(1)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let searched = fetcher.search("", 1).await.unwrap();
    let witcher: Url =
        Url::parse("https://fitgirl-repacks.site/the-witcher-3-wild-hunt-remastered/").unwrap();
    let page = fetcher.fetch(&witcher).await.unwrap();
    assert_eq!(page.links.len(), 4);
    assert!(page.links[0].starts_with("https://fuckingfast.co/"));
    let searched = searched
        .hits
        .iter()
        .find(|card| card.url == witcher.as_str());
    assert_eq!(
        page.card.map(|card| card.title),
        searched.map(|card| card.title.clone())
    );
    assert!(searched.is_some());
}

#[tokio::test]
async fn image_is_refused_unless_a_post_named_it() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(PNG.to_vec()))
        .expect(0)
        .mount(&server)
        .await;
    let url: Url = Url::parse(&format!("{}/img/box.png", server.uri())).unwrap();
    let error = fetcher_for(&server).image(&url).await.unwrap_err();
    assert_eq!(
        error,
        ImportError::Untrusted {
            host: "127.0.0.1".to_owned()
        }
    );
}

#[tokio::test]
async fn http_image_addresses_are_fetched_over_https() {
    let server = MockServer::start().await;
    let port: u16 = server.address().port();
    let body: String = json!([post_json(
        "https://fitgirl-repacks.site/good/",
        &game_content(&format!("http://127.0.0.1:{port}/box.png"))
    )])
    .to_string();
    mount_search(&server, &body).await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let page = fetcher.search("", 1).await.unwrap();
    let cover: String = page.hits[0].cover.clone().unwrap();
    assert_eq!(cover, format!("https://127.0.0.1:{port}/box.png"));

    // The `http` address was never registered ...
    let plain: Url = Url::parse(&format!("http://127.0.0.1:{port}/box.png")).unwrap();
    assert!(matches!(
        fetcher.image(&plain).await,
        Err(ImportError::Untrusted { .. })
    ));
    // ... the `https` one was: it passes the registry and the check, and the
    // request then fails because the mock server speaks plain `http`.
    let secure: Url = Url::parse(&cover).unwrap();
    assert_eq!(
        fetcher.image(&secure).await.unwrap_err(),
        ImportError::Network
    );
}

/// Pushes every earlier picture address out of the registry.
fn flood_registry(fetcher: &PageFetcher) {
    for index in 0..2_000 {
        fetcher.register_image(Url::parse(&format!("https://flood.test/{index}.png")).unwrap());
    }
}

#[tokio::test]
async fn a_cached_search_makes_its_covers_known_again() {
    let server = MockServer::start().await;
    let port: u16 = server.address().port();
    let body: String = json!([post_json(
        "https://fitgirl-repacks.site/good/",
        &game_content(&format!("http://127.0.0.1:{port}/box.png"))
    )])
    .to_string();
    Mock::given(method("GET"))
        .respond_with(json_response(&body))
        .expect(1)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let page = fetcher.search("", 1).await.unwrap();
    let cover: Url = Url::parse(page.hits[0].cover.as_deref().unwrap()).unwrap();
    flood_registry(&fetcher);
    assert!(matches!(
        fetcher.image(&cover).await,
        Err(ImportError::Untrusted { .. })
    ));

    // The cache answers, and the cover is known again.
    fetcher.search("", 1).await.unwrap();
    assert_eq!(
        fetcher.image(&cover).await.unwrap_err(),
        ImportError::Network
    );
}

#[tokio::test]
async fn a_cached_post_makes_its_pictures_known_again() {
    let server = MockServer::start().await;
    let port: u16 = server.address().port();
    let content: String = format!(
        r#"{}<h3>Screenshots (Click to enlarge)</h3><p><img src="http://127.0.0.1:{port}/shot.jpg"></p>"#,
        game_content(&format!("http://127.0.0.1:{port}/box.png"))
    );
    let body: String =
        json!([post_json("https://fitgirl-repacks.site/good/", &content)]).to_string();
    Mock::given(method("GET"))
        .respond_with(json_response(&body))
        .expect(1)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let good: Url = Url::parse("https://fitgirl-repacks.site/good/").unwrap();
    let detail = fetcher.post(&good).await.unwrap();
    assert_eq!(detail.screenshots.len(), 1);
    let cover: Url = Url::parse(detail.card.cover.as_deref().unwrap()).unwrap();
    let shot: Url = Url::parse(&detail.screenshots[0]).unwrap();
    flood_registry(&fetcher);

    fetcher.post(&good).await.unwrap();
    assert_eq!(
        fetcher.image(&cover).await.unwrap_err(),
        ImportError::Network
    );
    assert_eq!(
        fetcher.image(&shot).await.unwrap_err(),
        ImportError::Network
    );
}

#[tokio::test]
async fn an_image_outside_the_cover_and_screenshots_is_not_registered() {
    let server = MockServer::start().await;
    let port: u16 = server.address().port();
    let content: String = format!(
        r#"{}<p><img src="https://127.0.0.1:{port}/decoy.png"></p><h3>Screenshots (Click to enlarge)</h3><p><img src="http://127.0.0.1:{port}/shot.jpg"></p>"#,
        game_content(&format!("http://127.0.0.1:{port}/box.png"))
    );
    let body: String =
        json!([post_json("https://fitgirl-repacks.site/good/", &content)]).to_string();
    mount_search(&server, &body).await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let good: Url = Url::parse("https://fitgirl-repacks.site/good/").unwrap();
    let detail = fetcher.post(&good).await.unwrap();
    let shot: Url = Url::parse(&detail.screenshots[0]).unwrap();
    let decoy: Url = Url::parse(&format!("https://127.0.0.1:{port}/decoy.png")).unwrap();
    assert!(matches!(
        fetcher.image(&decoy).await,
        Err(ImportError::Untrusted { .. })
    ));
    assert!(!matches!(
        fetcher.image(&shot).await,
        Err(ImportError::Untrusted { .. })
    ));
}

#[tokio::test]
async fn a_registered_image_is_fetched_once_and_cached() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/box.png"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(PNG.to_vec()))
        .expect(1)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let url: Url = Url::parse(&format!("{}/box.png", server.uri())).unwrap();
    fetcher.register_image(url.clone());
    let image = fetcher.image(&url).await.unwrap();
    assert_eq!(image.mime, "image/png");
    assert!(image.data_url.starts_with("data:image/png;base64,"));
    assert_eq!(fetcher.image(&url).await.unwrap(), image);
}

#[tokio::test]
async fn an_image_that_is_not_a_picture_is_refused() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>not a picture</html>"))
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let url: Url = Url::parse(&format!("{}/box.png", server.uri())).unwrap();
    fetcher.register_image(url.clone());
    assert_eq!(
        fetcher.image(&url).await.unwrap_err(),
        ImportError::NotAnImage
    );
}

#[tokio::test]
async fn two_searches_run_one_after_the_other() {
    let delay: Duration = Duration::from_millis(250);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json_response(SEARCH_JSON).set_delay(delay))
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let started: Instant = Instant::now();
    let other: PageFetcher = fetcher.clone();
    let (first, second) = tokio::join!(fetcher.search("one", 1), other.search("two", 1));
    first.unwrap();
    second.unwrap();
    // Side by side they would finish in about one delay.
    assert!(started.elapsed() >= delay * 2, "{:?}", started.elapsed());
}

#[tokio::test]
async fn a_search_body_over_8_mib_is_too_large() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b' '; 8 * 1024 * 1024 + 1]))
        .mount(&server)
        .await;
    let error = fetcher_for(&server).search("", 1).await.unwrap_err();
    assert_eq!(error, ImportError::TooLarge);
}

#[tokio::test]
async fn a_valid_reply_without_paging_headers_is_a_bad_response() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(SEARCH_JSON))
        .mount(&server)
        .await;
    let error = fetcher_for(&server).search("", 1).await.unwrap_err();
    assert_eq!(error, ImportError::BadResponse);
}

#[tokio::test]
async fn a_site_root_and_a_paste_link_in_a_reply_are_skipped() {
    let server = MockServer::start().await;
    let content: String = game_content("/a.png");
    let body: String = json!([
        post_json("https://fitgirl-repacks.site/", &content),
        post_json(
            "https://paste.fitgirl-repacks.site/?4e9d5110a8fd8f09#key",
            &content
        ),
        post_json("/relative/", &content),
        post_json("https://fitgirl-repacks.site/good/", &content),
    ])
    .to_string();
    mount_search(&server, &body).await;
    let page = fetcher_for(&server).search("", 1).await.unwrap();
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].url, "https://fitgirl-repacks.site/good/");
}

#[tokio::test]
async fn a_valid_reply_of_5_mib_is_read() {
    let server = MockServer::start().await;
    let content: String = format!(
        "{}<p>{}</p>",
        game_content("/a.png"),
        "a".repeat(5 * 1024 * 1024)
    );
    let body: String =
        json!([post_json("https://fitgirl-repacks.site/big/", &content)]).to_string();
    mount_search(&server, &body).await;
    let page = fetcher_for(&server).search("", 1).await.unwrap();
    assert_eq!(page.hits.len(), 1);
}

#[tokio::test]
async fn fetch_post_of_an_unsearched_address_makes_one_page_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/game/"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"<a href="https://fuckingfast.co/aaa111#one.rar">one</a>"#),
        )
        .expect(1)
        .mount(&server)
        .await;
    let url: Url = Url::parse(&format!("{}/game/", server.uri())).unwrap();
    let links: Vec<String> = fetcher_for(&server).fetch(&url).await.unwrap().links;
    assert_eq!(links, vec!["https://fuckingfast.co/aaa111#one.rar"]);
}

#[tokio::test]
async fn the_cover_of_an_imported_page_can_be_fetched() {
    let server = MockServer::start().await;
    let port: u16 = server.address().port();
    let page: String = POST_PAGE.replace(
        "https://i1.imageban.ru",
        &format!("http://127.0.0.1:{port}"),
    );
    Mock::given(method("GET"))
        .and(path("/game/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(page))
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let url: Url = Url::parse(&format!("{}/game/", server.uri())).unwrap();
    let card = fetcher.fetch(&url).await.unwrap().card.unwrap();
    let cover: Url = Url::parse(card.cover.as_deref().unwrap()).unwrap();
    assert_eq!(cover.scheme(), "https");
    // The cover is registered, so it passes the registry and the check; the
    // request then fails because the mock server speaks plain `http`.
    assert_eq!(
        fetcher.image(&cover).await.unwrap_err(),
        ImportError::Network
    );
    // An address the page did not name is still refused.
    let other: Url = Url::parse(&format!("https://127.0.0.1:{port}/other.png")).unwrap();
    assert!(matches!(
        fetcher.image(&other).await,
        Err(ImportError::Untrusted { .. })
    ));
}

#[tokio::test]
async fn a_post_at_another_path_with_the_same_slug_is_not_found() {
    let server = MockServer::start().await;
    let reply: Vec<Value> = serde_json::from_str::<Vec<Value>>(SEARCH_JSON)
        .unwrap()
        .into_iter()
        .filter(|post| post["link"] == "https://fitgirl-repacks.site/reka/")
        .collect();
    mount_search(&server, &Value::from(reply).to_string()).await;
    let other: Url = Url::parse("https://fitgirl-repacks.site/anything/reka/").unwrap();
    let error = fetcher_for(&server).post(&other).await.unwrap_err();
    assert_eq!(error, ImportError::NotFound);
}

#[tokio::test]
async fn a_post_detail_uses_the_post_address_without_query_or_fragment() {
    let server = MockServer::start().await;
    mount_search(&server, SEARCH_JSON).await;
    let fetcher: PageFetcher = fetcher_for(&server);
    fetcher.search("", 1).await.unwrap();
    let asked: Url = Url::parse("https://fitgirl-repacks.site/reka/?utm=1#top").unwrap();
    let detail = fetcher.post(&asked).await.unwrap();
    assert_eq!(detail.card.url, "https://fitgirl-repacks.site/reka/");
}

#[tokio::test]
async fn a_registered_image_on_a_host_the_image_check_refuses_is_never_requested() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(PNG.to_vec()))
        .expect(0)
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    // `localhost` is not `127.0.0.1`, so the image check refuses it.
    let url: Url = Url::parse(&format!(
        "http://localhost:{}/box.png",
        server.address().port()
    ))
    .unwrap();
    fetcher.register_image(url.clone());
    assert_eq!(
        fetcher.image(&url).await.unwrap_err(),
        ImportError::Untrusted {
            host: "localhost".to_owned()
        }
    );
}

#[tokio::test]
async fn an_image_redirect_to_a_host_the_image_check_refuses_is_never_requested() {
    let untouched = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(PNG.to_vec()))
        .expect(0)
        .mount(&untouched)
        .await;
    let target: String = format!("http://localhost:{}/loot.png", untouched.address().port());

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let url: Url = Url::parse(&format!("{}/box.png", server.uri())).unwrap();
    fetcher.register_image(url.clone());
    assert_eq!(
        fetcher.image(&url).await.unwrap_err(),
        ImportError::Untrusted {
            host: "localhost".to_owned()
        }
    );
}

#[tokio::test]
async fn an_image_redirect_is_judged_by_the_image_check_not_the_page_check() {
    // The page check (`loopback_only`) refuses `https`; the image check
    // accepts it. A hop to an `https` address is followed by the image
    // client (and then fails to connect), where the page client would have
    // refused it as untrusted.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "https://127.0.0.1:1/box.png"),
        )
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let url: Url = Url::parse(&format!("{}/box.png", server.uri())).unwrap();
    fetcher.register_image(url.clone());
    assert_eq!(fetcher.image(&url).await.unwrap_err(), ImportError::Network);
}

#[tokio::test]
async fn at_most_three_images_are_fetched_at_once() {
    let delay: Duration = Duration::from_millis(300);
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(PNG.to_vec())
                .set_delay(delay),
        )
        .mount(&server)
        .await;
    let fetcher: PageFetcher = fetcher_for(&server);
    let urls: Vec<Url> = (1..=4)
        .map(|number: u32| Url::parse(&format!("{}/{number}.png", server.uri())).unwrap())
        .collect();
    for url in &urls {
        fetcher.register_image(url.clone());
    }
    let started: Instant = Instant::now();
    let results = tokio::join!(
        fetcher.image(&urls[0]),
        fetcher.image(&urls[1]),
        fetcher.image(&urls[2]),
        fetcher.image(&urls[3]),
    );
    results.0.unwrap();
    results.1.unwrap();
    results.2.unwrap();
    results.3.unwrap();
    // Three at once take one delay; the fourth waits for a free place.
    assert!(started.elapsed() >= delay * 2, "{:?}", started.elapsed());
}

const POPULAR_HTML: &str = include_str!("../fixtures/browse-popular.html");
const POPULAR_YEAR_HTML: &str = include_str!("../fixtures/browse-popular-year.html");
const POPULAR_PATH: &str = "/popular-repacks/";
const POPULAR_YEAR_PATH: &str = "/popular-repacks-of-the-year/";

/// The post slugs of one list of a fixture, in rank order.
fn slugs_of(html: &str, list: TopList) -> Vec<String> {
    let (_, entries) = parse_lists(html)
        .into_iter()
        .find(|(found, _)| *found == list)
        .unwrap();
    entries
        .iter()
        .map(|entry| {
            entry
                .url
                .path_segments()
                .unwrap()
                .rev()
                .find(|segment| !segment.is_empty())
                .unwrap()
                .to_owned()
        })
        .collect()
}

/// A REST reply with one game post for each slug asked, except `skip`.
fn slug_reply(skip: &[&str]) -> impl Fn(&Request) -> ResponseTemplate + use<> {
    let skip: Vec<String> = skip.iter().map(|slug| (*slug).to_owned()).collect();
    move |request: &Request| {
        let slugs: String = request
            .url
            .query_pairs()
            .find(|(key, _)| key == "slug")
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default();
        let posts: Vec<Value> = slugs
            .split(',')
            .filter(|slug| !skip.iter().any(|skipped| skipped == slug))
            .map(|slug| {
                post_json(
                    &format!("https://fitgirl-repacks.site/{slug}/"),
                    "<p>Repack Size: 1 GB</p>",
                )
            })
            .collect();
        json_response(&Value::Array(posts).to_string())
    }
}

async fn mount_list_page(server: &MockServer, page_path: &str, html: &str, times: u64) {
    Mock::given(method("GET"))
        .and(path(page_path))
        .respond_with(ResponseTemplate::new(200).set_body_string(html))
        .expect(times)
        .mount(server)
        .await;
}

async fn mount_slug_posts(server: &MockServer, skip: &[&str], times: u64) {
    Mock::given(method("GET"))
        .and(path(POSTS_PATH))
        .and(query_param("orderby", "include_slugs"))
        .and(query_param("per_page", "10"))
        .respond_with(slug_reply(skip))
        .expect(times)
        .mount(server)
        .await;
}

fn ranks(page: &ListPage) -> Vec<u32> {
    page.hits.iter().map(|hit| hit.rank).collect()
}

#[tokio::test]
async fn a_top_list_page_is_one_list_fetch_and_one_post_request() {
    let server = MockServer::start().await;
    mount_list_page(&server, POPULAR_PATH, POPULAR_HTML, 1).await;
    let slugs: String = slugs_of(POPULAR_HTML, TopList::Month).join(",");
    Mock::given(method("GET"))
        .and(path(POSTS_PATH))
        .and(query_param("orderby", "include_slugs"))
        .and(query_param("per_page", "10"))
        .and(query_param("_fields", "id,link,date,title,content"))
        .and(query_param("slug", slugs.as_str()))
        .respond_with(slug_reply(&[]))
        .expect(1)
        .mount(&server)
        .await;

    let page = fetcher_for(&server)
        .top_list(TopList::Month, 1)
        .await
        .unwrap();
    assert_eq!(ranks(&page), vec![1, 2, 3, 4]);
    assert_eq!(page.total, 4);
    assert_eq!(page.total_pages, 1);
    assert_eq!(page.page, 1);
}

#[tokio::test]
async fn a_post_missing_from_the_reply_keeps_the_others_ranks() {
    let server = MockServer::start().await;
    mount_list_page(&server, POPULAR_PATH, POPULAR_HTML, 1).await;
    let second: String = slugs_of(POPULAR_HTML, TopList::Month)[1].clone();
    mount_slug_posts(&server, &[second.as_str()], 1).await;

    let page = fetcher_for(&server)
        .top_list(TopList::Month, 1)
        .await
        .unwrap();
    assert_eq!(ranks(&page), vec![1, 3, 4]);
}

#[tokio::test]
async fn today_after_month_fetches_no_list_page_again() {
    let server = MockServer::start().await;
    mount_list_page(&server, POPULAR_PATH, POPULAR_HTML, 1).await;
    mount_slug_posts(&server, &[], 2).await;

    let fetcher = fetcher_for(&server);
    fetcher.top_list(TopList::Month, 1).await.unwrap();
    let today = fetcher.top_list(TopList::Today, 1).await.unwrap();
    assert!(!today.hits.is_empty());
}

#[tokio::test]
async fn the_year_list_comes_from_its_own_page() {
    let server = MockServer::start().await;
    mount_list_page(&server, POPULAR_YEAR_PATH, POPULAR_YEAR_HTML, 1).await;
    mount_slug_posts(&server, &[], 1).await;

    let page = fetcher_for(&server)
        .top_list(TopList::Year, 1)
        .await
        .unwrap();
    assert_eq!(ranks(&page), vec![1, 2, 3, 4]);
}

#[tokio::test]
async fn the_second_page_reuses_the_list() {
    let entries: String = (1..=12)
        .map(|n| {
            format!(
                r#"<div class="widget-grid-view-image"><a href="https://fitgirl-repacks.site/game-{n}/" title="Game {n}"></a></div>"#
            )
        })
        .collect();
    let html: String = format!(
        r#"<html><body><div class="jetpack_top_posts_widget"><h2 class="widgettitle">Most Popular Repacks of the Month</h2>{entries}</div></body></html>"#
    );
    let server = MockServer::start().await;
    mount_list_page(&server, POPULAR_PATH, &html, 1).await;
    mount_slug_posts(&server, &[], 2).await;

    let fetcher = fetcher_for(&server);
    let first = fetcher.top_list(TopList::Month, 1).await.unwrap();
    let second = fetcher.top_list(TopList::Month, 2).await.unwrap();
    assert_eq!(ranks(&first), (1..=10).collect::<Vec<u32>>());
    assert_eq!(ranks(&second), vec![11, 12]);
    assert_eq!(second.total, 12);
    assert_eq!(second.total_pages, 2);
}

#[tokio::test]
async fn a_page_past_the_end_is_empty_without_a_post_request() {
    let server = MockServer::start().await;
    mount_list_page(&server, POPULAR_PATH, POPULAR_HTML, 1).await;
    Mock::given(method("GET"))
        .and(path(POSTS_PATH))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let page = fetcher_for(&server)
        .top_list(TopList::Month, 2)
        .await
        .unwrap();
    assert!(page.hits.is_empty());
    assert_eq!(page.page, 2);
    assert_eq!(page.total, 4);
    assert_eq!(page.total_pages, 1);
}

#[tokio::test]
async fn a_missing_list_is_a_bad_response() {
    let server = MockServer::start().await;
    mount_list_page(&server, POPULAR_PATH, "<html></html>", 1).await;
    let error = fetcher_for(&server)
        .top_list(TopList::Month, 1)
        .await
        .unwrap_err();
    assert_eq!(error, ImportError::BadResponse);
}

#[tokio::test]
async fn a_list_page_redirect_to_an_untrusted_host_is_refused() {
    let untouched = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&untouched)
        .await;
    let target: String = format!("http://localhost:{}/loot", untouched.address().port());

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(POPULAR_PATH))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
        .mount(&server)
        .await;
    let error = fetcher_for(&server)
        .top_list(TopList::Month, 1)
        .await
        .unwrap_err();
    assert!(matches!(error, ImportError::Untrusted { .. }), "{error:?}");
}

#[tokio::test]
async fn page_zero_and_twenty_one_are_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let fetcher = fetcher_for(&server);
    for page in [0, 21] {
        let error = fetcher.top_list(TopList::Month, page).await.unwrap_err();
        assert_eq!(error, ImportError::NotFound);
    }
}
