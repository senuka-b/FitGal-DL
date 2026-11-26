//! Cover images: finding one next to a game, copying a picked one into the
//! app's covers folder, and serving it to the webview as a data URL.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

/// Image file extensions accepted for a game cover (lowercase, no dot).
pub const COVER_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp"];
const COVER_STEMS: &[&str] = &["cover", "folder", "poster", "boxart"];
const MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;

/// Why a cover could not be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoverError {
    /// The file's extension is not an allowed image type.
    #[error("That file is not a supported image (png, jpg, webp, gif or bmp).")]
    NotAnImage,
    /// The file is over the size limit.
    #[error("That image is larger than 8 MiB.")]
    TooLarge,
    /// The path is not a regular file.
    #[error("That is not a file.")]
    NotAFile,
    /// Reading or copying failed; carries the system's message.
    #[error("Could not use the cover: {0}")]
    Io(String),
}

impl From<io::Error> for CoverError {
    fn from(e: io::Error) -> Self {
        CoverError::Io(e.to_string())
    }
}

/// The lowercase extension when it is an allowed image type.
fn image_ext(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    COVER_EXTENSIONS.contains(&ext.as_str()).then_some(ext)
}

/// A name that stays inside the covers folder.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\'])
        && Path::new(name).file_name().is_some_and(|n| n == name)
}

/// A file named `cover`, `folder`, `poster` or `boxart` (any case, an image
/// extension) at the root of one of `dirs`; the first directory that has one.
pub fn find_cover(dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in dirs {
        let Ok(read) = fs::read_dir(dir) else {
            continue;
        };
        let mut hits: Vec<PathBuf> = read
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.path())
            .filter(|p| {
                image_ext(p).is_some()
                    && p.file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| COVER_STEMS.contains(&s.to_lowercase().as_str()))
            })
            .collect();
        hits.sort();
        if let Some(first) = hits.into_iter().next() {
            return Some(first);
        }
    }
    None
}

/// Copy `src` to `<covers_dir>/<game>.<ext>`, replacing an older cover of
/// another extension. Returns the stored file name.
pub fn import_cover(src: &Path, covers_dir: &Path, game: &str) -> Result<String, CoverError> {
    if !plain_name(game) {
        return Err(CoverError::Io("invalid game id".into()));
    }
    let ext = image_ext(src).ok_or(CoverError::NotAnImage)?;
    let meta = fs::metadata(src)?;
    if !meta.is_file() {
        return Err(CoverError::NotAFile);
    }
    if meta.len() > MAX_COVER_BYTES {
        return Err(CoverError::TooLarge);
    }
    fs::create_dir_all(covers_dir)?;
    let name = format!("{game}.{ext}");
    let dest = covers_dir.join(&name);
    let same = fs::canonicalize(&dest)
        .ok()
        .zip(fs::canonicalize(src).ok())
        .is_some_and(|(a, b)| a == b);
    if !same {
        fs::copy(src, &dest)?;
    }
    remove_other_extensions(covers_dir, game, &ext);
    Ok(name)
}

/// Write `bytes` (a downloaded picture) to `<covers_dir>/<game>.<ext>`,
/// replacing an older cover of another extension. Returns the stored file name.
pub fn store_cover_bytes(
    bytes: &[u8],
    covers_dir: &Path,
    game: &str,
    ext: &str,
) -> Result<String, CoverError> {
    if !plain_name(game) {
        return Err(CoverError::Io("invalid game id".into()));
    }
    if !COVER_EXTENSIONS.contains(&ext) {
        return Err(CoverError::NotAnImage);
    }
    if bytes.len() as u64 > MAX_COVER_BYTES {
        return Err(CoverError::TooLarge);
    }
    fs::create_dir_all(covers_dir)?;
    let name = format!("{game}.{ext}");
    fs::write(covers_dir.join(&name), bytes)?;
    remove_other_extensions(covers_dir, game, ext);
    Ok(name)
}

/// Drop covers of the same game with another extension.
fn remove_other_extensions(covers_dir: &Path, game: &str, keep: &str) {
    for other in COVER_EXTENSIONS.iter().filter(|e| **e != keep) {
        let _ = fs::remove_file(covers_dir.join(format!("{game}.{other}")));
    }
}

/// Delete a stored cover; a missing file is fine.
pub fn remove_cover(covers_dir: &Path, file_name: &str) -> io::Result<()> {
    if !plain_name(file_name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid cover name",
        ));
    }
    match fs::remove_file(covers_dir.join(file_name)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `data:image/<mime>;base64,...` for a stored cover.
pub fn cover_data_url(covers_dir: &Path, file_name: &str) -> Result<String, CoverError> {
    if !plain_name(file_name) {
        return Err(CoverError::Io("invalid cover name".into()));
    }
    let path = covers_dir.join(file_name);
    let ext = image_ext(&path).ok_or(CoverError::NotAnImage)?;
    let meta = fs::metadata(&path)?;
    if !meta.is_file() {
        return Err(CoverError::NotAFile);
    }
    if meta.len() > MAX_COVER_BYTES {
        return Err(CoverError::TooLarge);
    }
    let bytes = fs::read(&path)?;
    let mime = if ext == "jpg" { "jpeg" } else { ext.as_str() };
    Ok(format!(
        "data:image/{mime};base64,{}",
        STANDARD.encode(bytes)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_by_stem_and_case_ignoring_wrong_extension() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        fs::write(a.path().join("cover.txt"), "x").unwrap();
        fs::write(a.path().join("other.png"), "x").unwrap();
        assert_eq!(find_cover(&[a.path().to_path_buf()]), None);
        fs::write(b.path().join("BoxArt.JPG"), "x").unwrap();
        fs::create_dir(b.path().join("poster.png")).unwrap();
        assert_eq!(
            find_cover(&[a.path().to_path_buf(), b.path().to_path_buf()]),
            Some(b.path().join("BoxArt.JPG"))
        );
    }

    #[test]
    fn import_copies_and_replaces_older_extension() {
        let src = tempfile::tempdir().unwrap();
        let covers = tempfile::tempdir().unwrap();
        let covers_dir = covers.path().join("covers");
        let png = src.path().join("a.PNG");
        let jpg = src.path().join("b.jpg");
        fs::write(&png, "png-bytes").unwrap();
        fs::write(&jpg, "jpg-bytes").unwrap();
        assert_eq!(import_cover(&png, &covers_dir, "g1").unwrap(), "g1.png");
        assert_eq!(import_cover(&jpg, &covers_dir, "g1").unwrap(), "g1.jpg");
        assert!(!covers_dir.join("g1.png").exists());
        assert_eq!(fs::read(covers_dir.join("g1.jpg")).unwrap(), b"jpg-bytes");
        // Re-importing the stored file itself keeps it.
        let stored = covers_dir.join("g1.jpg");
        assert_eq!(import_cover(&stored, &covers_dir, "g1").unwrap(), "g1.jpg");
        assert_eq!(fs::read(&stored).unwrap(), b"jpg-bytes");
    }

    #[test]
    fn import_limits_and_kinds() {
        let d = tempfile::tempdir().unwrap();
        let covers = d.path().join("c");
        let big = d.path().join("big.png");
        let f = fs::File::create(&big).unwrap();
        f.set_len(MAX_COVER_BYTES + 1).unwrap();
        assert_eq!(import_cover(&big, &covers, "g"), Err(CoverError::TooLarge));
        f.set_len(MAX_COVER_BYTES).unwrap();
        assert!(import_cover(&big, &covers, "g").is_ok());
        let dir = d.path().join("dir.png");
        fs::create_dir(&dir).unwrap();
        assert_eq!(import_cover(&dir, &covers, "g"), Err(CoverError::NotAFile));
        let txt = d.path().join("a.txt");
        fs::write(&txt, "x").unwrap();
        assert_eq!(
            import_cover(&txt, &covers, "g"),
            Err(CoverError::NotAnImage)
        );
        assert!(matches!(
            import_cover(&big, &covers, "../x"),
            Err(CoverError::Io(_))
        ));
    }

    #[test]
    fn data_url_round_trips() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("g.png"), [1u8, 2, 3, 250]).unwrap();
        fs::write(d.path().join("h.jpg"), [9u8]).unwrap();
        let url = cover_data_url(d.path(), "g.png").unwrap();
        let b64 = url.strip_prefix("data:image/png;base64,").unwrap();
        assert_eq!(STANDARD.decode(b64).unwrap(), [1, 2, 3, 250]);
        assert!(
            cover_data_url(d.path(), "h.jpg")
                .unwrap()
                .starts_with("data:image/jpeg;base64,")
        );
        assert!(matches!(
            cover_data_url(d.path(), "nope.png"),
            Err(CoverError::Io(_))
        ));
        assert!(cover_data_url(d.path(), "../g.png").is_err());
    }

    #[test]
    fn remove_deletes_and_tolerates_missing() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("g.png"), "x").unwrap();
        remove_cover(d.path(), "g.png").unwrap();
        assert!(!d.path().join("g.png").exists());
        remove_cover(d.path(), "g.png").unwrap();
        assert!(remove_cover(d.path(), "../x.png").is_err());
    }

    #[test]
    fn store_bytes_writes_replaces_and_checks() {
        let d = tempfile::tempdir().unwrap();
        let covers = d.path().join("c");
        assert_eq!(
            store_cover_bytes(b"a", &covers, "g", "png").unwrap(),
            "g.png"
        );
        assert_eq!(
            store_cover_bytes(b"b", &covers, "g", "webp").unwrap(),
            "g.webp"
        );
        assert!(!covers.join("g.png").exists());
        assert_eq!(fs::read(covers.join("g.webp")).unwrap(), b"b");
        assert_eq!(
            store_cover_bytes(b"a", &covers, "g", "exe"),
            Err(CoverError::NotAnImage)
        );
        assert!(store_cover_bytes(b"a", &covers, "../g", "png").is_err());
    }
}
