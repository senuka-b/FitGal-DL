//! The one error type the webview sees.
//!
//! Every command returns `Result<_, AppError>`. The error crosses IPC as
//! `{ "kind": "...", "message": "..." }`: the page switches on `kind` and
//! shows `message`, which is a plain sentence for the user. All conversion
//! from core errors happens here, so no command words an error by itself.

use fitgal_core::error::{LinkError, StoreError};
use fitgal_core::import::ImportError;
use fitgal_core::library::LibraryError;
use fitgal_core::queue::{AddError, AddLinksError, EditFilesError, LinkEditError, QueueError};
use fitgal_core::steam::SteamError;
use serde::Serialize;

/// A failure reported to the webview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppError {
    /// A stable snake_case name the page can switch on.
    pub kind: &'static str,
    /// A sentence for the user.
    pub message: String,
}

impl AppError {
    /// An error with the given kind and user-facing message.
    pub fn new(kind: &'static str, message: impl Into<String>) -> AppError {
        AppError {
            kind,
            message: message.into(),
        }
    }
}

impl From<QueueError> for AppError {
    fn from(error: QueueError) -> AppError {
        match error {
            QueueError::Add(AddError::FolderInUse) => {
                AppError::new("folder_in_use", "Another game already uses this folder.")
            }
            QueueError::Add(AddError::DuplicateLink) => AppError::new(
                "duplicate_link",
                "One of these links is already in the queue.",
            ),
            QueueError::Add(AddError::DuplicateFilename) => AppError::new(
                "duplicate_filename",
                "Two of these links would be saved under the same file name.",
            ),
            QueueError::Add(AddError::NoLinks) => {
                AppError::new("no_links", "There are no links to add.")
            }
            QueueError::Add(AddError::LocalOrigin) => AppError::new(
                "invalid_origin",
                "A downloaded game cannot have a local origin.",
            ),
            QueueError::AddLinks(AddLinksError::LocalGame) => AppError::new(
                "local_game",
                "This game was added from disk; it has no downloads.",
            ),
            QueueError::LinkEdit(LinkEditError::NotFound) => {
                AppError::new("file_not_found", "That file is no longer in the queue.")
            }
            QueueError::LinkEdit(LinkEditError::Busy) => {
                AppError::new("file_busy", "Pause the file before replacing its link.")
            }
            QueueError::LinkEdit(LinkEditError::NotReplaceable) => AppError::new(
                "not_replaceable",
                "This file is already downloaded, so its link needs no replacing.",
            ),
            QueueError::LinkEdit(LinkEditError::DuplicateLink) => AppError::new(
                "duplicate_link",
                "One of these links is already in the queue.",
            ),
            QueueError::LinkEdit(LinkEditError::DuplicateFilename) => AppError::new(
                "duplicate_filename",
                "Two of these links would be saved under the same file name.",
            ),
            QueueError::AddLinks(AddLinksError::GameNotFound) => {
                AppError::new("game_not_found", "That game is no longer in the queue.")
            }
            QueueError::AddLinks(AddLinksError::NoLinks) => {
                AppError::new("no_links", "There are no links to add.")
            }
            QueueError::AddLinks(AddLinksError::DuplicateLink) => AppError::new(
                "duplicate_link",
                "One of these links is already in the queue.",
            ),
            QueueError::AddLinks(AddLinksError::DuplicateFilename) => AppError::new(
                "duplicate_filename",
                "Two of these links would be saved under the same file name.",
            ),
            QueueError::AddLinks(AddLinksError::Moving)
            | QueueError::LinkEdit(LinkEditError::Moving) => AppError::new(
                "game_moving",
                "The game's folder is being moved. Try again when the move is over.",
            ),
            QueueError::EditFiles(error) => match error {
                EditFilesError::GameNotFound => {
                    AppError::new("game_not_found", "That game is no longer in the queue.")
                }
                EditFilesError::LocalGame => AppError::new(
                    "local_game",
                    "This game was added from disk; it has no downloads.",
                ),
                EditFilesError::Moving => AppError::new(
                    "game_moving",
                    "The game's folder is being moved. Try again when the move is over.",
                ),
                EditFilesError::FileNotFound => {
                    AppError::new("file_not_found", "That file is no longer in the queue.")
                }
                EditFilesError::NoFilesLeft => AppError::new(
                    "no_files_left",
                    "At least one file must stay. To remove the game, use Remove.",
                ),
                EditFilesError::DuplicateLink => AppError::new(
                    "duplicate_link",
                    "One of these links is already in the queue.",
                ),
                EditFilesError::DuplicateFilename => AppError::new(
                    "duplicate_filename",
                    "Two of these links would be saved under the same file name.",
                ),
            },
            QueueError::Move(error) => AppError::new("move_refused", error.to_string()),
            QueueError::Stopped => {
                AppError::new("queue_stopped", "The download queue has stopped.")
            }
            QueueError::SaveFailed => AppError::new(
                "save_failed",
                "The download list could not be saved to disk.",
            ),
        }
    }
}

impl From<StoreError> for AppError {
    fn from(error: StoreError) -> AppError {
        AppError::new(
            "settings_save_failed",
            format!("The settings could not be saved: {error}."),
        )
    }
}

impl From<LinkError> for AppError {
    fn from(error: LinkError) -> AppError {
        AppError::new(
            "invalid_link",
            format!("This link cannot be used: {error}."),
        )
    }
}

impl From<LibraryError> for AppError {
    fn from(error: LibraryError) -> AppError {
        match error {
            LibraryError::NotInstalled => {
                AppError::new("not_installed", "The game is not installed yet.")
            }
            LibraryError::NoExecutable => {
                AppError::new("no_executable", "No program to start is set for this game.")
            }
            LibraryError::InvalidPath(text) => AppError::new("invalid_path", text),
            LibraryError::NoRunner(text) => AppError::new("no_runner", text),
            LibraryError::Io(text) => {
                AppError::new("library_io", format!("A file could not be used: {text}."))
            }
            LibraryError::UnknownGame => {
                AppError::new("unknown_game", "The library does not know this game.")
            }
            LibraryError::Stopped => AppError::new("library_stopped", "The app is closing."),
            LibraryError::Moving => AppError::new(
                "game_moving",
                "The game's folder is being moved. Try again when the move is over.",
            ),
            LibraryError::Busy => AppError::new(
                "library_busy",
                "The game is being checked, installed or played. Try again when it is done.",
            ),
        }
    }
}

impl From<SteamError> for AppError {
    /// The message is fixed text: the core error may carry a host.
    fn from(error: SteamError) -> AppError {
        let message: &str = match error {
            SteamError::Network => "Steam could not be reached.",
            SteamError::Http(_) | SteamError::TooLarge | SteamError::BadResponse => {
                "Steam's answer could not be used."
            }
            SteamError::Untrusted { .. } | SteamError::Setup => "Steam lookup is not available.",
        };
        AppError::new("steam_failed", message)
    }
}

impl From<ImportError> for AppError {
    /// The message is fixed text: the core error may carry a host, and an
    /// address the user typed is never repeated.
    fn from(error: ImportError) -> AppError {
        let message: &str = match error {
            ImportError::Untrusted { .. } => "That address is not a FitGirl page.",
            ImportError::Network => "FitGirl could not be reached.",
            ImportError::Http(_) => "FitGirl answered with an error.",
            ImportError::TooLarge => "The answer from FitGirl is too large.",
            ImportError::NotFound => "That post or page was not found.",
            ImportError::NotAnImage => "That picture is not a supported image.",
            _ => "FitGirl answered in an unexpected form.",
        };
        AppError::new("browse_failed", message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fitgal_core::error::{LinkError, StoreError};
    use fitgal_core::queue::{
        AddError, AddLinksError, EditFilesError, LinkEditError, MoveError, QueueError,
    };

    #[test]
    fn queue_errors_map_to_their_kinds() {
        let cases: Vec<(QueueError, &str)> = vec![
            (QueueError::Add(AddError::FolderInUse), "folder_in_use"),
            (QueueError::Add(AddError::DuplicateLink), "duplicate_link"),
            (
                QueueError::Add(AddError::DuplicateFilename),
                "duplicate_filename",
            ),
            (QueueError::Add(AddError::NoLinks), "no_links"),
            (QueueError::Add(AddError::LocalOrigin), "invalid_origin"),
            (QueueError::AddLinks(AddLinksError::LocalGame), "local_game"),
            (
                QueueError::LinkEdit(LinkEditError::NotFound),
                "file_not_found",
            ),
            (QueueError::LinkEdit(LinkEditError::Busy), "file_busy"),
            (
                QueueError::LinkEdit(LinkEditError::NotReplaceable),
                "not_replaceable",
            ),
            (
                QueueError::LinkEdit(LinkEditError::DuplicateLink),
                "duplicate_link",
            ),
            (
                QueueError::LinkEdit(LinkEditError::DuplicateFilename),
                "duplicate_filename",
            ),
            (
                QueueError::AddLinks(AddLinksError::GameNotFound),
                "game_not_found",
            ),
            (QueueError::AddLinks(AddLinksError::NoLinks), "no_links"),
            (
                QueueError::AddLinks(AddLinksError::DuplicateLink),
                "duplicate_link",
            ),
            (
                QueueError::AddLinks(AddLinksError::DuplicateFilename),
                "duplicate_filename",
            ),
            (QueueError::Stopped, "queue_stopped"),
            (QueueError::SaveFailed, "save_failed"),
            (QueueError::AddLinks(AddLinksError::Moving), "game_moving"),
            (QueueError::LinkEdit(LinkEditError::Moving), "game_moving"),
        ];
        let refusals: [MoveError; 12] = [
            MoveError::NotFound,
            MoveError::LocalGame,
            MoveError::Busy,
            MoveError::AnotherMove,
            MoveError::NotAbsolute,
            MoveError::SameFolder,
            MoveError::InsideItself,
            MoveError::TargetNotEmpty,
            MoveError::FolderInUse,
            MoveError::NotEnoughSpace,
            MoveError::Unreadable,
            MoveError::FolderMissing,
        ];
        let cases = cases.into_iter().chain(
            refusals
                .into_iter()
                .map(|refusal| (QueueError::Move(refusal), "move_refused")),
        );
        for (error, kind) in cases {
            assert_eq!(AppError::from(error).kind, kind);
        }
    }

    #[test]
    fn link_edit_messages_follow_the_spec() {
        let message = |error: LinkEditError| AppError::from(QueueError::LinkEdit(error)).message;
        assert_eq!(
            message(LinkEditError::Busy),
            "Pause the file before replacing its link."
        );
        assert_eq!(
            message(LinkEditError::DuplicateLink),
            AppError::from(QueueError::Add(AddError::DuplicateLink)).message
        );
        assert_eq!(
            message(LinkEditError::DuplicateFilename),
            AppError::from(QueueError::Add(AddError::DuplicateFilename)).message
        );
    }

    #[test]
    fn link_edit_errors_map_to_their_kinds_and_messages() {
        let mapped = |error: LinkEditError| AppError::from(QueueError::LinkEdit(error));
        assert_eq!(mapped(LinkEditError::NotFound).kind, "file_not_found");
        let busy = mapped(LinkEditError::Busy);
        assert_eq!(busy.kind, "file_busy");
        assert_eq!(busy.message, "Pause the file before replacing its link.");
        assert_eq!(
            mapped(LinkEditError::NotReplaceable).kind,
            "not_replaceable"
        );
        assert_eq!(mapped(LinkEditError::DuplicateLink).kind, "duplicate_link");
        assert_eq!(
            mapped(LinkEditError::DuplicateFilename).kind,
            "duplicate_filename"
        );
    }

    #[test]
    fn add_links_errors_map_to_existing_kinds() {
        let mapped = |error: AddLinksError| AppError::from(QueueError::AddLinks(error));
        assert_eq!(mapped(AddLinksError::GameNotFound).kind, "game_not_found");
        assert_eq!(
            mapped(AddLinksError::NoLinks),
            AppError::from(QueueError::Add(AddError::NoLinks))
        );
        assert_eq!(
            mapped(AddLinksError::DuplicateLink),
            AppError::from(QueueError::Add(AddError::DuplicateLink))
        );
        assert_eq!(
            mapped(AddLinksError::DuplicateFilename),
            AppError::from(QueueError::Add(AddError::DuplicateFilename))
        );
    }

    #[test]
    fn edit_files_errors_map_to_their_kinds() {
        let mapped = |error: EditFilesError| AppError::from(QueueError::EditFiles(error));
        let cases: Vec<(EditFilesError, &str)> = vec![
            (EditFilesError::GameNotFound, "game_not_found"),
            (EditFilesError::LocalGame, "local_game"),
            (EditFilesError::Moving, "game_moving"),
            (EditFilesError::FileNotFound, "file_not_found"),
            (EditFilesError::NoFilesLeft, "no_files_left"),
            (EditFilesError::DuplicateLink, "duplicate_link"),
            (EditFilesError::DuplicateFilename, "duplicate_filename"),
        ];
        for (error, kind) in cases {
            assert_eq!(mapped(error).kind, kind, "{error:?}");
        }
        assert_eq!(
            mapped(EditFilesError::NoFilesLeft).message,
            "At least one file must stay. To remove the game, use Remove."
        );
        // The shared kinds carry the same texts as their AddLinks and LinkEdit arms.
        assert_eq!(
            mapped(EditFilesError::GameNotFound),
            AppError::from(QueueError::AddLinks(AddLinksError::GameNotFound))
        );
        assert_eq!(
            mapped(EditFilesError::LocalGame),
            AppError::from(QueueError::AddLinks(AddLinksError::LocalGame))
        );
        assert_eq!(
            mapped(EditFilesError::Moving),
            AppError::from(QueueError::AddLinks(AddLinksError::Moving))
        );
        assert_eq!(
            mapped(EditFilesError::DuplicateLink),
            AppError::from(QueueError::AddLinks(AddLinksError::DuplicateLink))
        );
        assert_eq!(
            mapped(EditFilesError::DuplicateFilename),
            AppError::from(QueueError::AddLinks(AddLinksError::DuplicateFilename))
        );
        assert_eq!(
            mapped(EditFilesError::FileNotFound),
            AppError::from(QueueError::LinkEdit(LinkEditError::NotFound))
        );
    }

    #[test]
    fn store_and_link_errors_map_to_their_kinds() {
        assert_eq!(
            AppError::from(StoreError::NoAppDataDir).kind,
            "settings_save_failed"
        );
        assert_eq!(AppError::from(LinkError::Empty).kind, "invalid_link");
    }

    #[test]
    fn library_errors_map_to_their_kinds() {
        let cases: Vec<(LibraryError, &str)> = vec![
            (LibraryError::Moving, "game_moving"),
            (LibraryError::Busy, "library_busy"),
            (LibraryError::NotInstalled, "not_installed"),
            (LibraryError::NoExecutable, "no_executable"),
            (LibraryError::InvalidPath("x".into()), "invalid_path"),
            (LibraryError::NoRunner("x".into()), "no_runner"),
            (LibraryError::Io("x".into()), "library_io"),
            (LibraryError::UnknownGame, "unknown_game"),
            (LibraryError::Stopped, "library_stopped"),
        ];
        for (error, kind) in cases {
            assert_eq!(AppError::from(error).kind, kind);
        }
    }

    #[test]
    fn steam_errors_map_to_one_kind_without_the_host() {
        for error in [
            SteamError::Network,
            SteamError::Http(500),
            SteamError::TooLarge,
            SteamError::BadResponse,
            SteamError::Setup,
            SteamError::Untrusted {
                host: "evil.example".to_string(),
            },
        ] {
            let mapped = AppError::from(error);

            assert_eq!(mapped.kind, "steam_failed");
            assert!(!mapped.message.contains("evil"), "{}", mapped.message);
        }
    }

    #[test]
    fn a_path_or_runner_error_keeps_its_own_text() {
        let error = AppError::from(LibraryError::NoRunner("Install Wine.".to_string()));

        assert_eq!(error.message, "Install Wine.");
    }

    #[test]
    fn import_errors_map_to_browse_failed_without_the_host() {
        let error = AppError::from(ImportError::Untrusted {
            host: "evil.example".to_string(),
        });

        assert_eq!(error.kind, "browse_failed");
        assert!(!error.message.contains("evil"));
        assert_eq!(AppError::from(ImportError::Network).kind, "browse_failed");
    }
    #[test]
    fn app_error_serializes_as_kind_and_message() {
        let error = AppError::from(QueueError::Stopped);

        let json = serde_json::to_value(&error).unwrap();

        assert_eq!(
            json,
            serde_json::json!({ "kind": "queue_stopped", "message": error.message })
        );
        assert!(!error.message.is_empty());
    }
}
