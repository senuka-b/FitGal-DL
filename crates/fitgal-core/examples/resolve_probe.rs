//! `resolve_probe`: the E1 measurement tool.
//!
//! Resolves one or more `fuckingfast.co` links with [`ChromeResolver`], then
//! tests the direct URL with plain `reqwest` requests and prints a report that
//! answers the spike's questions (Q1–Q8 in the E1 spec).
//!
//! ```text
//! cargo run -p fitgal-core --example resolve_probe -- <link>... [--show] [--expiry] [--x11]
//! ```
//!
//! - `--show`   keep the browser window on-screen.
//! - `--expiry` after resolving, re-check the first URL at +1, +5, +15 and +60 minutes (Q5).
//! - `--x11`    run the browser under XWayland instead of native Wayland (Q8).
//!
//! Secrets are never printed: the URL's query string is hidden and only cookie
//! names (not values) are shown.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use fitgal_core::links::{ParsedLink, parse_link};
use fitgal_core::resolve::{ChromeOptions, ChromeResolver, LinkResolver, Resolved};
use reqwest::Client;
use reqwest::cookie::Jar;
use reqwest::header::{CONTENT_RANGE, CONTENT_TYPE, RANGE};
use tokio::time::{Instant, sleep_until};
use url::Url;

/// How many bytes the download test fetches.
const ONE_MIB: u64 = 1024 * 1024;

/// Minutes after resolution at which `--expiry` re-checks the URL (Q5).
const EXPIRY_CHECK_MINUTES: [u64; 4] = [1, 5, 15, 60];

/// Command-line options, parsed by hand from `std::env::args`.
struct Args {
    links: Vec<String>,
    show: bool,
    expiry: bool,
    x11: bool,
}

/// The three HTTP clients compared in Q3.
struct Clients {
    /// No cookies, reqwest's default headers (no User-Agent at all).
    bare: Client,
    /// The browser's cookies, no User-Agent.
    cookies: Client,
    /// The browser's cookies and the browser's User-Agent.
    cookies_and_ua: Client,
}

/// What one ranged request returned.
struct RangeResult {
    status: u16,
    content_range: Option<String>,
    content_type: Option<String>,
}

/// A URL kept for the `--expiry` checks, with the client that works for it.
struct ExpiryTarget {
    url: Url,
    client: Client,
    resolved_at: Instant,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let args: Args = match parse_args() {
        Some(args) => args,
        None => {
            eprintln!("usage: resolve_probe <link>... [--show] [--expiry] [--x11]");
            std::process::exit(2);
        }
    };

    let mut options: ChromeOptions = ChromeOptions::new().expect("app-data folder");
    options.show_window = args.show;
    if args.x11 {
        options.extra_args.push("ozone-platform=x11".to_string());
    }

    let mut resolver: ChromeResolver = ChromeResolver::launch(options)
        .await
        .expect("browser should launch");
    println!("browser:  {}", resolver.browser_path().display());
    println!("pid:      {:?}", resolver.pid());

    let mut expiry_target: Option<ExpiryTarget> = None;
    for raw in &args.links {
        let Some(target) = probe_one(&mut resolver, raw).await else {
            continue;
        };
        if expiry_target.is_none() {
            expiry_target = Some(target);
        }
    }

    if let Err(error) = resolver.close().await {
        eprintln!("closing the browser failed: {error}");
    }

    if args.expiry {
        match expiry_target {
            Some(target) => expiry_checks(&target).await,
            None => println!("\nQ5: skipped, no link resolved"),
        }
    }
}

/// Reads links and flags from the command line. `None` means "print usage".
fn parse_args() -> Option<Args> {
    let mut args = Args {
        links: Vec::new(),
        show: false,
        expiry: false,
        x11: false,
    };
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--show" => args.show = true,
            "--expiry" => args.expiry = true,
            "--x11" => args.x11 = true,
            flag if flag.starts_with("--") => return None,
            _ => args.links.push(arg),
        }
    }
    if args.links.is_empty() {
        None
    } else {
        Some(args)
    }
}

/// Resolves and measures one link. Returns the URL for `--expiry` if it worked.
async fn probe_one(resolver: &mut ChromeResolver, raw: &str) -> Option<ExpiryTarget> {
    println!("\n=== {} ===", redact_link(raw));
    let link: ParsedLink = match parse_link(raw) {
        Ok(link) => link,
        Err(error) => {
            println!("link rejected: {error}");
            return None;
        }
    };

    let started = Instant::now();
    let resolved: Resolved = match resolver.resolve(&link).await {
        Ok(resolved) => resolved,
        Err(error) => {
            println!("Q1 /go:   FAILED after {:?}: {error}", started.elapsed());
            return None;
        }
    };
    let resolved_at = Instant::now();
    print_report_resolution(&resolved, started.elapsed());

    let clients: Clients = match build_clients(&resolved) {
        Ok(clients) => clients,
        Err(error) => {
            println!("could not build the HTTP clients: {}", error.without_url());
            return None;
        }
    };
    let best: Option<Client> = q3_q4_variants(&clients, &resolved.direct_url).await;
    let Some(best) = best else {
        println!("no client variant could download; skipping Q6 and the 1 MiB test");
        return None;
    };
    first_mib(&best, &resolved.direct_url).await;
    range_resume_check(&best, &resolved.direct_url).await;

    Some(ExpiryTarget {
        url: resolved.direct_url,
        client: clients.cookies_and_ua,
        resolved_at,
    })
}

/// Prints Q1/Q2 facts: click, timing, URL host, cookie names, User-Agent.
fn print_report_resolution(resolved: &Resolved, took: Duration) {
    println!("Q1 /go:   200 + Hx-Redirect (resolved in {took:.1?})");
    println!(
        "Q2 click: {}",
        if resolved.click_needed {
            "NEEDED"
        } else {
            "not needed"
        }
    );
    println!("url:      {}", redact_url(&resolved.direct_url));

    let mut by_domain: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for cookie in &resolved.cookies {
        by_domain
            .entry(cookie.domain.as_str())
            .or_default()
            .push(cookie.name.as_str());
    }
    println!("cookies:  {} total", resolved.cookies.len());
    for (domain, names) in &by_domain {
        println!("  {domain}: {}", names.join(", "));
    }
    println!("ua:       {}", resolved.user_agent);
}

/// Builds the three Q3 clients from the browser's cookies and User-Agent.
fn build_clients(resolved: &Resolved) -> reqwest::Result<Clients> {
    let jar = Arc::new(Jar::default());
    for cookie in &resolved.cookies {
        let host: &str = cookie.domain.trim_start_matches('.');
        let Ok(origin) = Url::parse(&format!("https://{host}/")) else {
            continue;
        };
        // A leading dot means "this domain and its subdomains", which a cookie
        // string expresses with a Domain attribute. Without it, host-only.
        let domain_attr: String = if cookie.domain.starts_with('.') {
            format!("; Domain={host}")
        } else {
            String::new()
        };
        let cookie_line = format!(
            "{}={}; Path={}{domain_attr}",
            cookie.name, cookie.value, cookie.path
        );
        jar.add_cookie_str(&cookie_line, &origin);
    }

    Ok(Clients {
        bare: Client::builder().build()?,
        cookies: Client::builder()
            .cookie_provider(Arc::clone(&jar))
            .build()?,
        cookies_and_ua: Client::builder()
            .cookie_provider(jar)
            .user_agent(resolved.user_agent.clone())
            .build()?,
    })
}

/// Q3/Q4: one `Range: bytes=0-0` request per client. Returns the simplest working client.
async fn q3_q4_variants(clients: &Clients, url: &Url) -> Option<Client> {
    let variants: [(&str, &Client); 3] = [
        ("bare", &clients.bare),
        ("cookies", &clients.cookies),
        ("cookies+UA", &clients.cookies_and_ua),
    ];
    let mut best: Option<Client> = None;
    let mut statuses: Vec<u16> = Vec::new();
    let mut challenge_seen = false;
    for (name, client) in variants {
        match range_get(client, url, "bytes=0-0").await {
            Ok(result) => {
                println!(
                    "Q3 {name:<11} status {} content-range {:?} content-type {:?}",
                    result.status, result.content_range, result.content_type
                );
                let html = result
                    .content_type
                    .as_deref()
                    .is_some_and(|value| value.starts_with("text/html"));
                challenge_seen |= html || result.status == 403 || result.status == 503;
                if best.is_none() && (200..300).contains(&result.status) && !html {
                    best = Some(client.clone());
                }
                statuses.push(result.status);
            }
            Err(error) => {
                println!("Q3 {name:<11} request failed: {}", error.without_url());
                statuses.push(0);
            }
        }
    }
    let bare_ok = (200..300).contains(&statuses[0]);
    let full_ok = (200..300).contains(&statuses[2]);
    println!(
        "Q4:       bare {} vs cookies+UA {}; 403/503/HTML challenge seen: {}",
        if bare_ok { "ok" } else { "blocked" },
        if full_ok { "ok" } else { "blocked" },
        if challenge_seen { "YES" } else { "no" }
    );
    best
}

/// Sends one GET with a `Range` header and reads the (small) body.
/// The host sends exactly the requested bytes, even though its `Content-Range`
/// header claims the range runs to the end of the file.
async fn range_get(client: &Client, url: &Url, range: &str) -> reqwest::Result<RangeResult> {
    let response = client.get(url.clone()).header(RANGE, range).send().await?;
    let status: u16 = response.status().as_u16();
    let content_range = header_string(&response, CONTENT_RANGE);
    let content_type = header_string(&response, CONTENT_TYPE);
    response.bytes().await?;
    Ok(RangeResult {
        status,
        content_range,
        content_type,
    })
}

/// Downloads the first MiB and prints size, time and the first bytes.
async fn first_mib(client: &Client, url: &Url) {
    let started = Instant::now();
    let range = format!("bytes=0-{}", ONE_MIB - 1);
    let result = async {
        let response = client.get(url.clone()).header(RANGE, range).send().await?;
        let status = response.status().as_u16();
        let body = response.bytes().await?;
        Ok::<_, reqwest::Error>((status, body))
    }
    .await;
    match result {
        Ok((status, body)) => {
            let seconds = started.elapsed().as_secs_f64();
            let mib = body.len() as f64 / ONE_MIB as f64;
            let head: Vec<String> = body.iter().take(4).map(|b| format!("{b:02x}")).collect();
            println!(
                "1 MiB:    status {status}, {} bytes in {:.0} ms ({:.2} MiB/s), first bytes {}",
                body.len(),
                seconds * 1000.0,
                mib / seconds,
                head.join(" ")
            );
        }
        Err(error) => println!("1 MiB:    failed: {}", error.without_url()),
    }
}

/// Q6: a second ranged request in the middle of the file, then `bytes=0-0` again.
async fn range_resume_check(client: &Client, url: &Url) {
    let total: Option<u64> = match range_get(client, url, "bytes=0-0").await {
        Ok(result) => result
            .content_range
            .as_deref()
            .and_then(total_from_content_range),
        Err(_) => None,
    };
    let Some(total) = total else {
        println!("Q6:       no total size in Content-Range; skipped");
        return;
    };
    let start: u64 = ONE_MIB.min(total / 2);
    let range = format!("bytes={start}-{}", start + 1023);
    match range_get(client, url, &range).await {
        Ok(result) => {
            let start_matches = result
                .content_range
                .as_deref()
                .is_some_and(|value| value.starts_with(&format!("bytes {start}-")));
            println!(
                "Q6 resume: {range} -> status {}, content-range {:?}, start matches: {start_matches}",
                result.status, result.content_range
            );
        }
        Err(error) => println!("Q6 resume: {range} failed: {}", error.without_url()),
    }
    match range_get(client, url, "bytes=0-0").await {
        Ok(result) => println!("Q6 reuse:  bytes=0-0 again -> status {}", result.status),
        Err(error) => println!("Q6 reuse:  failed: {}", error.without_url()),
    }
}

/// Q5: re-requests the URL at each point in [`EXPIRY_CHECK_MINUTES`].
async fn expiry_checks(target: &ExpiryTarget) {
    println!(
        "\nQ5: checking {} over the next hour",
        redact_url(&target.url)
    );
    for minutes in EXPIRY_CHECK_MINUTES {
        sleep_until(target.resolved_at + Duration::from_secs(minutes * 60)).await;
        // `sleep_until` returns at once if the moment already passed, so the
        // real age of the URL is printed next to the label.
        let age_minutes: f64 = target.resolved_at.elapsed().as_secs_f64() / 60.0;
        match range_get(&target.client, &target.url, "bytes=0-0").await {
            Ok(result) => println!(
                "Q5 +{minutes:>2} min (actual {age_minutes:.1}): status {} content-range {:?}",
                result.status, result.content_range
            ),
            Err(error) => println!(
                "Q5 +{minutes:>2} min (actual {age_minutes:.1}): failed: {}",
                error.without_url()
            ),
        }
    }
}

/// Reads a header as text, if present and valid.
fn header_string(
    response: &reqwest::Response,
    name: reqwest::header::HeaderName,
) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// `bytes 0-0/12345` → `Some(12345)`.
fn total_from_content_range(value: &str) -> Option<u64> {
    value.rsplit('/').next()?.parse().ok()
}

/// `https://host/dl/<secret>` → `https://host/<redacted>`.
/// The direct URL's secret is in its path, so the whole path is hidden.
fn redact_url(url: &Url) -> String {
    format!(
        "{}://{}/<redacted>",
        url.scheme(),
        url.host_str().unwrap_or("?")
    )
}

/// Shows only the host of a pasted link, so the report can be shared.
fn redact_link(raw: &str) -> String {
    match Url::parse(raw.trim()) {
        Ok(url) => format!("link on {}", url.host_str().unwrap_or("?")),
        Err(_) => "unparseable link".to_string(),
    }
}
