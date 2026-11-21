//! `ChromeResolver`: resolves links by driving an installed Chromium-family
//! browser over the Chrome DevTools Protocol (CDP), using `chromiumoxide`.
//!
//! The flow per link (requirements FR-10, without its cookie-reset step):
//! 1. open the link in the browser's one tab;
//! 2. if the page shows a Turnstile widget or a Cloudflare challenge, wait a
//!    little for it to clear by itself (today's download page shows neither);
//! 3. if it doesn't clear, raise the window and wait for a human click;
//! 4. `POST /f/<id>/go` from inside the page and read the `Hx-Redirect` header;
//! 5. copy the browser's cookies and User-Agent for the downloader.
//!
//! The browser is headful (Turnstile is more suspicious of headless browsers),
//! uses a persistent profile so Cloudflare's trust survives restarts, and sits
//! off-screen unless a human is needed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::browser::{
    Bounds, GetWindowForTargetParams, SetWindowBoundsParams, WindowState,
};
use chromiumoxide::cdp::js_protocol::runtime::{CallArgument, CallFunctionOnParams};
use chromiumoxide::{Browser, BrowserConfig, Page};
use futures::StreamExt;
use serde::Deserialize;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};
use url::Url;

use super::{BrowserCookie, LinkResolver, Resolved};
use crate::error::ResolveError;
use crate::links::ParsedLink;

/// Environment variable that overrides browser discovery with an explicit path.
pub const BROWSER_ENV_VAR: &str = "FITGAL_BROWSER";

/// Browser program names searched on `PATH`, in order of preference.
const BROWSER_NAMES: [&str; 5] = [
    "chromium",
    "google-chrome",
    "google-chrome-stable",
    "brave",
    "microsoft-edge",
];

/// Default time to wait for the invisible Turnstile check (requirements FR-10).
const DEFAULT_TOKEN_WAIT: Duration = Duration::from_secs(15);

/// How often the page is checked for a token.
const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Where the window goes when it should be out of sight: far off the top-left of the screen.
const OFFSCREEN_POSITION: i64 = -2400;

/// Where the window goes when a human is needed.
const ONSCREEN_POSITION: i64 = 80;

/// Window size. Big enough for the Turnstile widget, small enough not to be in the way.
const WINDOW_WIDTH: u32 = 520;
const WINDOW_HEIGHT: u32 = 640;

/// Reads the page's HTTP status, title and `navigator.webdriver` after navigation
/// (status and title study removed files, Q7; `webdriver` shows whether the page
/// can tell the browser is automated).
const PAGE_INFO_JS: &str = "({ \
    status: performance.getEntriesByType('navigation')[0]?.responseStatus ?? 0, \
    title: document.title, \
    webdriver: navigator.webdriver === true })";

/// Looks for a Turnstile token, for any sign of the Turnstile widget, and for a
/// Cloudflare challenge page (served with status 403 or 503 instead of the file page).
const TOKEN_PROBE_JS: &str = "({ \
    token: String(window.turnstileToken || \
        document.querySelector('[name=\"cf-turnstile-response\"]')?.value || ''), \
    hasWidget: !!(document.querySelector('.cf-turnstile') || \
        document.querySelector('[name=\"cf-turnstile-response\"]') || \
        document.querySelector('iframe[src*=\"turnstile\"]')), \
    challenge: [403, 503].includes( \
        performance.getEntriesByType('navigation')[0]?.responseStatus ?? 0) })";

/// Posts the token to `/go` from inside the page, so the request carries the
/// page's cookies and origin. The values arrive as **function arguments**
/// (JSON over CDP), never pasted into this source text.
const POST_GO_JS: &str = "async function (fileId, link, token) {
    const response = await fetch('/f/' + encodeURIComponent(fileId) + '/go', {
        method: 'POST',
        headers: { 'HX-Request': 'true', 'HX-Current-URL': link },
        body: new URLSearchParams({ 'cf-turnstile-response': token }),
    });
    const text = await response.text();
    return {
        status: response.status,
        redirect: response.headers.get('Hx-Redirect'),
        body: text.slice(0, 300),
    };
}";

/// Settings for launching the browser.
#[derive(Debug, Clone)]
pub struct ChromeOptions {
    /// Browser to run. `None` means "find one" with [`find_browser`].
    pub browser_path: Option<PathBuf>,
    /// FitGal-DL's app-data folder. The profile and `browser.pid` live inside it.
    pub app_data_dir: PathBuf,
    /// Keep the window on-screen the whole time (debugging, the probe's `--show`).
    pub show_window: bool,
    /// How long to wait for the invisible check before asking for a click.
    pub token_wait: Duration,
    /// Extra browser flags without the leading `--`, e.g. `ozone-platform=x11`.
    pub extra_args: Vec<String>,
}

impl ChromeOptions {
    /// Default options: auto-detect the browser, hide the window, wait 15 s.
    ///
    /// The app-data folder is the OS's local data folder plus `FitGal-DL`
    /// (`~/.local/share/FitGal-DL` on Linux, `%LOCALAPPDATA%\FitGal-DL` on Windows).
    pub fn new() -> Result<ChromeOptions, ResolveError> {
        let base = directories::BaseDirs::new().ok_or(ResolveError::NoAppDataDir)?;
        Ok(ChromeOptions {
            browser_path: None,
            app_data_dir: base.data_local_dir().join("FitGal-DL"),
            show_window: false,
            token_wait: DEFAULT_TOKEN_WAIT,
            extra_args: Vec::new(),
        })
    }
}

/// A running browser with one tab, ready to resolve links one at a time.
pub struct ChromeResolver {
    browser: Browser,
    page: Page,
    /// Background task that pumps CDP messages between us and the browser.
    handler_task: JoinHandle<()>,
    browser_path: PathBuf,
    pid: Option<u32>,
    options: ChromeOptions,
}

/// What [`TOKEN_PROBE_JS`] returns.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenProbe {
    token: String,
    has_widget: bool,
    challenge: bool,
}

impl TokenProbe {
    /// True when there is nothing left to wait for: a token arrived, or the
    /// page shows neither a Turnstile widget nor a Cloudflare challenge.
    /// Today's download page has no widget, so it is settled at once.
    fn is_settled(&self) -> bool {
        !self.token.is_empty() || (!self.has_widget && !self.challenge)
    }
}

/// What [`PAGE_INFO_JS`] returns.
#[derive(Debug, Deserialize)]
struct PageInfo {
    status: u16,
    title: String,
    webdriver: bool,
}

/// What [`POST_GO_JS`] returns.
#[derive(Debug, Deserialize)]
struct GoResponse {
    status: u16,
    redirect: Option<String>,
    body: String,
}

/// Finds a Chromium-family browser (requirements FR-7).
///
/// Order: the `FITGAL_BROWSER` variable, then [`BROWSER_NAMES`] on `PATH`,
/// then (Windows only) the standard install folders.
pub fn find_browser() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(BROWSER_ENV_VAR).map(PathBuf::from)
        && path.is_file()
    {
        return Some(path);
    }
    if let Some(path) = find_on_path() {
        return Some(path);
    }
    find_in_install_dirs()
}

/// Searches each folder on `PATH` for each name in [`BROWSER_NAMES`].
fn find_on_path() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    for name in BROWSER_NAMES {
        let file_name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        for dir in &dirs {
            let candidate = dir.join(&file_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Chrome, then Edge, then Brave in the usual Windows install folders.
#[cfg(windows)]
fn find_in_install_dirs() -> Option<PathBuf> {
    const RELATIVE_PATHS: [&str; 3] = [
        r"Google\Chrome\Application\chrome.exe",
        r"Microsoft\Edge\Application\msedge.exe",
        r"BraveSoftware\Brave-Browser\Application\brave.exe",
    ];
    let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(|var| std::env::var_os(var).map(PathBuf::from))
        .collect();
    for relative in RELATIVE_PATHS {
        for root in &roots {
            let candidate = root.join(relative);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Linux has no standard install folders outside `PATH`.
#[cfg(not(windows))]
fn find_in_install_dirs() -> Option<PathBuf> {
    None
}

impl ChromeResolver {
    /// Starts the browser and opens one blank tab.
    pub async fn launch(options: ChromeOptions) -> Result<ChromeResolver, ResolveError> {
        let browser_path: PathBuf = match &options.browser_path {
            Some(path) => path.clone(),
            None => find_browser().ok_or(ResolveError::BrowserNotFound)?,
        };
        let profile_dir: PathBuf = options.app_data_dir.join("browser-profile");
        std::fs::create_dir_all(&profile_dir)?;

        let config: BrowserConfig = build_config(&options, &browser_path, &profile_dir)?;
        let (mut browser, mut handler) = Browser::launch(config).await?;

        // chromiumoxide needs its `Handler` polled constantly; it is the loop that
        // reads and writes the browser's WebSocket. It runs as its own task.
        let handler_task: JoinHandle<()> = tokio::spawn(async move {
            while let Some(result) = handler.next().await {
                if let Err(error) = result {
                    tracing::debug!(%error, "CDP handler message error");
                }
            }
        });

        let page: Page = browser.new_page("about:blank").await?;
        let pid: Option<u32> = browser
            .get_mut_child()
            .and_then(|child| child.as_mut_inner().id());
        write_pid_file(&options.app_data_dir, pid)?;
        tracing::info!(browser = %browser_path.display(), ?pid, "browser launched");

        Ok(ChromeResolver {
            browser,
            page,
            handler_task,
            browser_path,
            pid,
            options,
        })
    }

    /// The browser executable in use.
    pub fn browser_path(&self) -> &Path {
        &self.browser_path
    }

    /// The browser's process id, if the OS reported one.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Closes the browser and waits for it to exit.
    pub async fn close(mut self) -> Result<(), ResolveError> {
        self.browser.close().await?;
        self.browser.wait().await?;
        self.handler_task.abort();
        Ok(())
    }

    /// The whole resolution of one link (FR-10, without the cookie reset).
    async fn resolve_link(&mut self, link: &ParsedLink) -> Result<Resolved, ResolveError> {
        self.page.goto(link.url().as_str()).await?;
        let info: PageInfo = self.page.evaluate(PAGE_INFO_JS).await?.into_value()?;
        tracing::info!(
            status = info.status,
            title = %info.title,
            webdriver = info.webdriver,
            "page loaded"
        );

        let mut probe: TokenProbe = wait_for_token(&self.page, self.options.token_wait).await?;
        let mut click_needed = false;
        if !probe.is_settled() {
            click_needed = true;
            tracing::warn!("click needed: solve the Cloudflare check in the browser window");
            raise_window(&self.page).await;
            probe = wait_for_human(&self.page).await?;
            if !self.options.show_window {
                send_window_offscreen(&self.page).await;
            }
        }
        if probe.token.is_empty() {
            tracing::info!("no Turnstile token on the page; posting /go without one");
        }

        let post_result = post_go(&self.page, link, &probe.token).await;
        // Leave the page whatever happened, so the next link starts clean.
        self.page.goto("about:blank").await?;
        let direct_url: Url = post_result?;

        let cookies: Vec<BrowserCookie> = self
            .browser
            .get_cookies()
            .await?
            .into_iter()
            .map(|cookie| BrowserCookie {
                name: cookie.name,
                value: cookie.value,
                domain: cookie.domain,
                path: cookie.path,
            })
            .collect();
        let user_agent: String = self
            .page
            .evaluate("navigator.userAgent")
            .await?
            .into_value()?;

        Ok(Resolved {
            direct_url,
            cookies,
            user_agent,
            click_needed,
        })
    }
}

impl LinkResolver for ChromeResolver {
    fn resolve(
        &mut self,
        link: &ParsedLink,
    ) -> impl Future<Output = Result<Resolved, ResolveError>> + Send {
        self.resolve_link(link)
    }
}

/// Builds the browser launch settings.
///
/// chromiumoxide's default flags are switched off because they include
/// `--enable-automation`, which tells pages (and Cloudflare) the browser is automated.
fn build_config(
    options: &ChromeOptions,
    browser_path: &Path,
    profile_dir: &Path,
) -> Result<BrowserConfig, ResolveError> {
    let mut args: Vec<String> = vec![
        "no-first-run".to_string(),
        "no-default-browser-check".to_string(),
        // Keep timers and rendering running while the window is hidden or covered;
        // otherwise Turnstile stalls.
        "disable-background-timer-throttling".to_string(),
        "disable-backgrounding-occluded-windows".to_string(),
        "disable-renderer-backgrounding".to_string(),
        // Stops Blink from setting `navigator.webdriver = true`, which pages
        // (and Cloudflare) read as "this browser is automated".
        "disable-blink-features=AutomationControlled".to_string(),
    ];
    if !options.show_window {
        args.push(format!(
            "window-position={OFFSCREEN_POSITION},{OFFSCREEN_POSITION}"
        ));
    }
    args.extend(options.extra_args.iter().cloned());

    BrowserConfig::builder()
        .chrome_executable(browser_path)
        .with_head()
        .disable_default_args()
        .respect_https_errors()
        .viewport(None)
        .window_size(WINDOW_WIDTH, WINDOW_HEIGHT)
        .user_data_dir(profile_dir)
        .args(args)
        .build()
        .map_err(|message| ResolveError::Io(std::io::Error::other(message)))
}

/// Writes the browser's PID to `<app_data>/browser.pid` (requirements C7).
/// A later version uses it to kill a browser left over from a crash.
fn write_pid_file(app_data_dir: &Path, pid: Option<u32>) -> Result<(), ResolveError> {
    if let Some(pid) = pid {
        std::fs::write(app_data_dir.join("browser.pid"), pid.to_string())?;
    }
    Ok(())
}

/// Runs [`TOKEN_PROBE_JS`] once.
async fn probe_token(page: &Page) -> Result<TokenProbe, ResolveError> {
    Ok(page.evaluate(TOKEN_PROBE_JS).await?.into_value()?)
}

/// Polls until the page is settled (see [`TokenProbe::is_settled`]) or `wait`
/// runs out. Returns the last probe.
async fn wait_for_token(page: &Page, wait: Duration) -> Result<TokenProbe, ResolveError> {
    let deadline: Instant = Instant::now() + wait;
    loop {
        let probe: TokenProbe = probe_token(page).await?;
        if probe.is_settled() || Instant::now() >= deadline {
            return Ok(probe);
        }
        sleep(POLL_INTERVAL).await;
    }
}

/// Polls with no time limit while the user solves the check: until a token
/// appears or the challenge page is replaced by the download page.
/// The caller cancels by dropping the future (Ctrl-C in the probe).
async fn wait_for_human(page: &Page) -> Result<TokenProbe, ResolveError> {
    loop {
        let probe: TokenProbe = probe_token(page).await?;
        if probe.is_settled() {
            return Ok(probe);
        }
        sleep(POLL_INTERVAL).await;
    }
}

/// Calls [`POST_GO_JS`] with the file id, link and token as JSON arguments.
async fn post_go(page: &Page, link: &ParsedLink, token: &str) -> Result<Url, ResolveError> {
    let mut call = CallFunctionOnParams::new(POST_GO_JS);
    call.arguments = Some(vec![
        json_argument(serde_json::json!(link.file_id())),
        json_argument(serde_json::json!(link.url().as_str())),
        json_argument(serde_json::json!(token)),
    ]);
    let response: GoResponse = page.evaluate_function(call).await?.into_value()?;
    tracing::info!(status = response.status, "/go answered");

    match response.redirect {
        Some(redirect) if response.status == 200 && !redirect.is_empty() => {
            Url::parse(&redirect).map_err(|_| ResolveError::BadRedirect(redirect))
        }
        _ => Err(ResolveError::GoRejected {
            status: response.status,
            body: response.body,
        }),
    }
}

/// Wraps a JSON value as a CDP call argument.
fn json_argument(value: serde_json::Value) -> CallArgument {
    CallArgument {
        value: Some(value),
        ..CallArgument::default()
    }
}

/// Moves the window on-screen and to the front, so the user can click.
/// Failures are only logged: some compositors (Wayland) ignore window moves.
async fn raise_window(page: &Page) {
    if let Err(error) = move_window(page, ONSCREEN_POSITION).await {
        tracing::warn!(%error, "could not move the browser window on-screen");
    }
    if let Err(error) = page.bring_to_front().await {
        tracing::warn!(%error, "could not bring the browser tab to the front");
    }
}

/// Moves the window back off-screen. Failures are only logged.
async fn send_window_offscreen(page: &Page) {
    if let Err(error) = move_window(page, OFFSCREEN_POSITION).await {
        tracing::warn!(%error, "could not move the browser window off-screen");
    }
}

/// Moves the tab's window to `(position, position)` with CDP `Browser.setWindowBounds`.
async fn move_window(page: &Page, position: i64) -> Result<(), ResolveError> {
    let window = page.execute(GetWindowForTargetParams::default()).await?;
    let bounds = Bounds {
        left: Some(position),
        top: Some(position),
        window_state: Some(WindowState::Normal),
        ..Bounds::default()
    };
    page.execute(SetWindowBoundsParams::new(window.result.window_id, bounds))
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(token: &str, has_widget: bool, challenge: bool) -> TokenProbe {
        TokenProbe {
            token: token.to_string(),
            has_widget,
            challenge,
        }
    }

    #[test]
    fn download_page_without_widget_needs_no_waiting() {
        assert!(probe("", false, false).is_settled());
    }

    #[test]
    fn widget_without_token_keeps_waiting() {
        assert!(!probe("", true, false).is_settled());
    }

    #[test]
    fn challenge_page_keeps_waiting_before_its_widget_renders() {
        assert!(!probe("", false, true).is_settled());
    }

    #[test]
    fn token_ends_the_wait_even_on_a_challenge_page() {
        assert!(probe("tok", true, true).is_settled());
    }
}
