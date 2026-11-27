//! Integration tests for `PageFetcher` against a local mock server. Nothing
//! here touches the network.
//!
//! The test check trusts only `http://127.0.0.1`, the way the downloader's
//! tests do; the paste origin is pointed at the mock server so a paste link
//! (which is always the real `https` paste host) reaches it.

use fitgal_core::import::ImportError;
use fitgal_core::import::fetcher::PageFetcher;
use fitgal_core::trust::Untrusted;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;
use wiremock::matchers::{header, method, path, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

mod browse;

const POST_PAGE: &str = include_str!("../fixtures/post-page.html");
const PASTE_JSON: &str = include_str!("../fixtures/paste-tlou.json");
const PASTE_KEY: &str = include_str!("../fixtures/paste-tlou.key");
const PASTE_ID: &str = "4e9d5110a8fd8f09";

/// Allows only `http://127.0.0.1`.
fn loopback_only(url: &Url) -> Result<(), Untrusted> {
    let host: &str = url.host_str().unwrap_or("(none)");
    if url.scheme() == "http" && host == "127.0.0.1" {
        Ok(())
    } else {
        Err(Untrusted {
            host: host.to_owned(),
        })
    }
}

fn fetcher_for(server: &MockServer) -> PageFetcher {
    PageFetcher::with_check(loopback_only)
        .unwrap()
        .with_paste_origin(Url::parse(&server.uri()).unwrap())
}

fn url_on(server: &MockServer, tail: &str) -> Url {
    Url::parse(&format!("{}{tail}", server.uri())).unwrap()
}

fn html_response(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(body)
}

fn post_with_paste_link() -> String {
    format!(
        r#"<a href="https://paste.fitgirl-repacks.site/?{PASTE_ID}#{}">Filehoster: FuckingFast</a>"#,
        PASTE_KEY.trim()
    )
}

async fn mount_post(server: &MockServer, body: &str) {
    Mock::given(method("GET"))
        .and(path("/game/"))
        .respond_with(html_response(body))
        .mount(server)
        .await;
}

#[tokio::test]
async fn post_200_gives_its_links() {
    let server = MockServer::start().await;
    mount_post(
        &server,
        r#"<a href="https://fuckingfast.co/aaa111#one.rar">one</a>
           <a href="https://datanodes.to/x">other</a>"#,
    )
    .await;
    let links = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap()
        .links;
    assert_eq!(links, vec!["https://fuckingfast.co/aaa111#one.rar"]);
}

#[tokio::test]
async fn http_404_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let error = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(error, ImportError::Http(404));
}

#[tokio::test]
async fn body_over_4_mib_is_too_large() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'a'; 4 * 1024 * 1024 + 1]))
        .mount(&server)
        .await;
    let error = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(error, ImportError::TooLarge);
}

#[tokio::test]
async fn redirect_to_untrusted_host_is_never_requested() {
    let untouched = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&untouched)
        .await;
    // `localhost` is not `127.0.0.1`, so `loopback_only` refuses this hop.
    let target: String = format!("http://localhost:{}/loot", untouched.address().port());

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
        .mount(&server)
        .await;
    let error = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        ImportError::Untrusted {
            host: "localhost".to_owned()
        }
    );
    // `untouched` verifies `.expect(0)` when it is dropped.
}

#[tokio::test]
async fn redirect_loop_stops_after_five_hops() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/game/"))
        .mount(&server)
        .await;
    let error = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(error, ImportError::Network);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 6);
}

#[tokio::test]
async fn paste_request_sends_the_header_and_no_fragment() {
    let server = MockServer::start().await;
    mount_post(&server, &post_with_paste_link()).await;
    Mock::given(method("GET"))
        .and(path("/"))
        .and(header("x-requested-with", "JSONHttpRequest"))
        .and(header(
            "user-agent",
            concat!("FitGal-DL/", env!("CARGO_PKG_VERSION")),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(PASTE_JSON))
        .expect(1)
        .mount(&server)
        .await;
    let links = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap()
        .links;
    assert_eq!(links.len(), 112);

    let requests: Vec<Request> = server.received_requests().await.unwrap();
    let paste_request: &Request = requests.last().unwrap();
    assert_eq!(paste_request.url.query(), Some(PASTE_ID));
}

#[tokio::test]
async fn streamed_body_over_4_mib_without_content_length_is_too_large() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port: u16 = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        // Read (and ignore) the request head.
        let mut head: [u8; 4096] = [0; 4096];
        let _ = socket.read(&mut head).await;
        let _ = socket
            .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
            .await;
        // 5 chunks of 1 MiB: past the 4 MiB cap, with no Content-Length.
        let chunk: Vec<u8> = vec![b'a'; 1024 * 1024];
        for _ in 0..5 {
            let sent = socket
                .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                .await;
            if sent.is_err() || socket.write_all(&chunk).await.is_err() {
                return;
            }
            if socket.write_all(b"\r\n").await.is_err() {
                return;
            }
        }
        let _ = socket.write_all(b"0\r\n\r\n").await;
    });
    let fetcher: PageFetcher = PageFetcher::with_check(loopback_only).unwrap();
    let url: Url = Url::parse(&format!("http://127.0.0.1:{port}/game/")).unwrap();
    assert_eq!(
        fetcher.fetch(&url).await.unwrap_err(),
        ImportError::TooLarge
    );
}

#[tokio::test]
async fn paste_status_1_is_gone() {
    let server = MockServer::start().await;
    mount_post(&server, &post_with_paste_link()).await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(r#"{"status":1,"message":"Paste does not exist."}"#),
        )
        .mount(&server)
        .await;
    let error = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(error, ImportError::PasteGone);
}

#[tokio::test]
async fn post_without_links_follows_its_paste_link() {
    let server = MockServer::start().await;
    mount_post(
        &server,
        &format!(
            r#"<div class="entry-content">{}</div>"#,
            post_with_paste_link()
        ),
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/"))
        .and(query_param_is_missing("other"))
        .respond_with(ResponseTemplate::new(200).set_body_string(PASTE_JSON))
        .mount(&server)
        .await;
    let page = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap();
    assert_eq!(page.links.len(), 112);
    assert!(page.links[0].starts_with("https://fuckingfast.co/"));
    assert!(page.card.is_some());
}

#[tokio::test]
async fn a_post_page_gives_its_links_and_a_card() {
    let server = MockServer::start().await;
    mount_post(&server, POST_PAGE).await;
    let page = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap();
    assert_eq!(page.links.len(), 2);
    let card = page.card.unwrap();
    assert!(card.title.starts_with("Cyberpunk 2077: Ultimate Edition"));
    assert_eq!(card.date, "2026-10-25");
}

#[tokio::test]
async fn a_post_without_links_keeps_its_card_after_the_paste() {
    let server = MockServer::start().await;
    let body: String = format!(
        r#"<h1 class="entry-title">Paste game</h1><div class="entry-content"><p>Repack Size: 1 GB</p>{}</div>"#,
        post_with_paste_link()
    );
    mount_post(&server, &body).await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(PASTE_JSON))
        .mount(&server)
        .await;
    let page = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap();
    assert_eq!(page.links.len(), 112);
    assert_eq!(page.card.unwrap().title, "Paste game");
}

#[tokio::test]
async fn a_page_without_entry_content_returns_its_links_and_no_card() {
    let server = MockServer::start().await;
    mount_post(
        &server,
        r#"<a href="https://fuckingfast.co/aaa111#one.rar">one</a>"#,
    )
    .await;
    let page = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap();
    assert_eq!(page.links.len(), 1);
    assert!(page.card.is_none());
}

#[tokio::test]
async fn a_paste_url_has_no_card() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_string(PASTE_JSON))
        .mount(&server)
        .await;
    let paste: Url = Url::parse(&format!(
        "https://paste.fitgirl-repacks.site/?{PASTE_ID}#{}",
        PASTE_KEY.trim()
    ))
    .unwrap();
    let page = fetcher_for(&server).fetch(&paste).await.unwrap();
    assert_eq!(page.links.len(), 112);
    assert!(page.card.is_none());
}

#[tokio::test]
async fn page_with_nothing_is_no_links() {
    let server = MockServer::start().await;
    mount_post(&server, "<p>nothing here</p>").await;
    let error = fetcher_for(&server)
        .fetch(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(error, ImportError::NoLinks);
}

#[tokio::test]
async fn first_url_is_checked_too() {
    let fetcher = PageFetcher::new().unwrap();
    let error = fetcher
        .fetch(&Url::parse("https://example.com/game/").unwrap())
        .await
        .unwrap_err();
    assert_eq!(
        error,
        ImportError::Untrusted {
            host: "example.com".to_owned()
        }
    );
}

const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];

fn cover_fetcher() -> PageFetcher {
    PageFetcher::with_checks(loopback_only, loopback_only).unwrap()
}

async fn mount_image(server: &MockServer, body: Vec<u8>) {
    Mock::given(method("GET"))
        .and(path("/img/box.png"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .mount(server)
        .await;
}

#[tokio::test]
async fn cover_is_the_og_image_of_the_post() {
    let server = MockServer::start().await;
    mount_post(
        &server,
        r#"<meta property="og:image" content="/img/box.png">"#,
    )
    .await;
    mount_image(&server, PNG.to_vec()).await;
    let cover = cover_fetcher()
        .fetch_cover(&url_on(&server, "/game/"))
        .await
        .unwrap();
    assert_eq!(cover.ext, "png");
    assert_eq!(cover.bytes, PNG);
}

#[tokio::test]
async fn cover_falls_back_to_the_first_entry_image() {
    let server = MockServer::start().await;
    mount_post(
        &server,
        r#"<div class="entry-content"><img src="/img/box.png"></div>"#,
    )
    .await;
    mount_image(&server, PNG.to_vec()).await;
    let cover = cover_fetcher()
        .fetch_cover(&url_on(&server, "/game/"))
        .await
        .unwrap();
    assert_eq!(cover.bytes, PNG);
}

#[tokio::test]
async fn a_post_without_a_picture_has_no_cover() {
    let server = MockServer::start().await;
    mount_post(&server, "<p>text only</p>").await;
    let error = cover_fetcher()
        .fetch_cover(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(error, ImportError::NoImage);
}

#[tokio::test]
async fn a_cover_that_is_not_an_image_is_refused() {
    let server = MockServer::start().await;
    mount_post(
        &server,
        r#"<meta property="og:image" content="/img/box.png">"#,
    )
    .await;
    mount_image(&server, b"<html>not a picture</html>".to_vec()).await;
    let error = cover_fetcher()
        .fetch_cover(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(error, ImportError::NotAnImage);
}

#[tokio::test]
async fn a_cover_over_5_mib_is_too_large() {
    let server = MockServer::start().await;
    mount_post(
        &server,
        r#"<meta property="og:image" content="/img/box.png">"#,
    )
    .await;
    let mut big: Vec<u8> = PNG.to_vec();
    big.resize(5 * 1024 * 1024 + 1, 0);
    mount_image(&server, big).await;
    let error = cover_fetcher()
        .fetch_cover(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(error, ImportError::TooLarge);
}

#[tokio::test]
async fn an_http_cover_address_is_refused_by_the_real_image_rule() {
    // `loopback_only` lets the page through; the production image check
    // refuses `http` and IP addresses, so the picture is never requested.
    let server = MockServer::start().await;
    mount_post(
        &server,
        r#"<meta property="og:image" content="/img/box.png">"#,
    )
    .await;
    let error = PageFetcher::with_check(loopback_only)
        .unwrap()
        .fetch_cover(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert!(matches!(error, ImportError::Untrusted { .. }));
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
}

#[tokio::test]
async fn an_image_redirect_to_another_host_is_never_requested() {
    let untouched = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(PNG))
        .expect(0)
        .mount(&untouched)
        .await;
    // `localhost` is not `127.0.0.1`, so `loopback_only` refuses this hop.
    let target: String = format!("http://localhost:{}/img/x.png", untouched.address().port());

    let server = MockServer::start().await;
    mount_post(
        &server,
        r#"<meta property="og:image" content="/img/box.png">"#,
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/img/box.png"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
        .mount(&server)
        .await;
    let error = cover_fetcher()
        .fetch_cover(&url_on(&server, "/game/"))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        ImportError::Untrusted {
            host: "localhost".to_owned()
        }
    );
    // `untouched` verifies `.expect(0)` when it is dropped.
}

/// Like `loopback_only`, but refuses every path under `/img2/`.
fn loopback_but_not_img2(url: &Url) -> Result<(), Untrusted> {
    loopback_only(url)?;
    if url.path().starts_with("/img2/") {
        return Err(Untrusted {
            host: "img2".to_owned(),
        });
    }
    Ok(())
}

#[tokio::test]
async fn image_redirect_hops_follow_the_image_check_not_the_page_check() {
    let server = MockServer::start().await;
    mount_post(
        &server,
        r#"<meta property="og:image" content="/img/box.png">"#,
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/img/box.png"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/img2/box.png"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/img2/box.png"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(PNG))
        .mount(&server)
        .await;
    // The page check would refuse `/img2/`; only the image check governs the hops.
    let cover = PageFetcher::with_checks(loopback_but_not_img2, loopback_only)
        .unwrap()
        .fetch_cover(&url_on(&server, "/game/"))
        .await
        .unwrap();
    assert_eq!(cover.bytes, PNG);
}

#[tokio::test]
async fn a_cover_from_a_non_page_host_is_never_fetched() {
    let error = PageFetcher::new()
        .unwrap()
        .fetch_cover(&Url::parse("https://example.com/game/").unwrap())
        .await
        .unwrap_err();
    assert_eq!(
        error,
        ImportError::Untrusted {
            host: "example.com".to_owned()
        }
    );
}
