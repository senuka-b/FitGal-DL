//! The one error type the webview sees.
//!
//! Every command returns `Result<_, AppError>`. The error crosses IPC as
//! `{ "kind": "...", "message": "..." }`: the page switches on `kind` and
//! shows `message`, which is a plain sentence for the user. All conversion
//! from core errors happens here, so no command words an error by itself.

use fitgal_core::error::{LinkError, StoreError};
use fitgal_core::queue::{AddError, QueueError};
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

#[cfg(test)]
mod tests {
    use super::*;
    use fitgal_core::error::{LinkError, StoreError};
    use fitgal_core::queue::{AddError, QueueError};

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
            (QueueError::Stopped, "queue_stopped"),
            (QueueError::SaveFailed, "save_failed"),
        ];
        for (error, kind) in cases {
            assert_eq!(AppError::from(error).kind, kind);
        }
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
