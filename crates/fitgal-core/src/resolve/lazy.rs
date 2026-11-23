//! `LazyResolver`: starts the browser on the first resolve, not at app start,
//! and starts it again if it died.
//!
//! The browser is the heaviest part of the app, and a user who only looks at
//! the queue never needs it. The resolver therefore holds an
//! `Option<Browser>` that begins as `None`. Each launch reads the *latest*
//! settings, so a new browser path or wait time applies at the next launch.
//!
//! If a resolve fails and the browser is gone (it crashed, or the user closed
//! its window), the browser is dropped and launched **once** more within the
//! same resolve (FR-13). The second result is final, so a broken browser never
//! loops. Launching is behind [`BrowserLauncher`], so tests use a fake instead
//! of a real browser.

use std::path::PathBuf;

use tokio::sync::watch;

use super::{ChromeOptions, ChromeResolver, LinkResolver, Resolved};
use crate::error::ResolveError;
use crate::links::ParsedLink;
use crate::store::Settings;

/// How a [`LazyResolver`] starts, checks and stops its browser.
pub trait BrowserLauncher: Send + Sync {
    /// The running browser this launcher produces.
    type Browser: LinkResolver + Send;

    /// Starts a browser with `options`.
    fn launch(
        &self,
        options: ChromeOptions,
    ) -> impl Future<Output = Result<Self::Browser, ResolveError>> + Send;

    /// True while `browser` is still running.
    fn is_alive(&self, browser: &Self::Browser) -> bool;

    /// Closes `browser` and waits for it to exit.
    fn close(
        &self,
        browser: Self::Browser,
    ) -> impl Future<Output = Result<(), ResolveError>> + Send;
}

/// Launches the real browser through [`ChromeResolver`].
#[derive(Debug, Clone, Copy, Default)]
pub struct ChromeLauncher;

impl BrowserLauncher for ChromeLauncher {
    type Browser = ChromeResolver;

    fn launch(
        &self,
        options: ChromeOptions,
    ) -> impl Future<Output = Result<ChromeResolver, ResolveError>> + Send {
        ChromeResolver::launch(options)
    }

    fn is_alive(&self, browser: &ChromeResolver) -> bool {
        browser.is_alive()
    }

    fn close(
        &self,
        browser: ChromeResolver,
    ) -> impl Future<Output = Result<(), ResolveError>> + Send {
        browser.close()
    }
}

/// A resolver that launches its browser on demand.
pub struct LazyResolver<L: BrowserLauncher = ChromeLauncher> {
    launcher: L,
    /// Read at launch time, so the newest settings are used.
    settings: watch::Receiver<Settings>,
    app_data_dir: PathBuf,
    /// `None` until the first resolve, and again after a dead browser is dropped.
    browser: Option<L::Browser>,
    /// Given to every browser we launch, so "a click is needed" reaches the worker.
    waiting_signal: Option<watch::Sender<bool>>,
}

impl LazyResolver<ChromeLauncher> {
    /// A resolver that will launch the real browser when first needed.
    pub fn new(settings: watch::Receiver<Settings>, app_data_dir: PathBuf) -> Self {
        LazyResolver::with_launcher(ChromeLauncher, settings, app_data_dir)
    }
}

impl<L: BrowserLauncher> LazyResolver<L> {
    /// A resolver that launches browsers through `launcher`. Launches nothing yet.
    pub fn with_launcher(
        launcher: L,
        settings: watch::Receiver<Settings>,
        app_data_dir: PathBuf,
    ) -> Self {
        LazyResolver {
            launcher,
            settings,
            app_data_dir,
            browser: None,
            waiting_signal: None,
        }
    }

    /// True while a browser is held (launched and not yet found dead).
    pub fn is_launched(&self) -> bool {
        self.browser.is_some()
    }

    /// Closes the browser if one was launched. Never launching is fine.
    pub async fn close(self) -> Result<(), ResolveError> {
        match self.browser {
            Some(browser) => self.launcher.close(browser).await,
            None => Ok(()),
        }
    }

    /// Starts a browser and hands it the waiting signal.
    ///
    /// This takes the launcher and signal as arguments instead of `&self`: the
    /// future must be `Send`, and borrowing the whole resolver across the
    /// `.await` would demand `Browser: Sync`.
    async fn launch_browser(
        launcher: &L,
        options: ChromeOptions,
        signal: Option<&watch::Sender<bool>>,
    ) -> Result<L::Browser, ResolveError> {
        let mut browser: L::Browser = launcher.launch(options).await?;
        if let Some(signal) = signal {
            browser.set_waiting_signal(signal.clone());
        }
        Ok(browser)
    }

    /// The held browser if it is alive; otherwise a freshly launched one.
    async fn live_browser(&mut self) -> Result<&mut L::Browser, ResolveError> {
        if let Some(browser) = self.browser.take() {
            if self.launcher.is_alive(&browser) {
                return Ok(self.browser.insert(browser));
            }
            tracing::warn!("the browser is gone; launching a new one");
        }
        // The borrow guard is not `Send`, so it ends with this statement,
        // before the `.await`.
        let options: ChromeOptions =
            ChromeOptions::from_settings(&self.settings.borrow(), self.app_data_dir.clone());
        let browser: L::Browser =
            Self::launch_browser(&self.launcher, options, self.waiting_signal.as_ref()).await?;
        Ok(self.browser.insert(browser))
    }

    /// One attempt: get a live browser and resolve on it.
    async fn resolve_once(&mut self, link: &ParsedLink) -> Result<Resolved, ResolveError> {
        self.live_browser().await?.resolve(link).await
    }

    /// True when the held browser is no longer running.
    ///
    /// This is best-effort: a dead browser's CDP pump task may still run for a
    /// moment, so a death can go unnoticed here. The same-resolve relaunch is
    /// then skipped, and the next resolve checks again before using the browser.
    fn browser_died(&self) -> bool {
        self.browser
            .as_ref()
            .is_some_and(|browser| !self.launcher.is_alive(browser))
    }
}

impl<L: BrowserLauncher> LinkResolver for LazyResolver<L> {
    /// Resolves on the held browser, launching it first if needed. A failure
    /// with a dead browser gets exactly one more attempt on a new browser.
    async fn resolve(&mut self, link: &ParsedLink) -> Result<Resolved, ResolveError> {
        let first: Result<Resolved, ResolveError> = self.resolve_once(link).await;
        if first.is_ok() || !self.browser_died() {
            return first;
        }
        tracing::warn!("the browser died during a resolve; relaunching once");
        self.browser = None;
        self.resolve_once(link).await
    }

    fn set_waiting_signal(&mut self, signal: watch::Sender<bool>) {
        if let Some(browser) = self.browser.as_mut() {
            browser.set_waiting_signal(signal.clone());
        }
        self.waiting_signal = Some(signal);
    }

    /// Shows the window of the held browser. With no browser there is nothing
    /// to show, and one is not launched just for that.
    async fn show_window(&mut self) {
        if let Some(browser) = self.browser.as_mut() {
            browser.show_window().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::time::timeout;
    use url::Url;

    use super::*;
    use crate::links::parse_link;

    /// What one fake browser does: whether its resolve works, and whether it
    /// still counts as running afterwards.
    #[derive(Clone, Copy)]
    struct Script {
        resolves: bool,
        alive: bool,
    }

    const WORKS: Script = Script {
        resolves: true,
        alive: true,
    };
    const DIES: Script = Script {
        resolves: false,
        alive: false,
    };
    const FAILS_ALIVE: Script = Script {
        resolves: false,
        alive: true,
    };

    /// Waiting signals handed to browsers, by launch order (`None` until given).
    type Signals = Arc<Mutex<Vec<Option<watch::Sender<bool>>>>>;

    struct FakeBrowser {
        script: Script,
        shows: Arc<AtomicUsize>,
        /// This browser's slot in the launcher's [`Signals`].
        index: usize,
        signals: Signals,
    }

    impl LinkResolver for FakeBrowser {
        async fn resolve(&mut self, _link: &ParsedLink) -> Result<Resolved, ResolveError> {
            if self.script.resolves {
                Ok(resolved())
            } else {
                Err(ResolveError::BadRedirect)
            }
        }

        async fn show_window(&mut self) {
            self.shows.fetch_add(1, Ordering::SeqCst);
        }

        fn set_waiting_signal(&mut self, signal: watch::Sender<bool>) {
            self.signals.lock().unwrap()[self.index] = Some(signal);
        }
    }

    /// Hands out browsers following `scripts` in order; `WORKS` once they run out.
    #[derive(Default)]
    struct FakeLauncher {
        launches: Arc<AtomicUsize>,
        shows: Arc<AtomicUsize>,
        signals: Signals,
        last_options: Arc<Mutex<Option<ChromeOptions>>>,
        scripts: Mutex<VecDeque<Script>>,
        fail_launch: bool,
        /// While true, `launch` never finishes.
        pend_launch: Arc<AtomicBool>,
    }

    impl FakeLauncher {
        fn with_scripts(scripts: &[Script]) -> FakeLauncher {
            FakeLauncher {
                scripts: Mutex::new(scripts.iter().copied().collect()),
                ..FakeLauncher::default()
            }
        }
    }

    impl BrowserLauncher for FakeLauncher {
        type Browser = FakeBrowser;

        async fn launch(&self, options: ChromeOptions) -> Result<FakeBrowser, ResolveError> {
            self.launches.fetch_add(1, Ordering::SeqCst);
            *self.last_options.lock().unwrap() = Some(options);
            if self.pend_launch.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            if self.fail_launch {
                return Err(ResolveError::BrowserNotFound);
            }
            let script: Script = self.scripts.lock().unwrap().pop_front().unwrap_or(WORKS);
            let index: usize = {
                let mut signals = self.signals.lock().unwrap();
                signals.push(None);
                signals.len() - 1
            };
            Ok(FakeBrowser {
                script,
                shows: self.shows.clone(),
                index,
                signals: self.signals.clone(),
            })
        }

        fn is_alive(&self, browser: &FakeBrowser) -> bool {
            browser.script.alive
        }

        async fn close(&self, _browser: FakeBrowser) -> Result<(), ResolveError> {
            Ok(())
        }
    }

    fn resolved() -> Resolved {
        Resolved {
            direct_url: Url::parse("https://dl.example.invalid/dl/x").unwrap(),
            cookies: Vec::new(),
            user_agent: "FitGalTest/1.0".to_string(),
            click_needed: false,
        }
    }

    fn link() -> ParsedLink {
        parse_link("https://fuckingfast.co/abc#file.rar").unwrap()
    }

    /// A lazy resolver over `launcher`, plus the sender that changes its settings.
    fn lazy(launcher: FakeLauncher) -> (LazyResolver<FakeLauncher>, watch::Sender<Settings>) {
        let (settings, receiver) = watch::channel(Settings::default());
        let resolver = LazyResolver::with_launcher(launcher, receiver, PathBuf::from("/data"));
        (resolver, settings)
    }

    fn launches(resolver: &LazyResolver<FakeLauncher>) -> usize {
        resolver.launcher.launches.load(Ordering::SeqCst)
    }

    #[tokio::test]
    async fn nothing_launches_until_the_first_resolve() {
        let (mut resolver, _settings) = lazy(FakeLauncher::default());
        assert!(!resolver.is_launched());
        assert_eq!(launches(&resolver), 0);

        resolver.resolve(&link()).await.unwrap();
        assert!(resolver.is_launched());
        assert_eq!(launches(&resolver), 1);

        resolver.resolve(&link()).await.unwrap();
        assert_eq!(launches(&resolver), 1);
    }

    #[tokio::test]
    async fn a_failed_launch_is_that_resolves_error_and_the_next_resolve_tries_again() {
        let launcher = FakeLauncher {
            fail_launch: true,
            ..FakeLauncher::default()
        };
        let (mut resolver, _settings) = lazy(launcher);

        let first = resolver.resolve(&link()).await;
        let second = resolver.resolve(&link()).await;

        assert!(matches!(first, Err(ResolveError::BrowserNotFound)));
        assert!(matches!(second, Err(ResolveError::BrowserNotFound)));
        assert!(!resolver.is_launched());
        assert_eq!(launches(&resolver), 2);
    }

    #[tokio::test]
    async fn a_browser_that_died_is_relaunched_once_within_the_same_resolve() {
        let (mut resolver, _settings) = lazy(FakeLauncher::with_scripts(&[DIES, WORKS]));

        let result = resolver.resolve(&link()).await;

        assert!(result.is_ok());
        assert_eq!(launches(&resolver), 2);
    }

    #[tokio::test]
    async fn a_second_death_in_one_resolve_is_returned_not_retried() {
        let (mut resolver, _settings) = lazy(FakeLauncher::with_scripts(&[DIES, DIES, WORKS]));

        let result = resolver.resolve(&link()).await;

        assert!(result.is_err());
        assert_eq!(launches(&resolver), 2);
    }

    #[tokio::test]
    async fn a_browser_found_dead_before_a_later_resolve_is_replaced() {
        let (mut resolver, _settings) = lazy(FakeLauncher::with_scripts(&[
            Script {
                resolves: true,
                alive: false,
            },
            WORKS,
        ]));

        resolver.resolve(&link()).await.unwrap();
        resolver.resolve(&link()).await.unwrap();

        assert_eq!(launches(&resolver), 2);
    }

    #[tokio::test]
    async fn an_error_from_a_live_browser_is_returned_without_relaunch() {
        let (mut resolver, _settings) = lazy(FakeLauncher::with_scripts(&[FAILS_ALIVE]));

        let result = resolver.resolve(&link()).await;

        assert!(result.is_err());
        assert_eq!(launches(&resolver), 1);
        assert!(resolver.is_launched());
    }

    #[tokio::test]
    async fn launch_reads_the_latest_settings() {
        let (mut resolver, settings) = lazy(FakeLauncher::default());
        settings.send_replace(Settings {
            token_wait_secs: 40,
            ..Settings::default()
        });

        resolver.resolve(&link()).await.unwrap();

        let options: ChromeOptions = resolver
            .launcher
            .last_options
            .lock()
            .unwrap()
            .clone()
            .expect("a launch was recorded");
        assert_eq!(options.token_wait, Duration::from_secs(40));
        assert_eq!(options.app_data_dir, PathBuf::from("/data"));
    }

    #[tokio::test]
    async fn show_window_without_a_browser_launches_nothing() {
        let (mut resolver, _settings) = lazy(FakeLauncher::default());

        resolver.show_window().await;

        assert_eq!(launches(&resolver), 0);
    }

    #[tokio::test]
    async fn show_window_reaches_a_launched_browser() {
        let (mut resolver, _settings) = lazy(FakeLauncher::default());
        resolver.resolve(&link()).await.unwrap();

        resolver.show_window().await;

        assert_eq!(resolver.launcher.shows.load(Ordering::SeqCst), 1);
    }

    /// Sends `true` through the signal the launcher's `index`-th browser holds,
    /// the way a real browser would, and returns whether it had one.
    fn browser_raises_signal(resolver: &LazyResolver<FakeLauncher>, index: usize) -> bool {
        match &resolver.launcher.signals.lock().unwrap()[index] {
            Some(signal) => {
                signal.send_replace(true);
                true
            }
            None => false,
        }
    }

    #[tokio::test]
    async fn a_signal_set_before_the_first_launch_reaches_the_launched_browser() {
        let (mut resolver, _settings) = lazy(FakeLauncher::default());
        let (signal, receiver) = watch::channel(false);
        resolver.set_waiting_signal(signal);

        resolver.resolve(&link()).await.unwrap();

        assert!(browser_raises_signal(&resolver, 0));
        assert!(*receiver.borrow());
    }

    #[tokio::test]
    async fn a_relaunched_browser_gets_the_signal_too() {
        let (mut resolver, _settings) = lazy(FakeLauncher::with_scripts(&[DIES, WORKS]));
        let (signal, receiver) = watch::channel(false);
        resolver.set_waiting_signal(signal);

        resolver.resolve(&link()).await.unwrap();

        assert_eq!(launches(&resolver), 2);
        assert!(browser_raises_signal(&resolver, 1));
        assert!(*receiver.borrow());
    }

    #[tokio::test]
    async fn a_signal_set_after_launch_reaches_the_held_browser() {
        let (mut resolver, _settings) = lazy(FakeLauncher::default());
        resolver.resolve(&link()).await.unwrap();
        let (signal, receiver) = watch::channel(false);

        resolver.set_waiting_signal(signal);

        assert!(browser_raises_signal(&resolver, 0));
        assert!(*receiver.borrow());
    }

    #[tokio::test]
    async fn the_relaunch_reads_the_newest_settings() {
        let (mut resolver, settings) = lazy(FakeLauncher::with_scripts(&[DIES, DIES, WORKS]));
        resolver.resolve(&link()).await.unwrap_err();
        settings.send_replace(Settings {
            token_wait_secs: 40,
            ..Settings::default()
        });

        resolver.resolve(&link()).await.unwrap();

        let options: ChromeOptions = resolver
            .launcher
            .last_options
            .lock()
            .unwrap()
            .clone()
            .expect("a launch was recorded");
        assert_eq!(options.token_wait, Duration::from_secs(40));
    }

    #[tokio::test]
    async fn dropping_a_resolve_mid_launch_leaves_no_browser_and_the_next_resolve_launches() {
        let launcher = FakeLauncher::default();
        launcher.pend_launch.store(true, Ordering::SeqCst);
        let (mut resolver, _settings) = lazy(launcher);

        let abandoned = timeout(Duration::from_millis(50), resolver.resolve(&link())).await;
        assert!(abandoned.is_err(), "the launch never finishes");
        assert!(!resolver.is_launched());

        resolver.launcher.pend_launch.store(false, Ordering::SeqCst);
        assert!(resolver.resolve(&link()).await.is_ok());
        assert!(resolver.is_launched());
    }

    #[tokio::test]
    async fn close_without_a_browser_is_ok() {
        let (resolver, _settings) = lazy(FakeLauncher::default());

        assert!(resolver.close().await.is_ok());
    }

    #[tokio::test]
    async fn close_after_a_launch_closes_the_browser() {
        let (mut resolver, _settings) = lazy(FakeLauncher::default());
        resolver.resolve(&link()).await.unwrap();

        assert!(resolver.close().await.is_ok());
    }
}
