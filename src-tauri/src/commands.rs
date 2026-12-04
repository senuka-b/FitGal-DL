//! The commands the webview can call. Each validates input, calls
//! `fitgal-core` and maps errors through [`AppError`]; none holds logic.
//!
//! Keep the list in step with `build.rs`, `capabilities/default.json` and
//! `generate_handler!` in `main.rs`. JS passes arguments in camelCase
//! (`deleteFiles`, `gameId`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use fitgal_core::browse::{ListPage, PostCard, PostDetail, SearchPage, TopList};
use fitgal_core::extract::{DeleteMode, Extraction};
use fitgal_core::import::fetcher::{PageFetcher, PageImport, PageKind, page_kind};
use fitgal_core::library::discover;
use fitgal_core::library::exe::rank_executables;
use fitgal_core::library::{
    LaunchSettings, LibraryError, LibraryHandle, LibraryView, RunnerReport,
};
use fitgal_core::links::{
    BatchGroup, FetchedPage, ParsedBatch, ParsedLink, parse_input, parse_link,
};
use fitgal_core::queue::{
    AddedLinks, BulkAction, EditedFiles, FileId, GameId, GameView, MoveError, Origin, QueueError,
    QueueHandle, QueueSnapshot, Selection, Target,
};
use fitgal_core::relocate;
use fitgal_core::steam::{self, SteamMatch};
use fitgal_core::store::Settings;
use fitgal_core::trust::check_page_trusted;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use url::Url;

use crate::error::AppError;
use crate::settings::download_root;
use crate::state::AppState;
use crate::updater::{RELEASE_PAGE, UpdateView};

/// What `parse_links` returns: the parsed rows, the games they make and a
/// folder to suggest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParseResult {
    /// The rows, the groups and the suggested game name.
    #[serde(flatten)]
    pub batch: ParsedBatch,
    /// The download root joined with the first group's suggested name, if both are known.
    pub suggested_folder: Option<PathBuf>,
}

/// Joins a parsed batch with the folder to suggest for its first group.
fn build_parse_result(batch: ParsedBatch, root: Option<PathBuf>) -> ParseResult {
    let name: Option<&str> = batch
        .groups
        .first()
        .and_then(|group: &BatchGroup| group.suggested_name.as_deref());
    let suggested_folder: Option<PathBuf> = suggested_folder(root, name);
    ParseResult {
        batch,
        suggested_folder,
    }
}

/// A copy of everything the queue holds.
#[tauri::command]
pub async fn snapshot(state: State<'_, AppState>) -> Result<QueueSnapshot, AppError> {
    Ok(state.queue.snapshot().await?)
}

/// Reads pasted text (lines or HTML) into rows, flagging links already in
/// the queue. `pages` are the page fetches the dialog already holds.
#[tauri::command]
pub async fn parse_links(
    state: State<'_, AppState>,
    text: String,
    pages: Vec<FetchedPage>,
) -> Result<ParseResult, AppError> {
    let queue: QueueSnapshot = state.queue.snapshot().await?;
    let known_ids: HashSet<String> = queue
        .games
        .iter()
        .flat_map(|game| game.files.iter().map(|file| file.link_id.clone()))
        .collect();
    let batch: ParsedBatch = parse_input(&text, &pages, &known_ids);
    Ok(build_parse_result(
        batch,
        download_root(&state.settings.get()),
    ))
}

/// Checks a page address before any request: it must be a URL, a trusted
/// FitGirl page host and a post or paste. The message never repeats the
/// address, which may carry a paste key.
fn checked_page_url(text: &str) -> Result<Url, String> {
    let url: Url = Url::parse(text.trim()).map_err(|_| "That is not a web address.".to_string())?;
    if check_page_trusted(&url).is_err() {
        return Err("That is not a FitGirl page.".to_string());
    }
    let kind: Option<PageKind> = page_kind(&url);
    if kind.is_none() {
        return Err("That FitGirl address is not a post or a paste.".to_string());
    }
    Ok(url)
}

/// What `fetch_page` returns: the page's links (or its failure) and, for a
/// post page, its card.
#[derive(Debug, Serialize)]
pub struct PageReply {
    /// The links of the page, or why there are none.
    page: FetchedPage,
    /// The post's card; `None` for a paste, a failure or a page with no body.
    card: Option<PostCard>,
}

/// Fetches one FitGirl post or paste and returns its links and card. A
/// failure is part of the result (never an `Err`), so the dialog can show it
/// on that page's row.
#[tauri::command]
pub async fn fetch_page(state: State<'_, AppState>, url: String) -> Result<PageReply, AppError> {
    Ok(page_reply(&state.pages, url).await)
}

/// The work of `fetch_page`: checks the address, then fetches it.
async fn page_reply(pages: &PageFetcher, url: String) -> PageReply {
    let fetched: Result<PageImport, String> = match checked_page_url(&url) {
        Ok(checked) => pages
            .fetch(&checked)
            .await
            .map_err(|error| error.to_string()),
        Err(message) => Err(message),
    };
    match fetched {
        Ok(import) => PageReply {
            page: FetchedPage {
                url,
                result: Ok(import.links),
            },
            card: import.card,
        },
        Err(message) => PageReply {
            page: FetchedPage {
                url,
                result: Err(message),
            },
            card: None,
        },
    }
}

/// The highest search page the app asks for (the fetcher refuses more).
const MAX_BROWSE_PAGE: u32 = 500;

/// The highest top-list page number (ten games a page, 200 at most).
const MAX_LIST_PAGE: u32 = 20;

/// Checks a post address before any request: a URL on a trusted page host
/// that names a post, not a paste or the home page. The message never
/// repeats the address.
fn checked_post_url(text: &str) -> Result<Url, AppError> {
    let url: Url = Url::parse(text.trim())
        .map_err(|_| AppError::new("invalid_url", "That is not a web address."))?;
    if check_page_trusted(&url).is_err() || page_kind(&url) != Some(PageKind::Post) {
        return Err(AppError::new("invalid_url", "That is not a FitGirl post."));
    }
    Ok(url)
}

/// Checks a search page number: 1 to 500.
fn checked_page_number(page: u32) -> Result<u32, AppError> {
    if (1..=MAX_BROWSE_PAGE).contains(&page) {
        Ok(page)
    } else {
        Err(AppError::new("invalid_page", "That page does not exist."))
    }
}

/// Checks a top-list page number: 1 to 20.
fn checked_list_page(page: u32) -> Result<u32, AppError> {
    if (1..=MAX_LIST_PAGE).contains(&page) {
        Ok(page)
    } else {
        Err(AppError::new("invalid_page", "That page does not exist."))
    }
}

/// Checks a picture address is a URL. Whether a post named it is for the
/// fetcher to decide. The message never repeats the address.
fn checked_image_url(text: &str) -> Result<Url, AppError> {
    Url::parse(text.trim()).map_err(|_| AppError::new("invalid_url", "That is not a web address."))
}

/// One page of the site's search, or of the latest posts when `query` is empty.
#[tauri::command]
pub async fn browse_search(
    state: State<'_, AppState>,
    query: String,
    page: u32,
) -> Result<SearchPage, AppError> {
    let page: u32 = checked_page_number(page)?;
    Ok(state.pages.search(&query, page).await?)
}

/// One page of a top list, ranked.
#[tauri::command]
pub async fn browse_list(
    state: State<'_, AppState>,
    list: TopList,
    page: u32,
) -> Result<ListPage, AppError> {
    let page: u32 = checked_list_page(page)?;
    Ok(state.pages.top_list(list, page).await?)
}

/// One FitGirl post, read for browsing.
#[tauri::command]
pub async fn browse_post(state: State<'_, AppState>, url: String) -> Result<PostDetail, AppError> {
    let checked: Url = checked_post_url(&url)?;
    Ok(state.pages.post(&checked).await?)
}

/// A picture a post named, as a `data:` URL.
#[tauri::command]
pub async fn browse_image(state: State<'_, AppState>, url: String) -> Result<String, AppError> {
    let checked: Url = checked_image_url(&url)?;
    Ok(state.pages.image(&checked).await?.data_url)
}

/// The suggested folder for a new game: the download root plus the suggested name.
fn suggested_folder(root: Option<PathBuf>, name: Option<&str>) -> Option<PathBuf> {
    Some(root?.join(name?))
}

/// Checks the input of `add_game`: returns the trimmed name and the parsed links.
fn validate_new_game(
    name: &str,
    folder: &Path,
    links: &[String],
) -> Result<(String, Vec<ParsedLink>), AppError> {
    let name: &str = name.trim();
    if name.is_empty() {
        return Err(AppError::new("invalid_name", "The game needs a name."));
    }
    if !folder.is_absolute() {
        return Err(AppError::new(
            "invalid_folder",
            "The folder must be a full path.",
        ));
    }
    let parsed: Vec<ParsedLink> = links
        .iter()
        .map(|raw| parse_link(raw))
        .collect::<Result<_, _>>()?;
    Ok((name.to_string(), parsed))
}

/// Longest page URL the app will store, in characters.
const MAX_PAGE_URL_LEN: usize = 2_048;

/// Checks the batch origin. A text file name is cut to its last path part,
/// trimmed and capped at 255 chars; an empty result is refused. A page URL
/// must be a trusted FitGirl page and at most 2,048 chars; the refusal never
/// repeats the URL.
fn clean_origin(origin: Origin) -> Result<Origin, AppError> {
    match origin {
        Origin::Pasted => Ok(origin),
        Origin::TextFile { name } => clean_text_file_origin(&name),
        Origin::Page { url } => clean_page_origin(url),
        // A game with links is never a local one: those come in through
        // `QueueHandle::add_local_game`.
        Origin::Local => Err(AppError::new(
            "invalid_origin",
            "A downloaded game cannot have a local origin.",
        )),
    }
}

fn clean_text_file_origin(name: &str) -> Result<Origin, AppError> {
    let file_name: &str = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if file_name.is_empty() {
        return Err(AppError::new(
            "invalid_origin",
            "The text file name is empty.",
        ));
    }
    Ok(Origin::TextFile {
        name: file_name.chars().take(255).collect(),
    })
}

fn clean_page_origin(url: Url) -> Result<Origin, AppError> {
    if check_page_trusted(&url).is_err() || url.as_str().chars().count() > MAX_PAGE_URL_LEN {
        return Err(AppError::new(
            "invalid_origin",
            "The page address is not a FitGirl page.",
        ));
    }
    Ok(Origin::Page { url })
}

/// Adds a game and starts it. If `scheduled`, the game is switched to the
/// download window before the start, so the first start already knows. If
/// the start fails the game stays added, paused.
#[tauri::command]
pub async fn add_game(
    state: State<'_, AppState>,
    name: String,
    folder: PathBuf,
    links: Vec<String>,
    origin: Origin,
    scheduled: bool,
    left_out: Vec<String>,
) -> Result<GameId, AppError> {
    let (name, links) = validate_new_game(&name, &folder, &links)?;
    let origin: Origin = clean_origin(origin)?;
    let left_out: Vec<ParsedLink> = left_out
        .iter()
        .map(|raw| parse_link(raw))
        .collect::<Result<_, _>>()?;
    let id: GameId = state
        .queue
        .add_game(name, folder, links, origin, left_out)
        .await?;
    if scheduled {
        state.queue.set_game_scheduled(id, true).await?;
    }
    // The cover is a nicety: a game that cannot be found again just has none.
    // It is requested before the start so a failed start does not skip it.
    if let Ok(game) = find_game(&state, id).await {
        request_page_cover(&state, &game);
    }
    state.queue.start(Target::Game(id)).await?;
    Ok(id)
}

/// Switches a game's "only download in the schedule window" on or off.
#[tauri::command]
pub async fn set_game_scheduled(
    state: State<'_, AppState>,
    game_id: GameId,
    scheduled: bool,
) -> Result<(), AppError> {
    Ok(state.queue.set_game_scheduled(game_id, scheduled).await?)
}

/// Unpacks a finished game. The password is handed to the queue and is
/// never logged or stored.
#[tauri::command]
pub async fn extract(
    state: State<'_, AppState>,
    game_id: GameId,
    password: Option<String>,
) -> Result<(), AppError> {
    Ok(state.queue.extract(game_id, password).await?)
}

/// Stops a running extraction.
#[tauri::command]
pub async fn cancel_extract(state: State<'_, AppState>, game_id: GameId) -> Result<(), AppError> {
    Ok(state.queue.cancel_extract(game_id).await?)
}

/// Switches a game's "delete the archives after unpacking" on or off.
#[tauri::command]
pub async fn set_game_delete_archives(
    state: State<'_, AppState>,
    game_id: GameId,
    delete_archives: bool,
) -> Result<(), AppError> {
    Ok(state
        .queue
        .set_game_delete_archives(game_id, delete_archives)
        .await?)
}

/// Chooses when a game's archives are deleted (only used while its delete switch is on).
#[tauri::command]
pub async fn set_game_delete_mode(
    state: State<'_, AppState>,
    game_id: GameId,
    mode: DeleteMode,
) -> Result<(), AppError> {
    Ok(state.queue.set_game_delete_mode(game_id, mode).await?)
}

/// Resumes paused files (and retries failed ones for a game or all).
#[tauri::command]
pub async fn start(state: State<'_, AppState>, target: Target) -> Result<(), AppError> {
    Ok(state.queue.start(target).await?)
}

/// Pauses files.
#[tauri::command]
pub async fn pause(state: State<'_, AppState>, target: Target) -> Result<(), AppError> {
    Ok(state.queue.pause(target).await?)
}

/// Retries failed files.
#[tauri::command]
pub async fn retry(state: State<'_, AppState>, target: Target) -> Result<(), AppError> {
    Ok(state.queue.retry(target).await?)
}

/// Starts files over from byte 0.
#[tauri::command]
pub async fn redownload(state: State<'_, AppState>, target: Target) -> Result<(), AppError> {
    Ok(state.queue.redownload(target).await?)
}

/// Removes files or games, optionally deleting their bytes from disk.
#[tauri::command]
pub async fn remove(
    state: State<'_, AppState>,
    target: Target,
    delete_files: bool,
) -> Result<(), AppError> {
    Ok(state.queue.remove(target, delete_files).await?)
}

/// Applies one action to a list of files or games in a single queue message.
#[tauri::command]
pub async fn bulk_action(
    state: State<'_, AppState>,
    action: BulkAction,
    selection: Selection,
) -> Result<(), AppError> {
    Ok(state.queue.bulk(action, selection).await?)
}

/// Gives a file a new link. The link is checked first, with the usual rules.
#[tauri::command]
pub async fn replace_link(
    state: State<'_, AppState>,
    file_id: FileId,
    link: String,
) -> Result<(), AppError> {
    let link: ParsedLink = parse_link(&link)?;
    Ok(state.queue.replace_link(file_id, link).await?)
}

/// Adds links to an existing game, then starts only the new files (never the
/// whole game: that would resume files the user paused on purpose).
#[tauri::command]
pub async fn add_links(
    state: State<'_, AppState>,
    game_id: GameId,
    links: Vec<String>,
) -> Result<AddedLinks, AppError> {
    let parsed: Vec<ParsedLink> = links
        .iter()
        .map(|raw| parse_link(raw))
        .collect::<Result<_, _>>()?;
    add_links_and_start(&state.queue, game_id, parsed).await
}

/// Appends the links to the game, then starts exactly the files that were added.
async fn add_links_and_start(
    queue: &QueueHandle,
    game_id: GameId,
    links: Vec<ParsedLink>,
) -> Result<AddedLinks, AppError> {
    let added: AddedLinks = queue.add_links(game_id, links).await?;
    if !added.added.is_empty() {
        queue
            .bulk(BulkAction::Start, Selection::Files(added.added.clone()))
            .await?;
    }
    Ok(added)
}

/// Edits a game's files in one step (add links, remove files, leave links out),
/// then starts only the files that were added. Nothing changes if a link is
/// refused.
#[tauri::command]
pub async fn edit_files(
    state: State<'_, AppState>,
    game_id: GameId,
    add: Vec<String>,
    remove: Vec<FileId>,
    left_out: Vec<String>,
) -> Result<EditedFiles, AppError> {
    edit_files_from_text(&state.queue, game_id, &add, remove, &left_out).await
}

/// Checks every link, then edits and starts. A bad link stops here, before
/// anything is sent to the queue.
async fn edit_files_from_text(
    queue: &QueueHandle,
    game_id: GameId,
    add: &[String],
    remove: Vec<FileId>,
    left_out: &[String],
) -> Result<EditedFiles, AppError> {
    let add: Vec<ParsedLink> = add
        .iter()
        .map(|raw| parse_link(raw))
        .collect::<Result<_, _>>()?;
    let left_out: Vec<ParsedLink> = left_out
        .iter()
        .map(|raw| parse_link(raw))
        .collect::<Result<_, _>>()?;
    edit_files_and_start(queue, game_id, add, remove, left_out).await
}

/// Applies the edit, then starts exactly the files that were added. Paused
/// files that stay are never started; in a scheduled game the normal start
/// path leaves the new files waiting for the window.
async fn edit_files_and_start(
    queue: &QueueHandle,
    game_id: GameId,
    add: Vec<ParsedLink>,
    remove: Vec<FileId>,
    left_out: Vec<ParsedLink>,
) -> Result<EditedFiles, AppError> {
    let edited: EditedFiles = queue.edit_files(game_id, add, remove, left_out).await?;
    if !edited.added.is_empty() {
        queue
            .bulk(BulkAction::Start, Selection::Files(edited.added.clone()))
            .await?;
    }
    Ok(edited)
}

/// The settings in force right now.
#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<Settings, AppError> {
    Ok(state.settings.get())
}

/// Checks the paths in new settings: a chosen folder or browser must be a full path.
fn validate_settings(settings: &Settings) -> Result<(), AppError> {
    if settings
        .download_root
        .as_deref()
        .is_some_and(|p| !p.is_absolute())
    {
        return Err(AppError::new(
            "invalid_setting",
            "The download folder must be a full path.",
        ));
    }
    if settings
        .browser_path
        .as_deref()
        .is_some_and(|p| !p.is_absolute())
    {
        return Err(AppError::new(
            "invalid_setting",
            "The browser path must be a full path.",
        ));
    }
    for (path, what) in [
        (settings.wine_prefix.as_deref(), "The Wine folder"),
        (settings.proton_path.as_deref(), "The Proton folder"),
    ] {
        if path.is_some_and(|p| !p.is_absolute()) {
            return Err(AppError::new(
                "invalid_setting",
                format!("{what} must be a full path."),
            ));
        }
    }
    Ok(())
}

/// Saves and applies settings; returns what is now in force (clamped).
#[tauri::command]
pub async fn set_settings(
    state: State<'_, AppState>,
    settings: Settings,
) -> Result<Settings, AppError> {
    validate_settings(&settings)?;
    state.settings.set(settings).await
}

/// Opens a game's folder in the file manager, creating it if needed. A game
/// added from disk opens the library's install folder (the one the user can
/// change) and never creates anything: its files are not ours to write.
#[tauri::command]
pub async fn open_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    game_id: GameId,
) -> Result<(), AppError> {
    let game: GameView = find_game(&state, game_id)
        .await
        .map_err(|_| AppError::new("game_not_found", "That game is no longer in the queue."))?;
    let local: bool = matches!(game.origin, Some(Origin::Local));
    let mut folder: PathBuf = game.folder;
    if local {
        let install: Option<PathBuf> = state
            .library
            .snapshot()
            .await?
            .into_iter()
            .find(|view| view.game == game_id)
            .and_then(|view| view.install_folder);
        if let Some(install) = install {
            folder = install;
        }
    }
    let open_failed = |error: &dyn std::fmt::Display| {
        tracing::warn!(%error, "could not open the game folder");
        AppError::new(
            "open_failed",
            format!("The folder could not be opened: {error}."),
        )
    };

    if !local {
        let to_create: PathBuf = folder.clone();
        tauri::async_runtime::spawn_blocking(move || std::fs::create_dir_all(to_create))
            .await
            .map_err(|error| open_failed(&error))?
            .map_err(|error| open_failed(&error))?;
    }
    // The opener API takes a string, so a path that is not valid UTF-8 is
    // refused rather than silently changed.
    let path: &str = folder
        .to_str()
        .ok_or_else(|| open_failed(&"the folder path is not valid UTF-8"))?;
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|error| open_failed(&error))
}

/// Brings the browser window on-screen so the user can click the check.
#[tauri::command]
pub async fn show_browser(state: State<'_, AppState>) -> Result<(), AppError> {
    state.window.show();
    Ok(())
}

/// The update state: what was found, the download progress, or why it failed.
#[tauri::command]
pub async fn update_status(state: State<'_, AppState>) -> Result<UpdateView, String> {
    state.updater.status().await
}

/// Starts downloading the update that was found. Refused when there is none,
/// when one is already downloading, or when this install cannot update itself.
#[tauri::command]
pub async fn download_update(state: State<'_, AppState>) -> Result<(), String> {
    state.updater.download().await
}

/// Closes the app cleanly, installs the downloaded update and starts it again.
#[tauri::command]
pub async fn install_update(state: State<'_, AppState>) -> Result<(), String> {
    state.updater.install().await
}

/// Opens the releases page in the browser, for an install that cannot update
/// itself. The address is fixed here; the webview never names one.
#[tauri::command]
pub async fn open_release_page(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(RELEASE_PAGE, None::<&str>)
        .map_err(|error| {
            tracing::warn!(%error, "could not open the release page");
            format!("The download page could not be opened: {error}.")
        })
}

/// The game with `id` as the queue holds it, or `unknown_game`.
async fn find_game(state: &AppState, id: GameId) -> Result<GameView, AppError> {
    let queue: QueueSnapshot = state.queue.snapshot().await?;
    queue
        .games
        .into_iter()
        .find(|game| game.id == id)
        .ok_or_else(|| AppError::new("unknown_game", "That game is no longer in the queue."))
}

/// Checks that the game's files are unpacked: a check or a setup needs them.
fn require_extracted(game: &GameView) -> Result<(), AppError> {
    if matches!(game.extraction, Extraction::Done { .. }) {
        Ok(())
    } else {
        Err(AppError::new(
            "not_extracted",
            "Unpack the game's files first.",
        ))
    }
}

/// Checks a path the page picked: it must be a full path.
fn require_full_path(path: &Path) -> Result<(), AppError> {
    if path.is_absolute() {
        Ok(())
    } else {
        Err(AppError::new(
            "invalid_path",
            "The path must be a full path.",
        ))
    }
}

/// A copy of every game's library state.
#[tauri::command]
pub async fn library_snapshot(state: State<'_, AppState>) -> Result<Vec<LibraryView>, AppError> {
    let views: Vec<LibraryView> = state.library.snapshot().await?;
    request_page_covers(&state, &views).await;
    Ok(views)
}

/// Asks, in the background, for the page cover of every game that has no
/// cover and was added from a FitGirl page, whether or not the library has
/// looked at it yet. A game is tried once per run, and the fetch never runs
/// on the library actor.
async fn request_page_covers(state: &AppState, views: &[LibraryView]) {
    let Ok(queue) = state.queue.snapshot().await else {
        return;
    };
    for game in queue.games {
        let has_cover: bool = views
            .iter()
            .any(|view: &LibraryView| view.game == game.id && view.has_cover);
        if !has_cover {
            request_page_cover(state, &game);
        }
    }
}

/// Starts the page-cover fetch for `game` when it came from a FitGirl page.
fn request_page_cover(state: &AppState, game: &GameView) {
    if let Some(Origin::Page { url }) = &game.origin {
        state
            .page_covers
            .request(&state.pages, &state.library, game.id, url.clone());
    }
}

/// Looks at the game's folder for a repack, executables and a cover. Starts nothing.
#[tauri::command]
pub async fn library_probe(state: State<'_, AppState>, game_id: GameId) -> Result<(), AppError> {
    let game: GameView = find_game(&state, game_id).await?;
    request_page_cover(&state, &game);
    Ok(state.library.probe(game_id, game.folder, game.name).await?)
}

/// Starts the checksum check of an unpacked game.
#[tauri::command]
pub async fn library_verify(state: State<'_, AppState>, game_id: GameId) -> Result<(), AppError> {
    let game: GameView = find_game(&state, game_id).await?;
    require_extracted(&game)?;
    Ok(state.library.verify(game_id, game.folder).await?)
}

/// Stops a running checksum check.
#[tauri::command]
pub async fn library_cancel_verify(
    state: State<'_, AppState>,
    game_id: GameId,
) -> Result<(), AppError> {
    find_game(&state, game_id).await?;
    Ok(state.library.cancel_verify(game_id).await?)
}

/// Treats a failed or missing check as good enough to install.
#[tauri::command]
pub async fn library_install_anyway(
    state: State<'_, AppState>,
    game_id: GameId,
) -> Result<(), AppError> {
    find_game(&state, game_id).await?;
    Ok(state.library.install_anyway(game_id).await?)
}

/// Runs the repack's `setup.exe` (through Wine or Proton on Linux).
#[tauri::command]
pub async fn library_launch_setup(
    state: State<'_, AppState>,
    game_id: GameId,
) -> Result<(), AppError> {
    let game: GameView = find_game(&state, game_id).await?;
    require_extracted(&game)?;
    Ok(state
        .library
        .launch_setup(game_id, game.folder, game.name)
        .await?)
}

/// The user says the game is installed.
#[tauri::command]
pub async fn library_mark_installed(
    state: State<'_, AppState>,
    game_id: GameId,
) -> Result<(), AppError> {
    find_game(&state, game_id).await?;
    Ok(state.library.mark_installed(game_id).await?)
}

/// Sets the folder the game was installed into.
#[tauri::command]
pub async fn library_set_install_folder(
    state: State<'_, AppState>,
    game_id: GameId,
    folder: PathBuf,
) -> Result<(), AppError> {
    require_full_path(&folder)?;
    let game: GameView = find_game(&state, game_id).await?;
    Ok(state
        .library
        .set_install_folder(game_id, folder, game.name)
        .await?)
}

/// Sets the program that starts the game.
#[tauri::command]
pub async fn library_set_executable(
    state: State<'_, AppState>,
    game_id: GameId,
    path: PathBuf,
) -> Result<(), AppError> {
    require_full_path(&path)?;
    find_game(&state, game_id).await?;
    Ok(state.library.set_executable(game_id, path).await?)
}

/// Goes back to the program the app detected.
#[tauri::command]
pub async fn library_clear_executable(
    state: State<'_, AppState>,
    game_id: GameId,
) -> Result<(), AppError> {
    let game: GameView = find_game(&state, game_id).await?;
    Ok(state.library.clear_executable(game_id, game.name).await?)
}

/// Starts the game and counts its play time.
#[tauri::command]
pub async fn library_play(state: State<'_, AppState>, game_id: GameId) -> Result<(), AppError> {
    find_game(&state, game_id).await?;
    Ok(state.library.play(game_id).await?)
}

/// Saves how the game is started: runner, own prefix, arguments and environment.
#[tauri::command]
pub async fn library_set_launch(
    state: State<'_, AppState>,
    game_id: GameId,
    launch: LaunchSettings,
) -> Result<(), AppError> {
    find_game(&state, game_id).await?;
    Ok(state.library.set_launch(game_id, launch).await?)
}

/// The runners found on this computer.
#[tauri::command]
pub async fn library_runners(state: State<'_, AppState>) -> Result<RunnerReport, AppError> {
    Ok(state.library.runners().await?)
}

/// Uses the picked image as the game's cover.
#[tauri::command]
pub async fn library_set_cover(
    state: State<'_, AppState>,
    game_id: GameId,
    path: PathBuf,
) -> Result<(), AppError> {
    require_full_path(&path)?;
    find_game(&state, game_id).await?;
    Ok(state.library.set_cover(game_id, path).await?)
}

/// Removes the game's cover.
#[tauri::command]
pub async fn library_clear_cover(
    state: State<'_, AppState>,
    game_id: GameId,
) -> Result<(), AppError> {
    find_game(&state, game_id).await?;
    Ok(state.library.clear_cover(game_id).await?)
}

/// The game's cover as a data URL, or `None` when it has none.
#[tauri::command]
pub async fn library_cover(
    state: State<'_, AppState>,
    game_id: GameId,
) -> Result<Option<String>, AppError> {
    find_game(&state, game_id).await?;
    Ok(state.library.cover(game_id).await?)
}

/// One game the user wants in My games: it is already on disk.
#[derive(Debug, Clone, Deserialize)]
pub struct LocalGameInput {
    /// The name to show.
    pub name: String,
    /// The game's folder.
    pub folder: PathBuf,
    /// The program that starts it, inside `folder`.
    pub exe: PathBuf,
}

/// What adding one [`LocalGameInput`] came to: the new game, or why not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AddLocalResult {
    /// The name as given.
    pub name: String,
    /// The new game; `None` when it could not be added.
    pub game_id: Option<GameId>,
    /// Why it could not be added, as a sentence for the user.
    pub error: Option<String>,
}

/// Checks one item of `add_local_games`: a name, a full folder path and a full exe path.
fn validate_local_game(input: &LocalGameInput) -> Result<String, AppError> {
    let name: &str = input.name.trim();
    if name.is_empty() {
        return Err(AppError::new("invalid_name", "The game needs a name."));
    }
    require_full_path(&input.folder)?;
    require_full_path(&input.exe)?;
    Ok(name.to_string())
}

/// Adds one existing game: a queue game with no files, then the library's
/// adoption. If the adoption fails the queue game is taken out again; the
/// removal only forgets it and never touches the folder.
async fn add_local_game_with(
    queue: &QueueHandle,
    library: &LibraryHandle,
    input: &LocalGameInput,
) -> Result<GameId, AppError> {
    let name: String = validate_local_game(input)?;
    // The queue refuses a folder another game's download uses; the library
    // knows the install folders too.
    let installs: Vec<PathBuf> = library
        .snapshot()
        .await?
        .into_iter()
        .filter_map(|view| view.install_folder)
        .collect();
    if overlaps_any(&input.folder, &installs) {
        return Err(AppError::new(
            "folder_in_use",
            "Another game already uses this folder.",
        ));
    }
    let id: GameId = queue
        .add_local_game(name.clone(), input.folder.clone())
        .await?;
    if let Err(error) = library
        .adopt_local(id, name, input.folder.clone(), input.exe.clone())
        .await
    {
        if let Err(undo) = queue.remove(Target::Game(id), false).await {
            tracing::warn!(%undo, "could not take back a local game that failed to adopt");
        }
        return Err(error.into());
    }
    Ok(id)
}

/// The work of `add_local_games`: every item is tried, in order, and each
/// reports its own result.
async fn add_local_games_with(
    queue: &QueueHandle,
    library: &LibraryHandle,
    games: Vec<LocalGameInput>,
) -> Vec<AddLocalResult> {
    let mut results: Vec<AddLocalResult> = Vec::with_capacity(games.len());
    for input in games {
        let outcome: Result<GameId, AppError> = add_local_game_with(queue, library, &input).await;
        results.push(match outcome {
            Ok(id) => AddLocalResult {
                name: input.name,
                game_id: Some(id),
                error: None,
            },
            Err(error) => {
                tracing::info!(kind = error.kind, "a local game was not added");
                AddLocalResult {
                    name: input.name,
                    game_id: None,
                    error: Some(error.message),
                }
            }
        });
    }
    results
}

/// Adds games that are already installed to My games. One call for one or
/// many; one item failing never stops the others.
#[tauri::command]
pub async fn add_local_games(
    state: State<'_, AppState>,
    games: Vec<LocalGameInput>,
) -> Result<Vec<AddLocalResult>, AppError> {
    Ok(add_local_games_with(&state.queue, &state.library, games).await)
}

/// A game found by `scan_folder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanCandidate {
    /// The folder's name, cleaned.
    pub name: String,
    /// The game's folder.
    pub folder: PathBuf,
    /// Likely programs to start, best first.
    pub exes: Vec<PathBuf>,
    /// A game in My games already uses this folder.
    pub known: bool,
}

/// The canonical form of `path`, or `path` itself when it cannot be resolved.
fn canonical_or_same(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Whether `folder` equals, contains or sits inside one of `used` (compared as
/// canonical paths).
fn overlaps_any(folder: &Path, used: &[PathBuf]) -> bool {
    let wanted: PathBuf = canonical_or_same(folder);
    used.iter().any(|other| {
        let other: PathBuf = canonical_or_same(other);
        other.starts_with(&wanted) || wanted.starts_with(&other)
    })
}

/// Every folder a game of My games uses: the queue's game folders and the
/// library's install folders.
async fn used_folders(
    queue: &QueueHandle,
    library: &fitgal_core::library::LibraryHandle,
) -> Result<Vec<PathBuf>, AppError> {
    let mut folders: Vec<PathBuf> = queue
        .snapshot()
        .await?
        .games
        .into_iter()
        .map(|game| game.folder)
        .collect();
    folders.extend(
        library
            .snapshot()
            .await?
            .into_iter()
            .filter_map(|view| view.install_folder),
    );
    Ok(folders)
}

/// The install folders of every game in `library` except `game`'s own.
fn used_folders_except(game: GameId, library: &[LibraryView]) -> Vec<PathBuf> {
    library
        .iter()
        .filter(|view| view.game != game)
        .filter_map(|view| view.install_folder.clone())
        .collect()
}

/// Whether `to` equals, contains or sits inside the install folder of a game
/// other than `game`. The queue checks the other games' download folders.
fn overlaps_library(to: &Path, game: GameId, library: &[LibraryView]) -> bool {
    overlaps_any(to, &used_folders_except(game, library))
}

/// Moves a game's folder into `parent` (the folder keeps its name). It
/// returns once the move has started; the end arrives as a `MoveFinished` or
/// `MoveFailed` queue event. The library is told first, so the game cannot
/// be checked, set up or played meanwhile.
#[tauri::command]
pub async fn move_game_folder(
    state: State<'_, AppState>,
    game_id: GameId,
    parent: PathBuf,
) -> Result<(), AppError> {
    require_full_path(&parent)?;
    let game: GameView = find_game(&state, game_id).await?;
    let Some(to) = relocate::target_for(&game.folder, &parent) else {
        return Err(AppError::new(
            "invalid_path",
            "This game's folder has no name to keep, so it cannot be moved.",
        ));
    };
    if game.moving.is_some() {
        // Its own move holds the library; lifting that hold below would be wrong.
        return Err(LibraryError::Moving.into());
    }
    let library: Vec<LibraryView> = state.library.snapshot().await?;
    if overlaps_library(&to, game_id, &library) {
        return Err(QueueError::Move(MoveError::FolderInUse).into());
    }
    state.library.set_moving(game_id, true).await?;
    if let Err(error) = state.queue.move_game(game_id, parent).await {
        if let Err(library_error) = state.library.set_moving(game_id, false).await {
            tracing::warn!(error = %library_error, "could not lift the move hold in the library");
        }
        return Err(error.into());
    }
    Ok(())
}

/// Cancels the game's running move. The end arrives as a `MoveFailed` event.
#[tauri::command]
pub async fn cancel_move(state: State<'_, AppState>, game_id: GameId) -> Result<(), AppError> {
    Ok(state.queue.cancel_move(game_id).await?)
}

/// Scans `root` for games and marks the ones whose folder overlaps one of
/// `game_folders` (equal, containing or inside). Reads the disk.
fn scan_with_known(root: &Path, game_folders: &[PathBuf]) -> Vec<ScanCandidate> {
    discover::scan_folder(root)
        .into_iter()
        .map(|candidate| ScanCandidate {
            known: overlaps_any(&candidate.folder, game_folders),
            name: candidate.name,
            folder: candidate.folder,
            exes: candidate.exes,
        })
        .collect()
}

/// Finds the games in a folder, offline. A candidate whose folder overlaps
/// one a game in My games uses is flagged `known`.
#[tauri::command]
pub async fn scan_folder(
    state: State<'_, AppState>,
    path: PathBuf,
) -> Result<Vec<ScanCandidate>, AppError> {
    require_full_path(&path)?;
    let game_folders: Vec<PathBuf> = used_folders(&state.queue, &state.library).await?;
    run_blocking(move || scan_with_known(&path, &game_folders)).await
}

/// The game folder an `.exe` belongs to and that folder's ranked programs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FolderForExe {
    /// The folder's name, cleaned.
    pub name: String,
    /// The game's folder.
    pub folder: PathBuf,
    /// Likely programs to start; the picked one first.
    pub exes: Vec<PathBuf>,
    /// A game in My games already uses this folder, or one next to it.
    pub known: bool,
}

/// The folder of a picked `.exe` (walking up out of `bin`-like folders), its
/// name, and its ranked programs with the picked one first. `used` are the
/// folders games already have. Reads the disk.
fn folder_for_exe(exe: &Path, used: &[PathBuf]) -> Result<FolderForExe, AppError> {
    require_full_path(exe)?;
    if exe.is_dir() {
        return Err(AppError::new("invalid_path", "Pick a program file."));
    }
    if !exe.is_file() {
        return Err(AppError::new(
            "invalid_path",
            "That program does not exist.",
        ));
    }
    let folder: PathBuf = discover::game_folder_for_exe(exe);
    let name: String = discover::clean_name(
        &folder
            .file_name()
            .map(|part| part.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    let picked: PathBuf = canonical_or_same(exe);
    let mut exes: Vec<PathBuf> = vec![exe.to_path_buf()];
    exes.extend(
        rank_executables(&folder, &name)
            .into_iter()
            .filter(|other| canonical_or_same(other) != picked),
    );
    let known: bool = overlaps_any(&folder, used);
    Ok(FolderForExe {
        name,
        folder,
        exes,
        known,
    })
}

/// The game folder of a single picked `.exe`, for the "Choose .exe" path.
#[tauri::command]
pub async fn game_folder_for_exe(
    state: State<'_, AppState>,
    exe: PathBuf,
) -> Result<FolderForExe, AppError> {
    let used: Vec<PathBuf> = used_folders(&state.queue, &state.library).await?;
    run_blocking(move || folder_for_exe(&exe, &used)).await?
}

/// What a path is on disk, for telling a dropped folder from a dropped file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    /// A folder (a symlink to one counts).
    Dir,
    /// Anything else that exists.
    File,
    /// Nothing there, or it cannot be read.
    Missing,
}

/// The kind of each path, in order. Follows symlinks. Reads the disk.
fn kinds_of(paths: &[PathBuf]) -> Vec<PathKind> {
    paths
        .iter()
        .map(|path| match std::fs::metadata(path) {
            Ok(meta) if meta.is_dir() => PathKind::Dir,
            Ok(_) => PathKind::File,
            Err(_) => PathKind::Missing,
        })
        .collect()
}

/// Tells what each path is, so a drop handler can tell folders from files.
#[tauri::command]
pub async fn path_kinds(paths: Vec<PathBuf>) -> Result<Vec<PathKind>, AppError> {
    run_blocking(move || kinds_of(&paths)).await
}

/// Runs blocking disk work off the async runtime.
async fn run_blocking<T, F>(work: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| {
            tracing::warn!(%error, "a disk task did not finish");
            AppError::new("task_failed", "The folder could not be read.")
        })
}

/// What `steam_lookup` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SteamResult {
    /// Steam's app id.
    pub app_id: u32,
    /// Steam's title for the game.
    pub title: String,
    /// Steam's launch program, when it exists inside the game's folder.
    pub exe: Option<PathBuf>,
}

/// Joins a Steam match with the launch program that exists inside `folder`.
fn steam_result(found: SteamMatch, folder: &Path) -> SteamResult {
    SteamResult {
        exe: steam::resolve_launch(folder, &found.launch),
        app_id: found.app_id,
        title: found.title,
    }
}

/// Asks Steam which program starts the game. Runs only when the user clicks
/// Look up; `None` when Steam knows no such game.
#[tauri::command]
pub async fn steam_lookup(
    state: State<'_, AppState>,
    name: String,
    folder: PathBuf,
) -> Result<Option<SteamResult>, AppError> {
    require_full_path(&folder)?;
    let name: &str = name.trim();
    if name.is_empty() {
        return Err(AppError::new("invalid_name", "The game needs a name."));
    }
    let Some(found) = state.steam.lookup(name).await? else {
        return Ok(None);
    };
    run_blocking(move || steam_result(found, &folder))
        .await
        .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A library entry for `game` installed in `folder`.
    fn installed(game: GameId, folder: &str) -> LibraryView {
        LibraryView {
            game,
            install: fitgal_core::library::Install::Installed,
            install_folder: Some(PathBuf::from(folder)),
            executable: None,
            executable_chosen: false,
            has_cover: false,
            play_seconds: 0,
            last_played: None,
            playing: false,
            repack: None,
            candidates: Vec::new(),
            last_error: None,
            launch: Default::default(),
        }
    }

    #[test]
    fn used_folders_except_drops_own_install_folder() {
        let (mine, other) = (GameId::new(), GameId::new());
        let library = vec![
            installed(mine, "/games/mine"),
            installed(other, "/games/other"),
        ];

        assert_eq!(
            used_folders_except(mine, &library),
            vec![PathBuf::from("/games/other")]
        );
    }

    #[test]
    fn move_refused_when_target_overlaps_a_library_install_folder() {
        let (mine, other) = (GameId::new(), GameId::new());
        let library = vec![
            installed(mine, "/games/mine"),
            installed(other, "/games/other"),
        ];

        assert!(overlaps_library(Path::new("/games/other"), mine, &library));
        assert!(overlaps_library(
            Path::new("/games/other/inner"),
            mine,
            &library
        ));
        assert!(overlaps_library(Path::new("/games"), mine, &library));
        assert!(!overlaps_library(Path::new("/games/mine"), mine, &library));
        assert!(!overlaps_library(Path::new("/elsewhere/x"), mine, &library));
    }

    #[test]
    fn empty_name_relative_folder_and_bad_link_are_refused() {
        let good_link: Vec<String> = vec!["https://fuckingfast.co/abc#a.rar".to_string()];
        let folder: &Path = Path::new("/games/one");

        let empty_name = validate_new_game("   ", folder, &good_link).unwrap_err();
        let relative = validate_new_game("Game", Path::new("games/one"), &good_link).unwrap_err();
        let bad_link =
            validate_new_game("Game", folder, &["https://fuckingfast.com/a#x".to_string()])
                .unwrap_err();

        assert_eq!(empty_name.kind, "invalid_name");
        assert_eq!(relative.kind, "invalid_folder");
        assert_eq!(bad_link.kind, "invalid_link");
    }

    #[test]
    fn a_text_file_origin_keeps_only_the_file_name() {
        for path in [r"C:\Users\x\tlou.txt", "/tmp/a/tlou.txt"] {
            let origin = Origin::TextFile {
                name: path.to_string(),
            };

            assert_eq!(
                clean_origin(origin).unwrap(),
                Origin::TextFile {
                    name: "tlou.txt".to_string()
                }
            );
        }
    }

    #[test]
    fn a_blank_text_file_name_is_refused() {
        let origin = Origin::TextFile {
            name: "   ".to_string(),
        };

        assert_eq!(clean_origin(origin).unwrap_err().kind, "invalid_origin");
    }

    /// A browser whose resolve never finishes, so a started file stays `Resolving`.
    struct HangingBrowser;

    impl fitgal_core::resolve::LinkResolver for HangingBrowser {
        async fn resolve(
            &mut self,
            _link: &ParsedLink,
        ) -> Result<fitgal_core::resolve::Resolved, fitgal_core::error::ResolveError> {
            std::future::pending().await
        }
    }

    struct HangingLauncher;

    impl fitgal_core::resolve::BrowserLauncher for HangingLauncher {
        type Browser = HangingBrowser;

        async fn launch(
            &self,
            _options: fitgal_core::resolve::ChromeOptions,
        ) -> Result<HangingBrowser, fitgal_core::error::ResolveError> {
            Ok(HangingBrowser)
        }

        fn is_alive(&self, _browser: &HangingBrowser) -> bool {
            true
        }

        async fn close(
            &self,
            _browser: HangingBrowser,
        ) -> Result<(), fitgal_core::error::ResolveError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn add_links_starts_only_the_added_file_and_leaves_a_paused_one_paused() {
        use fitgal_core::download::{ReqwestFetcher, RetryPolicy};
        use fitgal_core::queue::worker::spawn_resolver_worker;
        use fitgal_core::queue::{FileStatus, QueueConfig, spawn_queue};
        use fitgal_core::resolve::LazyResolver;

        let dir = tempfile::TempDir::new().unwrap();
        let (_sender, receiver) = tokio::sync::watch::channel(Settings::default());
        let resolver =
            LazyResolver::with_launcher(HangingLauncher, receiver, dir.path().to_path_buf());
        let (events, worker_events) = tokio::sync::mpsc::unbounded_channel();
        let (client, _worker) = spawn_resolver_worker(resolver, events);
        let queue = spawn_queue(QueueConfig {
            state_dir: dir.path().to_path_buf(),
            max_concurrent: 3,
            fetcher: ReqwestFetcher::new().unwrap(),
            retry: RetryPolicy::default(),
            resolver: client,
            worker_events,
            save_counter: None,
            schedule: fitgal_core::window::Schedule::default(),
            clock: std::sync::Arc::new(fitgal_core::window::SystemClock),
            extractor: std::sync::Arc::new(fitgal_core::extract::ToolExtractor::new()),
            auto_extract: false,
            extract_target: fitgal_core::extract::ExtractTarget::Subfolder,
        })
        .await
        .unwrap();
        let first = parse_link("https://fuckingfast.co/abc#a.rar").unwrap();
        let game = queue
            .add_game(
                "Game".to_string(),
                dir.path().join("game"),
                vec![first],
                Origin::Pasted,
                Vec::new(),
            )
            .await
            .unwrap();
        let second = parse_link("https://fuckingfast.co/def#b.rar").unwrap();

        let added = add_links_and_start(&queue, game, vec![second])
            .await
            .unwrap();

        assert_eq!(added.added.len(), 1);
        let snapshot = queue.snapshot().await.unwrap();
        let files = &snapshot.games[0].files;
        assert_eq!(files.len(), 2);
        for file in files {
            if file.id == added.added[0] {
                assert_ne!(file.status, FileStatus::Paused, "the new file started");
            } else {
                assert_eq!(
                    file.status,
                    FileStatus::Paused,
                    "the old file stayed paused"
                );
            }
        }
    }

    /// A queue whose resolver never answers, with one game of two paused files
    /// (`a.rar`, `b.rar`). Keep the returned directory alive for the test.
    async fn queue_with_two_paused_files(
        schedule: fitgal_core::window::Schedule,
    ) -> (
        tempfile::TempDir,
        QueueHandle,
        GameId,
        Vec<fitgal_core::queue::FileId>,
    ) {
        use fitgal_core::download::{ReqwestFetcher, RetryPolicy};
        use fitgal_core::queue::worker::spawn_resolver_worker;
        use fitgal_core::queue::{QueueConfig, spawn_queue};
        use fitgal_core::resolve::LazyResolver;

        let dir = tempfile::TempDir::new().unwrap();
        let (_sender, receiver) = tokio::sync::watch::channel(Settings::default());
        let resolver =
            LazyResolver::with_launcher(HangingLauncher, receiver, dir.path().to_path_buf());
        let (events, worker_events) = tokio::sync::mpsc::unbounded_channel();
        let (client, _worker) = spawn_resolver_worker(resolver, events);
        let queue = spawn_queue(QueueConfig {
            state_dir: dir.path().to_path_buf(),
            max_concurrent: 3,
            fetcher: ReqwestFetcher::new().unwrap(),
            retry: RetryPolicy::default(),
            resolver: client,
            worker_events,
            save_counter: None,
            schedule,
            clock: std::sync::Arc::new(fitgal_core::window::SystemClock),
            extractor: std::sync::Arc::new(fitgal_core::extract::ToolExtractor::new()),
            auto_extract: false,
            extract_target: fitgal_core::extract::ExtractTarget::Subfolder,
        })
        .await
        .unwrap();
        let links = vec![
            parse_link("https://fuckingfast.co/abc#a.rar").unwrap(),
            parse_link("https://fuckingfast.co/def#b.rar").unwrap(),
        ];
        let game = queue
            .add_game(
                "Game".to_string(),
                dir.path().join("game"),
                links,
                Origin::Pasted,
                Vec::new(),
            )
            .await
            .unwrap();
        let snapshot = queue.snapshot().await.unwrap();
        let ids = snapshot.games[0].files.iter().map(|f| f.id).collect();
        (dir, queue, game, ids)
    }

    #[tokio::test]
    async fn edit_files_starts_only_the_added_file_and_removes_the_other() {
        use fitgal_core::queue::FileStatus;

        let (_dir, queue, game, ids) = queue_with_two_paused_files(Default::default()).await;
        let snapshot = queue.snapshot().await.unwrap();
        let name_of = |id| {
            snapshot.games[0]
                .files
                .iter()
                .find(|f| f.id == id)
                .unwrap()
                .filename
                .clone()
        };
        let (a, b) = (ids[0], ids[1]);
        assert_eq!(name_of(a), "a.rar");
        let added = parse_link("https://fuckingfast.co/ghi#c.rar").unwrap();

        let edited = edit_files_and_start(&queue, game, vec![added], vec![a], Vec::new())
            .await
            .unwrap();

        assert_eq!(edited.added.len(), 1);
        assert_eq!(edited.removed, 1);
        let snapshot = queue.snapshot().await.unwrap();
        let files = &snapshot.games[0].files;
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|f| f.id != a), "a.rar is gone");
        for file in files {
            if file.id == b {
                assert_eq!(file.status, FileStatus::Paused, "b.rar stayed paused");
            } else {
                assert_eq!(file.id, edited.added[0]);
                assert_ne!(file.status, FileStatus::Paused, "c.rar started");
            }
        }
    }

    #[tokio::test]
    async fn edit_files_in_a_scheduled_game_leaves_the_added_file_waiting_for_the_window() {
        use fitgal_core::queue::FileStatus;

        // Enabled, but no day opens a window: it is closed all week.
        let closed = fitgal_core::window::Schedule {
            enabled: true,
            days: [false; 7],
            ..Default::default()
        };
        let (_dir, queue, game, _ids) = queue_with_two_paused_files(closed).await;
        queue.set_game_scheduled(game, true).await.unwrap();
        let added = parse_link("https://fuckingfast.co/ghi#c.rar").unwrap();

        let edited = edit_files_and_start(&queue, game, vec![added], Vec::new(), Vec::new())
            .await
            .unwrap();

        let snapshot = queue.snapshot().await.unwrap();
        let new_file = snapshot.games[0]
            .files
            .iter()
            .find(|f| f.id == edited.added[0])
            .unwrap();
        assert_eq!(new_file.status, FileStatus::WaitingForSchedule);
    }

    #[tokio::test]
    async fn edit_files_with_a_bad_link_changes_nothing() {
        let (_dir, queue, game, ids) = queue_with_two_paused_files(Default::default()).await;

        let result = edit_files_from_text(
            &queue,
            game,
            &["https://example.com/x#c.rar".to_string()],
            Vec::new(),
            &[],
        )
        .await;

        assert!(result.is_err(), "a foreign link is refused");
        let snapshot = queue.snapshot().await.unwrap();
        let now: Vec<_> = snapshot.games[0].files.iter().map(|f| f.id).collect();
        assert_eq!(now, ids);
    }

    #[test]
    fn clean_origin_refuses_untrusted_http_and_long_page_urls() {
        let page = |text: &str| Origin::Page {
            url: url::Url::parse(text).unwrap(),
        };
        let trusted = page("https://fitgirl-repacks.site/some-game/");
        let long = page(&format!(
            "https://fitgirl-repacks.site/{}",
            "a".repeat(2_049 - "https://fitgirl-repacks.site/".len())
        ));

        assert_eq!(clean_origin(trusted.clone()).unwrap(), trusted);
        for refused in [
            page("http://fitgirl-repacks.site/x/"),
            page("https://evil.example/x/"),
            page("https://fuckingfast.co/abc#a.rar"),
            long,
        ] {
            assert_eq!(clean_origin(refused).unwrap_err().kind, "invalid_origin");
        }
    }

    #[test]
    fn clean_origin_accepts_a_page_url_of_exactly_2048_chars() {
        let prefix = "https://fitgirl-repacks.site/";
        let url =
            url::Url::parse(&format!("{prefix}{}", "a".repeat(2_048 - prefix.len()))).unwrap();
        assert_eq!(url.as_str().chars().count(), 2_048);
        let origin = Origin::Page { url };

        assert_eq!(clean_origin(origin.clone()).unwrap(), origin);
    }

    #[test]
    fn a_long_text_file_name_is_cut_to_255_chars() {
        let origin = Origin::TextFile {
            name: "é".repeat(300),
        };

        let Origin::TextFile { name } = clean_origin(origin).unwrap() else {
            panic!("expected a text file origin");
        };

        assert_eq!(name.chars().count(), 255);
    }

    #[test]
    fn a_valid_game_is_trimmed_and_parsed() {
        let links: Vec<String> = vec!["https://fuckingfast.co/abc#a.rar".to_string()];

        let (name, parsed) =
            validate_new_game("  Game  ", Path::new("/games/one"), &links).unwrap();

        assert_eq!(name, "Game");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].file_id(), "abc");
    }

    #[test]
    fn suggested_folder_joins_root_and_name() {
        let root = Some(PathBuf::from("/dl/FitGal-DL"));

        assert_eq!(
            suggested_folder(root.clone(), Some("Elden Ring")),
            Some(PathBuf::from("/dl/FitGal-DL/Elden Ring"))
        );
        assert_eq!(suggested_folder(root, None), None);
        assert_eq!(suggested_folder(None, Some("Elden Ring")), None);
    }

    #[test]
    fn fetch_page_refuses_an_untrusted_url_without_a_request() {
        for refused in [
            "not a url",
            "http://fitgirl-repacks.site/some-game/",
            "https://evil.example/some-game/",
            "https://fuckingfast.co/abc#a.rar",
            "https://fitgirl-repacks.site/",
            "https://paste.fitgirl-repacks.site/?nothex#key",
        ] {
            let message: String = checked_page_url(refused).unwrap_err();

            assert!(!message.contains("some-game"), "{message}");
            assert!(!message.contains("key"), "{message}");
        }
        assert!(checked_page_url("https://fitgirl-repacks.site/some-game/").is_ok());
        assert!(
            checked_page_url("https://paste.fitgirl-repacks.site/?0123456789abcdef#key").is_ok()
        );
    }

    #[tokio::test]
    async fn fetch_page_gives_a_refused_address_as_a_failed_page_with_no_card() {
        let pages: PageFetcher = PageFetcher::new().unwrap();

        let reply: PageReply = page_reply(&pages, "https://evil.example/some-game/".into()).await;

        assert_eq!(reply.page.url, "https://evil.example/some-game/");
        assert_eq!(
            reply.page.result,
            Err("That is not a FitGirl page.".to_string())
        );
        assert!(reply.card.is_none());
    }

    #[test]
    fn browse_post_refuses_an_untrusted_host_http_and_a_paste() {
        for refused in [
            "not a url",
            "http://fitgirl-repacks.site/some-game/",
            "https://evil.example/some-game/",
            "https://fitgirl-repacks.site/",
            "https://paste.fitgirl-repacks.site/?0123456789abcdef#key",
        ] {
            let error: AppError = checked_post_url(refused).unwrap_err();

            assert_eq!(error.kind, "invalid_url");
            assert!(!error.message.contains("some-game"), "{}", error.message);
            assert!(!error.message.contains("key"), "{}", error.message);
        }
        assert!(checked_post_url(" https://fitgirl-repacks.site/some-game/ ").is_ok());
    }

    #[test]
    fn browse_search_refuses_page_zero_and_501() {
        assert_eq!(checked_page_number(0).unwrap_err().kind, "invalid_page");
        assert_eq!(checked_page_number(501).unwrap_err().kind, "invalid_page");
        assert_eq!(checked_page_number(1), Ok(1));
        assert_eq!(checked_page_number(500), Ok(500));
    }

    #[test]
    fn browse_list_refuses_page_zero_and_21() {
        assert_eq!(checked_list_page(0).unwrap_err().kind, "invalid_page");
        assert_eq!(checked_list_page(21).unwrap_err().kind, "invalid_page");
        assert_eq!(checked_list_page(1), Ok(1));
        assert_eq!(checked_list_page(20), Ok(20));
    }

    #[test]
    fn browse_image_refuses_a_non_url() {
        let error: AppError = checked_image_url("not a url").unwrap_err();

        assert_eq!(error.kind, "invalid_url");
        assert!(!error.message.contains("not a url"));
        assert!(checked_image_url("https://cdn.example/a.png").is_ok());
    }

    #[test]
    fn parse_result_suggests_the_first_groups_folder() {
        let group = |name: &str| BatchGroup {
            release: None,
            origin_url: None,
            links: Vec::new(),
            files: Vec::new(),
            suggested_name: Some(name.to_string()),
        };
        let batch = ParsedBatch {
            rows: Vec::new(),
            suggested_name: Some("ignored".to_string()),
            groups: vec![group("Elden Ring"), group("Other")],
        };

        let result: ParseResult = build_parse_result(batch, Some(PathBuf::from("/dl")));

        assert_eq!(
            result.suggested_folder,
            Some(PathBuf::from("/dl/Elden Ring"))
        );
    }

    #[test]
    fn relative_settings_paths_are_refused() {
        let relative_root = Settings {
            download_root: Some(PathBuf::from("games")),
            ..Settings::default()
        };
        let relative_browser = Settings {
            browser_path: Some(PathBuf::from("chromium")),
            ..Settings::default()
        };
        let absolute = Settings {
            download_root: Some(PathBuf::from("/dl")),
            browser_path: Some(PathBuf::from("/usr/bin/chromium")),
            ..Settings::default()
        };

        assert_eq!(
            validate_settings(&relative_root).unwrap_err().kind,
            "invalid_setting"
        );
        assert_eq!(
            validate_settings(&relative_browser).unwrap_err().kind,
            "invalid_setting"
        );
        assert!(validate_settings(&absolute).is_ok());
        assert!(validate_settings(&Settings::default()).is_ok());
    }

    fn game_with(extraction: Extraction) -> GameView {
        GameView {
            id: GameId::new(),
            name: "Game".to_string(),
            folder: PathBuf::from("/games/one"),
            created_at: 0,
            status: fitgal_core::queue::state::GameStatus::Done,
            bytes_done: 0,
            bytes_total: None,
            files: Vec::new(),
            file_groups: Vec::new(),
            origin: None,
            release: None,
            scheduled: false,
            extraction,
            delete_archives: false,
            delete_mode: DeleteMode::default(),
            moving: None,
            left_out: Vec::new(),
            left_out_groups: Vec::new(),
        }
    }

    #[test]
    fn only_an_unpacked_game_can_be_checked_or_set_up() {
        let done = Extraction::Done {
            archives_removed: true,
        };

        assert!(require_extracted(&game_with(done)).is_ok());
        for extraction in [
            Extraction::NotStarted,
            Extraction::Extracting { percent: 50 },
            Extraction::Interrupted,
        ] {
            let error = require_extracted(&game_with(extraction)).unwrap_err();

            assert_eq!(error.kind, "not_extracted");
        }
    }

    #[test]
    fn a_picked_library_path_must_be_a_full_path() {
        assert!(require_full_path(Path::new("/games/one")).is_ok());
        assert_eq!(
            require_full_path(Path::new("games/one")).unwrap_err().kind,
            "invalid_path"
        );
    }

    #[test]
    fn relative_wine_and_proton_folders_are_refused() {
        let relative_prefix = Settings {
            wine_prefix: Some(PathBuf::from("pfx")),
            ..Settings::default()
        };
        let relative_proton = Settings {
            proton_path: Some(PathBuf::from("proton")),
            ..Settings::default()
        };
        let absolute = Settings {
            wine_prefix: Some(PathBuf::from("/pfx")),
            proton_path: Some(PathBuf::from("/proton")),
            ..Settings::default()
        };

        for refused in [relative_prefix, relative_proton] {
            assert_eq!(
                validate_settings(&refused).unwrap_err().kind,
                "invalid_setting"
            );
        }
        assert!(validate_settings(&absolute).is_ok());
    }

    /// A queue and a library over one temp data folder, with no download work.
    async fn local_rig() -> (
        tempfile::TempDir,
        QueueHandle,
        fitgal_core::library::LibraryHandle,
    ) {
        use fitgal_core::download::{ReqwestFetcher, RetryPolicy};
        use fitgal_core::queue::worker::spawn_resolver_worker;
        use fitgal_core::queue::{QueueConfig, spawn_queue};
        use fitgal_core::resolve::LazyResolver;

        let dir = tempfile::TempDir::new().unwrap();
        let (_sender, receiver) = tokio::sync::watch::channel(Settings::default());
        let resolver =
            LazyResolver::with_launcher(HangingLauncher, receiver, dir.path().to_path_buf());
        let (events, worker_events) = tokio::sync::mpsc::unbounded_channel();
        let (client, _worker) = spawn_resolver_worker(resolver, events);
        let queue = spawn_queue(QueueConfig {
            state_dir: dir.path().to_path_buf(),
            max_concurrent: 3,
            fetcher: ReqwestFetcher::new().unwrap(),
            retry: RetryPolicy::default(),
            resolver: client,
            worker_events,
            save_counter: None,
            schedule: fitgal_core::window::Schedule::default(),
            clock: std::sync::Arc::new(fitgal_core::window::SystemClock),
            extractor: std::sync::Arc::new(fitgal_core::extract::ToolExtractor::new()),
            auto_extract: false,
            extract_target: fitgal_core::extract::ExtractTarget::Subfolder,
        })
        .await
        .unwrap();
        let options = crate::settings::library_options(&Settings::default());
        let library =
            fitgal_core::library::spawn_library(crate::setup::library_config(dir.path(), options))
                .await
                .unwrap();
        (dir, queue, library)
    }

    /// `<root>/<name>/<name>.exe`; returns the folder and the exe.
    fn fake_game(root: &Path, name: &str) -> (PathBuf, PathBuf) {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let exe = folder.join(format!("{name}.exe"));
        std::fs::write(&exe, b"MZ").unwrap();
        (folder, exe)
    }

    #[tokio::test]
    async fn adding_a_local_game_adopts_it() {
        let (dir, queue, library) = local_rig().await;
        let (folder, exe) = fake_game(&dir.path().join("games"), "Elden Ring");

        let results = add_local_games_with(
            &queue,
            &library,
            vec![LocalGameInput {
                name: " Elden Ring ".to_string(),
                folder: folder.clone(),
                exe: exe.clone(),
            }],
        )
        .await;

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].error, None);
        let id = results[0].game_id.expect("a game id");
        let games = queue.snapshot().await.unwrap().games;
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "Elden Ring");
        assert_eq!(games[0].origin, Some(Origin::Local));
        let views = library.snapshot().await.unwrap();
        let view = views.iter().find(|view| view.game == id).unwrap();
        assert_eq!(view.install, fitgal_core::library::Install::Installed);
        assert_eq!(view.executable, Some(exe));
        assert!(view.executable_chosen);
    }

    #[tokio::test]
    async fn a_failed_adopt_leaves_no_game() {
        let (dir, queue, library) = local_rig().await;
        let games_root = dir.path().join("games");
        let (folder, _exe) = fake_game(&games_root, "Bad");
        let (_other, outside) = fake_game(&games_root, "Elsewhere");
        let (good_folder, good_exe) = fake_game(&games_root, "Good");

        let results = add_local_games_with(
            &queue,
            &library,
            vec![
                LocalGameInput {
                    name: "Bad".to_string(),
                    folder: folder.clone(),
                    exe: outside,
                },
                LocalGameInput {
                    name: "Good".to_string(),
                    folder: good_folder,
                    exe: good_exe,
                },
            ],
        )
        .await;

        assert_eq!(results[0].game_id, None);
        assert!(results[0].error.is_some());
        assert!(results[1].game_id.is_some(), "one failure stops no one");
        let games = queue.snapshot().await.unwrap().games;
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "Good");
        assert!(folder.is_dir(), "the folder is never touched");
    }

    #[tokio::test]
    async fn a_folder_already_in_my_games_is_reported_for_that_item_only() {
        let (dir, queue, library) = local_rig().await;
        let (folder, exe) = fake_game(&dir.path().join("games"), "Same");
        let item = |name: &str| LocalGameInput {
            name: name.to_string(),
            folder: folder.clone(),
            exe: exe.clone(),
        };

        let results = add_local_games_with(&queue, &library, vec![item("One"), item("Two")]).await;

        assert!(results[0].game_id.is_some());
        assert_eq!(results[1].game_id, None);
        assert_eq!(
            results[1].error.as_deref(),
            Some("Another game already uses this folder.")
        );
    }

    #[test]
    fn scan_marks_known_folders() {
        let dir = tempfile::TempDir::new().unwrap();
        let (known, _) = fake_game(dir.path(), "Known Game");
        let (_fresh, _) = fake_game(dir.path(), "Fresh Game");

        let found = scan_with_known(dir.path(), std::slice::from_ref(&known));

        let flags: Vec<(&str, bool)> = found
            .iter()
            .map(|candidate| (candidate.name.as_str(), candidate.known))
            .collect();
        assert_eq!(flags, vec![("Fresh Game", false), ("Known Game", true)]);
        assert_eq!(found[1].folder, known);
        assert!(!found[1].exes.is_empty());
    }

    #[test]
    fn a_folder_inside_or_around_a_used_one_is_known() {
        let dir = tempfile::TempDir::new().unwrap();
        let (outer, _) = fake_game(dir.path(), "Outer");
        let inner = outer.join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        let (other, _) = fake_game(dir.path(), "Other");

        assert!(overlaps_any(&outer, std::slice::from_ref(&outer)));
        assert!(overlaps_any(&inner, std::slice::from_ref(&outer)));
        assert!(overlaps_any(&outer, std::slice::from_ref(&inner)));
        assert!(!overlaps_any(&other, std::slice::from_ref(&outer)));
        assert!(!overlaps_any(&dir.path().join("Out"), &[outer]));
    }

    #[tokio::test]
    async fn a_library_install_folder_counts_as_used() {
        let (dir, queue, library) = local_rig().await;
        let games = dir.path().join("games");
        let (folder, exe) = fake_game(&games, "Installed");
        let nested = folder.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let nested_exe = nested.join("n.exe");
        std::fs::write(&nested_exe, b"MZ").unwrap();
        library
            .adopt_local(GameId::new(), "Installed".to_string(), folder.clone(), exe)
            .await
            .unwrap();

        let used = used_folders(&queue, &library).await.unwrap();
        let results = add_local_games_with(
            &queue,
            &library,
            vec![LocalGameInput {
                name: "Nested".to_string(),
                folder: nested,
                exe: nested_exe,
            }],
        )
        .await;

        assert_eq!(used, vec![folder]);
        assert_eq!(results[0].game_id, None);
        assert_eq!(
            results[0].error.as_deref(),
            Some("Another game already uses this folder.")
        );
    }

    #[test]
    fn a_picked_exe_leads_its_folders_ranked_list() {
        let dir = tempfile::TempDir::new().unwrap();
        let (folder, exe) = fake_game(dir.path(), "Some Game");
        let tool = folder.join("tool.exe");
        std::fs::write(&tool, b"MZ").unwrap();

        let found = folder_for_exe(&tool, &[]).unwrap();

        assert_eq!(found.name, "Some Game");
        assert_eq!(found.folder, folder);
        assert_eq!(found.exes.first(), Some(&tool));
        assert!(found.exes.contains(&exe));
        assert_eq!(found.exes.iter().filter(|path| **path == tool).count(), 1);
        assert!(!found.known);
    }

    #[test]
    fn a_picked_exe_of_a_used_folder_is_known() {
        let dir = tempfile::TempDir::new().unwrap();
        let (folder, exe) = fake_game(dir.path(), "Owned");

        let found = folder_for_exe(&exe, &[folder]).unwrap();

        assert!(found.known);
    }

    #[test]
    fn a_picked_exe_must_be_a_full_path_to_a_file() {
        let dir = tempfile::TempDir::new().unwrap();

        assert_eq!(
            folder_for_exe(Path::new("game.exe"), &[]).unwrap_err().kind,
            "invalid_path"
        );
        assert_eq!(
            folder_for_exe(&dir.path().join("missing.exe"), &[])
                .unwrap_err()
                .kind,
            "invalid_path"
        );
        let error = folder_for_exe(dir.path(), &[]).unwrap_err();
        assert_eq!(error.kind, "invalid_path");
        assert_eq!(error.message, "Pick a program file.");
    }

    #[test]
    fn path_kinds_tell_folders_from_files() {
        let dir = tempfile::TempDir::new().unwrap();
        let dotted = dir.path().join("Game v1.2.3");
        std::fs::create_dir_all(&dotted).unwrap();
        let bare = dir.path().join("LICENSE");
        std::fs::write(&bare, b"x").unwrap();
        let missing = dir.path().join("nothing.here");

        let kinds = kinds_of(&[dotted, bare, missing]);

        assert_eq!(kinds, [PathKind::Dir, PathKind::File, PathKind::Missing]);
        assert_eq!(
            serde_json::to_string(&kinds).unwrap(),
            r#"["dir","file","missing"]"#
        );
    }

    #[test]
    fn a_local_origin_is_refused_for_a_game_with_links() {
        assert_eq!(
            clean_origin(Origin::Local).unwrap_err().kind,
            "invalid_origin"
        );
    }

    #[test]
    fn a_steam_launch_path_is_kept_only_when_it_exists_in_the_folder() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join("bin/x64")).unwrap();
        std::fs::write(dir.path().join("bin/x64/Game.exe"), b"MZ").unwrap();
        let found = fitgal_core::steam::SteamMatch {
            app_id: 7,
            title: "Game".to_string(),
            launch: vec!["bin/x64/Game.exe".to_string()],
        };

        let hit = steam_result(found.clone(), dir.path());
        let empty = tempfile::TempDir::new().unwrap();
        let miss = steam_result(found, empty.path());

        assert_eq!(hit.app_id, 7);
        assert_eq!(hit.title, "Game");
        assert_eq!(hit.exe, Some(dir.path().join("bin/x64/Game.exe")));
        assert_eq!(miss.exe, None);
    }
}
