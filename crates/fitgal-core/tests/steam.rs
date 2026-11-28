//! Integration tests for the Steam lookup against a local mock server.
//! Nothing here touches the network.
//!
//! The test check trusts only `http://127.0.0.1`; both Steam origins are
//! pointed at the mock server.

use std::fs;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use fitgal_core::steam::{SteamClient, SteamError, SteamMatch, resolve_launch};
use fitgal_core::trust::Untrusted;
use serde_json::{Value, json};
use url::Url;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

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

fn client_for(server: &MockServer) -> SteamClient {
    let origin: Url = Url::parse(&server.uri()).unwrap();
    SteamClient::with_origins(loopback_only, origin.clone(), origin).unwrap()
}

async fn mount_search(server: &MockServer, items: Value) {
    Mock::given(method("GET"))
        .and(path("/api/storesearch/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "items": items })))
        .mount(server)
        .await;
}

async fn mount_info(server: &MockServer, app_id: u32, config: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/v1/info/{app_id}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": { app_id.to_string(): { "config": config } },
            "status": "success"
        })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn exact_name_wins_over_first_hit() {
    let server = MockServer::start().await;
    mount_search(
        &server,
        json!([{ "id": 2, "name": "Hades II" }, { "id": 1145360, "name": "Hades" }]),
    )
    .await;
    mount_info(
        &server,
        1145360,
        json!({ "launch": { "0": { "executable": "Hades.exe" } } }),
    )
    .await;
    let found: SteamMatch = client_for(&server).lookup("hades").await.unwrap().unwrap();
    assert_eq!(found.app_id, 1145360);
    assert_eq!(found.title, "Hades");
    assert_eq!(found.launch, vec!["Hades.exe"]);
}

#[tokio::test]
async fn first_hit_when_no_exact_name() {
    let server = MockServer::start().await;
    mount_search(
        &server,
        json!([{ "id": 7, "name": "Alpha Game" }, { "id": 8, "name": "Beta Game" }]),
    )
    .await;
    mount_info(
        &server,
        7,
        json!({ "launch": { "0": { "executable": "alpha.exe" } } }),
    )
    .await;
    let found: SteamMatch = client_for(&server).lookup("Game").await.unwrap().unwrap();
    assert_eq!(found.app_id, 7);
    assert_eq!(found.title, "Alpha Game");
}

#[tokio::test]
async fn the_term_is_url_encoded() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/storesearch/"))
        .and(query_param("term", "Tom & Jerry: 100%"))
        .and(query_param("l", "english"))
        .and(query_param("cc", "US"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "items": [] })))
        .expect(1)
        .mount(&server)
        .await;
    let found = client_for(&server)
        .lookup("Tom & Jerry: 100%")
        .await
        .unwrap();
    assert_eq!(found, None);
}

#[tokio::test]
async fn only_windows_launch_entries_are_kept() {
    let server = MockServer::start().await;
    mount_search(&server, json!([{ "id": 9, "name": "Mixed" }])).await;
    mount_info(
        &server,
        9,
        json!({ "launch": {
            "0": { "executable": "mixed.exe", "config": { "oslist": "windows" } },
            "1": { "executable": "mixed.sh", "config": { "oslist": "linux" } },
            "2": { "executable": "extra.exe" },
            "3": { "executable": "both.exe", "config": { "oslist": "windows,macos" } }
        } }),
    )
    .await;
    let found = client_for(&server).lookup("Mixed").await.unwrap().unwrap();
    assert_eq!(found.launch, vec!["mixed.exe", "extra.exe", "both.exe"]);
}

#[tokio::test]
async fn backslashes_become_slashes() {
    let server = MockServer::start().await;
    mount_search(
        &server,
        json!([{ "id": 1091500, "name": "Cyberpunk 2077" }]),
    )
    .await;
    mount_info(
        &server,
        1091500,
        json!({ "launch": { "0": {
            "executable": "bin\\x64\\Cyberpunk2077.exe",
            "config": { "oslist": "windows" }
        } } }),
    )
    .await;
    let found = client_for(&server)
        .lookup("Cyberpunk 2077")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.launch, vec!["bin/x64/Cyberpunk2077.exe"]);
}

#[tokio::test]
async fn no_items_is_none() {
    let server = MockServer::start().await;
    mount_search(&server, json!([])).await;
    assert_eq!(client_for(&server).lookup("nothing").await.unwrap(), None);
}

#[tokio::test]
async fn oversized_body_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'a'; 2 * 1024 * 1024 + 1]))
        .mount(&server)
        .await;
    let error = client_for(&server).lookup("big").await.unwrap_err();
    assert_eq!(error, SteamError::TooLarge);
}

#[tokio::test]
async fn redirect_to_an_untrusted_host_is_refused() {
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
    let error = client_for(&server).lookup("x").await.unwrap_err();
    assert_eq!(
        error,
        SteamError::Untrusted {
            host: "localhost".to_owned()
        }
    );
}

#[tokio::test]
async fn http_errors_are_reported() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let error = client_for(&server).lookup("x").await.unwrap_err();
    assert_eq!(error, SteamError::Http(503));
}

#[test]
fn resolve_launch_matches_case_insensitively() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("bin/x64")).unwrap();
    fs::write(dir.path().join("bin/x64/game.exe"), b"MZ").unwrap();
    let found = resolve_launch(dir.path(), &["Bin\\X64\\Game.exe".to_owned()]).unwrap();
    assert_eq!(found, dir.path().join("bin/x64/game.exe"));
}

#[test]
fn resolve_launch_takes_the_first_that_exists() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("b.exe"), b"MZ").unwrap();
    let launch = ["missing.exe".to_owned(), "B.exe".to_owned()];
    let found = resolve_launch(dir.path(), &launch).unwrap();
    assert_eq!(found, dir.path().join("b.exe"));
    assert_eq!(resolve_launch(dir.path(), &["nope.exe".to_owned()]), None);
}

#[test]
fn resolve_launch_returns_a_path_in_the_callers_form() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("Bin")).unwrap();
    fs::write(dir.path().join("Bin/Game.exe"), b"MZ").unwrap();
    let found = resolve_launch(dir.path(), &["bin\\game.exe".to_owned()]).unwrap();
    assert!(found.starts_with(dir.path()));
    assert_eq!(found, dir.path().join("Bin").join("Game.exe"));
}

#[tokio::test]
async fn a_blank_name_is_none_without_a_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    assert_eq!(client_for(&server).lookup("   ").await.unwrap(), None);
}

#[tokio::test]
async fn missing_app_data_gives_a_match_with_no_launch() {
    let server = MockServer::start().await;
    mount_search(&server, json!([{ "id": 5, "name": "Ghost" }])).await;
    Mock::given(method("GET"))
        .and(path("/v1/info/5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": {} })))
        .mount(&server)
        .await;
    let found = client_for(&server).lookup("Ghost").await.unwrap().unwrap();
    assert_eq!(found.app_id, 5);
    assert!(found.launch.is_empty());
}

#[tokio::test]
async fn a_second_redirect_hop_is_checked_too() {
    let untouched = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&untouched)
        .await;
    let target: String = format!("http://localhost:{}/loot", untouched.address().port());

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/storesearch/"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/hop2"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/hop2"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
        .mount(&server)
        .await;
    let error = client_for(&server).lookup("x").await.unwrap_err();
    assert_eq!(
        error,
        SteamError::Untrusted {
            host: "localhost".to_owned()
        }
    );
}

#[tokio::test]
async fn a_chunked_body_over_the_cap_is_cut_while_streaming() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port: u16 = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let mut request = [0u8; 2048];
        let _ = stream.read(&mut request).await;
        let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
        if stream.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..64 {
            let header = format!("{:x}\r\n", chunk.len());
            let sent = stream.write_all(header.as_bytes()).await.is_ok()
                && stream.write_all(&chunk).await.is_ok()
                && stream.write_all(b"\r\n").await.is_ok();
            if !sent {
                return;
            }
        }
        let _ = stream.write_all(b"0\r\n\r\n").await;
    });
    let origin: Url = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    let client = SteamClient::with_origins(loopback_only, origin.clone(), origin).unwrap();
    assert_eq!(
        client.lookup("big").await.unwrap_err(),
        SteamError::TooLarge
    );
}

#[test]
fn resolve_launch_refuses_parent_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    fs::create_dir_all(&game).unwrap();
    fs::write(dir.path().join("x.exe"), b"MZ").unwrap();
    assert_eq!(resolve_launch(&game, &["../x.exe".to_owned()]), None);
    assert_eq!(resolve_launch(&game, &["..\\x.exe".to_owned()]), None);
}

#[cfg(unix)]
#[test]
fn resolve_launch_refuses_a_symlink_out_of_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    fs::create_dir_all(&game).unwrap();
    fs::write(dir.path().join("x.exe"), b"MZ").unwrap();
    std::os::unix::fs::symlink(dir.path().join("x.exe"), game.join("x.exe")).unwrap();
    assert_eq!(resolve_launch(&game, &["x.exe".to_owned()]), None);
}
