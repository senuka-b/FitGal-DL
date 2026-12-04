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

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::browser::{
    Bounds, GetWindowForTargetParams, SetWindowBoundsParams, WindowState,
};
use chromiumoxide::cdp::js_protocol::runtime::{CallArgument, CallFunctionOnParams};
use chromiumoxide::{Browser, BrowserConfig, Page};
use futures::StreamExt;
use serde::Deserialize;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};
use url::Url;

use super::{BrowserCookie, LinkResolver, Resolved};
use crate::error::ResolveError;
use crate::host_env::{EnvChange, host_env_changes};
use crate::links::ParsedLink;
use crate::store::{DEFAULT_TOKEN_WAIT_SECS, Settings};
use crate::trust::{Untrusted, check_trusted};

/// Environment variable that overrides browser discovery with an explicit path.
pub const BROWSER_ENV_VAR: &str = "FITGAL_BROWSER";

/// Browser program names searched on `PATH`, in order of preference.
/// Distributions name the same browser differently, so each has its variants.
const BROWSER_NAMES: [&str; 8] = [
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "brave",
    "brave-browser",
    "microsoft-edge",
    "microsoft-edge-stable",
];

/// Default time to wait for the invisible Turnstile check (requirements FR-10).
/// Derived from the settings default, so the two never disagree.
const DEFAULT_TOKEN_WAIT: Duration = Duration::from_secs(DEFAULT_TOKEN_WAIT_SECS);

/// How often the page is checked for a token.
const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// How many failed probes in a row mean the browser is broken rather than
/// just reloading the page (10 × 500 ms = 5 s).
const MAX_PROBE_FAILURES: u32 = 10;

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

    /// Options for a launch from the user's settings: their browser path,
    /// "show browser" and wait time, no extra flags.
    pub fn from_settings(settings: &Settings, app_data_dir: PathBuf) -> ChromeOptions {
        ChromeOptions {
            browser_path: settings.browser_path.clone(),
            app_data_dir,
            show_window: settings.show_browser,
            token_wait: Duration::from_secs(settings.token_wait_secs),
            extra_args: Vec::new(),
        }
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
    /// Where to say "a human is needed"; set by the queue's resolver worker.
    waiting_signal: Option<watch::Sender<bool>>,
    /// True while the window is on-screen for a click. A cancelled wait never
    /// sends it away, so the next resolution does.
    raised: bool,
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
    /// True when there is nothing left to wait for. A Cloudflare challenge page
    /// must go away first (a token seen on the challenge page itself is not
    /// enough). Otherwise: a token arrived, or there is no widget to wait for.
    /// Today's download page has no widget, so it is settled at once.
    fn is_settled(&self) -> bool {
        !self.challenge && (!self.token.is_empty() || !self.has_widget)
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
    if let Some(path) = std::env::var_os(BROWSER_ENV_VAR).map(PathBuf::from) {
        if path.is_file() {
            return Some(path);
        }
        tracing::warn!(
            path = %path.display(),
            "{BROWSER_ENV_VAR} is not a file; searching for a browser instead"
        );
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
            waiting_signal: None,
            raised: false,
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

    /// True while the connection to the browser is up: the task that pumps
    /// CDP messages ends when the browser exits or crashes.
    pub fn is_alive(&self) -> bool {
        !self.handler_task.is_finished()
    }

    /// Closes the browser and waits for it to exit.
    pub async fn close(mut self) -> Result<(), ResolveError> {
        let result: Result<(), ResolveError> = async {
            self.browser.close().await?;
            self.browser.wait().await?;
            Ok(())
        }
        .await;
        // Stop the CDP pump whatever happened. It must run until here, because
        // it carries the close command; dropping the handle alone would not stop it.
        self.handler_task.abort();
        result
    }

    /// The whole resolution of one link (FR-10, without the cookie reset).
    /// Whatever happens, the tab goes back to `about:blank` afterwards, so the
    /// next link starts clean. A failed cleanup is only logged, so the caller
    /// still sees the real error.
    async fn resolve_link(&mut self, link: &ParsedLink) -> Result<Resolved, ResolveError> {
        let result: Result<Resolved, ResolveError> = self.resolve_on_page(link).await;
        if let Err(error) = self.page.goto("about:blank").await {
            tracing::warn!(%error, "could not reset the tab to about:blank");
        }
        result
    }

    /// The steps of [`Self::resolve_link`] that run on the link's page.
    async fn resolve_on_page(&mut self, link: &ParsedLink) -> Result<Resolved, ResolveError> {
        if self.raised && !self.options.show_window {
            send_window_offscreen(&self.page).await;
            self.raised = false;
        }
        self.page.goto(link.url().as_str()).await?;
        let info: PageInfo = self.page.evaluate(PAGE_INFO_JS).await?.into_value()?;
        tracing::info!(
            status = info.status,
            title = %info.title,
            webdriver = info.webdriver,
            "page loaded"
        );

        let mut click_needed = false;
        let probe: TokenProbe = match wait_for_token(&self.page, self.options.token_wait).await? {
            Some(probe) => probe,
            None => {
                click_needed = true;
                tracing::warn!("click needed: solve the Cloudflare check in the browser window");
                let waiting: WaitingGuard<'_> = WaitingGuard::raise(self.waiting_signal.as_ref());
                raise_window(&self.page).await;
                self.raised = true;
                let probe: TokenProbe = wait_for_human(&self.page).await?;
                drop(waiting);
                if !self.options.show_window {
                    send_window_offscreen(&self.page).await;
                }
                self.raised = false;
                probe
            }
        };
        if probe.token.is_empty() {
            tracing::info!("no Turnstile token on the page; posting /go without one");
        }
        let direct_url: Url = post_go(&self.page, link, &probe.token).await?;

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

    fn set_waiting_signal(&mut self, signal: watch::Sender<bool>) {
        self.waiting_signal = Some(signal);
    }

    /// Puts the window on-screen. The next resolution sends it off-screen
    /// again (FR-10 step 8), because `raised` is set.
    async fn show_window(&mut self) {
        raise_window(&self.page).await;
        self.raised = true;
    }
}

/// Says "a click is needed" for as long as it lives.
///
/// Dropping it sends `false`, so the signal clears on success, on an error
/// and when the resolution is cancelled (the future is dropped mid-wait).
struct WaitingGuard<'a> {
    signal: Option<&'a watch::Sender<bool>>,
}

impl<'a> WaitingGuard<'a> {
    /// Sends `true` (if there is a signal) and returns the guard that will send `false`.
    fn raise(signal: Option<&'a watch::Sender<bool>>) -> WaitingGuard<'a> {
        if let Some(signal) = signal {
            signal.send_replace(true);
        }
        WaitingGuard { signal }
    }
}

impl Drop for WaitingGuard<'_> {
    fn drop(&mut self) {
        if let Some(signal) = self.signal {
            signal.send_replace(false);
        }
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
    BrowserConfig::builder()
        .chrome_executable(browser_path)
        .with_head()
        .disable_default_args()
        .respect_https_errors()
        .viewport(None)
        .window_size(WINDOW_WIDTH, WINDOW_HEIGHT)
        .user_data_dir(profile_dir)
        .args(browser_args(options))
        .envs(browser_env())
        .build()
        .map_err(ResolveError::BadConfig)
}

/// The browser's share of [`host_env_changes`], so an AppImage's bundled
/// libraries never reach it.
///
/// chromiumoxide can only set variables, not remove them, so a variable to
/// remove is set to empty instead: the library loader then adds no folders,
/// and GLib and GTK load none of the image's add-on modules. A change that is
/// not valid UTF-8 is skipped, because chromiumoxide takes `String`s.
fn browser_env() -> Vec<(String, String)> {
    host_env_changes()
        .into_iter()
        .filter_map(|change| {
            let (key, value): (OsString, OsString) = match change {
                EnvChange::Set(key, value) => (key, value),
                EnvChange::Remove(key) => (key, OsString::new()),
            };
            Some((key.into_string().ok()?, value.into_string().ok()?))
        })
        .collect()
}

/// Our browser flags, without the leading `--`.
fn browser_args(options: &ChromeOptions) -> Vec<String> {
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
    args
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

/// Runs [`TOKEN_PROBE_JS`] once and says whether the page is settled.
///
/// A failed probe usually means the page is reloading (for example right after
/// a solved challenge), so it counts as "not settled yet". Only
/// [`MAX_PROBE_FAILURES`] failures in a row are returned as an error.
async fn poll_once(page: &Page, failures: &mut u32) -> Result<Option<TokenProbe>, ResolveError> {
    match probe_token(page).await {
        Ok(probe) => {
            *failures = 0;
            if probe.is_settled() {
                Ok(Some(probe))
            } else {
                Ok(None)
            }
        }
        Err(error) if *failures + 1 < MAX_PROBE_FAILURES => {
            *failures += 1;
            tracing::debug!(%error, "token probe failed; the page may be reloading");
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Polls until the page is settled (see [`TokenProbe::is_settled`]).
/// Returns `None` if `wait` runs out first, which means a human is needed.
async fn wait_for_token(page: &Page, wait: Duration) -> Result<Option<TokenProbe>, ResolveError> {
    let deadline: Instant = Instant::now() + wait;
    let mut failures: u32 = 0;
    loop {
        if let Some(probe) = poll_once(page, &mut failures).await? {
            return Ok(Some(probe));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        sleep(POLL_INTERVAL).await;
    }
}

/// Polls with no time limit while the user solves the check: until a token
/// appears or the challenge page is replaced by the download page.
/// The caller cancels by dropping the future (Ctrl-C in the probe).
async fn wait_for_human(page: &Page) -> Result<TokenProbe, ResolveError> {
    let mut failures: u32 = 0;
    loop {
        if let Some(probe) = poll_once(page, &mut failures).await? {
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
            direct_url_from(link, &redirect).inspect_err(|error| {
                if let ResolveError::UntrustedDomain { host } = error {
                    tracing::warn!(host = %host, "untrusted domain rejected");
                }
            })
        }
        _ => Err(ResolveError::GoRejected {
            status: response.status,
            body: response.body,
        }),
    }
}

/// Turns the `Hx-Redirect` value into a URL. htmx allows a redirect relative to
/// the page, so it is joined onto the link (an absolute value stays as it is).
/// The result must also be on the trusted list, so a host answer cannot choose
/// where the file is downloaded from.
fn direct_url_from(link: &ParsedLink, redirect: &str) -> Result<Url, ResolveError> {
    let url = link
        .url()
        .join(redirect)
        .map_err(|_| ResolveError::BadRedirect)?;
    check_trusted(&url).map_err(|Untrusted { host }| ResolveError::UntrustedDomain { host })?;
    Ok(url)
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
    fn token_on_a_challenge_page_keeps_waiting_until_the_challenge_clears() {
        assert!(!probe("tok", true, true).is_settled());
    }

    #[test]
    fn token_on_the_download_page_ends_the_wait() {
        assert!(probe("tok", true, false).is_settled());
    }

    fn options(show_window: bool) -> ChromeOptions {
        ChromeOptions {
            browser_path: None,
            app_data_dir: PathBuf::from("/tmp/fitgal-test"),
            show_window,
            token_wait: DEFAULT_TOKEN_WAIT,
            extra_args: vec!["ozone-platform=x11".to_string()],
        }
    }

    #[test]
    fn launch_flags_hide_navigator_webdriver() {
        let args: Vec<String> = browser_args(&options(false));
        assert!(args.contains(&"disable-blink-features=AutomationControlled".to_string()));
    }

    #[test]
    fn launch_flags_never_enable_automation() {
        let args: Vec<String> = browser_args(&options(false));
        assert!(!args.iter().any(|arg| arg.contains("enable-automation")));
    }

    #[test]
    fn hidden_window_starts_off_screen_and_shown_window_does_not() {
        let off_screen = "window-position=-2400,-2400".to_string();
        assert!(browser_args(&options(false)).contains(&off_screen));
        assert!(!browser_args(&options(true)).contains(&off_screen));
    }

    #[test]
    fn extra_args_are_passed_through() {
        let args: Vec<String> = browser_args(&options(false));
        assert!(args.contains(&"ozone-platform=x11".to_string()));
    }

    fn link() -> ParsedLink {
        crate::links::parse_link("https://fuckingfast.co/abc123def456#x.bin")
            .expect("test link parses")
    }

    #[test]
    fn absolute_redirect_is_used_as_is() {
        let url: Url = direct_url_from(&link(), "https://dl.fuckingfast.co/dl/secret").unwrap();
        assert_eq!(url.as_str(), "https://dl.fuckingfast.co/dl/secret");
    }

    #[test]
    fn relative_redirect_is_joined_to_the_link() {
        let url: Url = direct_url_from(&link(), "/dl/secret").unwrap();
        assert_eq!(url.as_str(), "https://fuckingfast.co/dl/secret");
    }

    #[test]
    fn bad_redirect_error_does_not_repeat_the_redirect() {
        let error = direct_url_from(&link(), "https://[::1/secret").unwrap_err();
        assert!(matches!(error, ResolveError::BadRedirect));
        assert!(!error.to_string().contains("secret"));
    }

    #[test]
    fn an_outside_host_is_untrusted() {
        let error = direct_url_from(&link(), "https://evil.example/dl/secret").unwrap_err();
        assert!(matches!(&error, ResolveError::UntrustedDomain { host } if host == "evil.example"));
        assert!(!error.to_string().contains("secret"));
    }

    #[test]
    fn a_protocol_relative_url_to_an_outside_host_is_untrusted() {
        let error = direct_url_from(&link(), "//evil.example/dl/secret").unwrap_err();
        assert!(matches!(&error, ResolveError::UntrustedDomain { host } if host == "evil.example"));
    }

    #[test]
    fn an_http_download_url_is_untrusted() {
        let error = direct_url_from(&link(), "http://dl.fuckingfast.co/dl/secret").unwrap_err();
        assert!(matches!(
            &error,
            ResolveError::UntrustedDomain { host } if host == "dl.fuckingfast.co (not https)"
        ));
    }

    #[test]
    fn options_from_settings_copy_every_browser_setting() {
        let settings = Settings {
            browser_path: Some(PathBuf::from("/usr/bin/chromium")),
            show_browser: true,
            token_wait_secs: 40,
            ..Settings::default()
        };

        let options: ChromeOptions =
            ChromeOptions::from_settings(&settings, PathBuf::from("/data"));

        assert_eq!(
            options.browser_path,
            Some(PathBuf::from("/usr/bin/chromium"))
        );
        assert!(options.show_window);
        assert_eq!(options.token_wait, Duration::from_secs(40));
        assert_eq!(options.app_data_dir, PathBuf::from("/data"));
        assert!(options.extra_args.is_empty());
    }
}
