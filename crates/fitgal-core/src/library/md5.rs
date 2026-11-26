//! Checking a repack against its own MD5 lists.
//!
//! The lists are the `*.md5` files in the repack's `MD5` folder, in the
//! `md5sum` text format. [`parse_md5_list`] reads one, [`plan_checks`] turns
//! the lists into files to check (refusing any path that leaves the repack),
//! and [`verify`] hashes them, with progress and cancel.
//!
//! A list comes from a download, so it is not trusted: a path is only read when,
//! after removing `.` and `..` lexically, it stays inside the repack root, and
//! [`verify`] checks again that the real file (after symbolic links) is inside.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ::md5::{Digest, Md5};

use super::LibraryError;
use super::layout::Repack;

/// How much of a file is read at a time. Also how often the cancel flag is polled.
const CHUNK_BYTES: usize = 1024 * 1024;

/// A checksum list bigger than this is ignored (a real one is a few hundred KiB at most).
const MAX_LIST_BYTES: u64 = 32 * 1024 * 1024;

/// Files named like this may be left out by the user (see requirements B3).
const OPTIONAL_PREFIX: &str = "fg-optional-";

/// One usable line of a checksum list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Md5Entry {
    /// The 32 hex digits, as written (any case).
    pub hash: String,
    /// The path as written (`\` or `/`), without the `*` marker.
    pub path: String,
}

/// Reads the `md5sum` text format: `<32 hex digits><space><space or *><path>`.
///
/// Blank lines and lines starting with `;` or `#` are skipped. A line that
/// does not match is skipped too (and counted in the log).
pub fn parse_md5_list(text: &str) -> Vec<Md5Entry> {
    let mut entries: Vec<Md5Entry> = Vec::new();
    let mut unreadable: u32 = 0;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line: &str = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        match parse_line(line) {
            Some(entry) => entries.push(entry),
            None => unreadable += 1,
        }
    }
    if unreadable > 0 {
        tracing::debug!(unreadable, "unreadable lines in an MD5 list");
    }
    entries
}

/// One `hash  path` or `hash *path` line.
fn parse_line(line: &str) -> Option<Md5Entry> {
    let hash: &str = line.get(..32)?;
    if !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let rest: &str = line.get(32..)?.strip_prefix(' ')?;
    let path: &str = rest.strip_prefix([' ', '*']).unwrap_or(rest);
    if path.trim().is_empty() {
        return None;
    }
    Some(Md5Entry {
        hash: hash.to_owned(),
        path: path.to_owned(),
    })
}

/// One file to hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// The file, inside `root` (lexically).
    pub path: PathBuf,
    /// The hash the list gives (any case).
    pub expected: String,
    /// True for an `fg-optional-*` file: missing is not a failure.
    pub optional: bool,
    /// The repack root the file must stay inside. [`verify`] compares the
    /// file's real location (after symbolic links) with it before opening.
    pub root: PathBuf,
}

/// Turns the repack's lists into checks.
///
/// Returns the checks and the lines that were refused (the path as written)
/// because they point outside the repack root or are absolute.
///
/// A path is tried relative to the root first, then relative to the `MD5`
/// folder. No `MD5` folder, or no lists in it, gives no checks.
pub fn plan_checks(repack: &Repack) -> Result<(Vec<Check>, Vec<String>), LibraryError> {
    let mut checks: Vec<Check> = Vec::new();
    let mut bad_lines: Vec<String> = Vec::new();
    let Some(md5_dir) = &repack.md5_dir else {
        return Ok((checks, bad_lines));
    };

    for list in list_files(md5_dir)? {
        let Some(text) = read_list(&list)? else {
            continue;
        };
        for entry in parse_md5_list(&text) {
            match locate(&repack.root, md5_dir, &entry.path) {
                Some(path) => checks.push(Check {
                    optional: is_optional(&path),
                    path,
                    expected: entry.hash,
                    root: repack.root.clone(),
                }),
                None => {
                    tracing::warn!("an MD5 list line points outside the repack and was refused");
                    bad_lines.push(entry.path);
                }
            }
        }
    }
    Ok((checks, bad_lines))
}

/// The `*.md5` files of the `MD5` folder (any case), in name order.
fn list_files(md5_dir: &Path) -> Result<Vec<PathBuf>, LibraryError> {
    let read = std::fs::read_dir(md5_dir).map_err(io_error)?;
    let mut lists: Vec<PathBuf> = Vec::new();
    for entry in read {
        let path: PathBuf = entry.map_err(io_error)?.path();
        let is_list: bool = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md5"));
        // `symlink_metadata`: a list that is a symbolic link is never read.
        if is_list && std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_file())
        {
            lists.push(path);
        }
    }
    lists.sort();
    Ok(lists)
}

/// The text of one list. `None` if it is too big to be a real list.
fn read_list(path: &Path) -> Result<Option<String>, LibraryError> {
    let file = std::fs::File::open(path).map_err(io_error)?;
    let mut bytes: Vec<u8> = Vec::new();
    file.take(MAX_LIST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > MAX_LIST_BYTES {
        tracing::warn!("an MD5 list is too big and was ignored");
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

fn io_error(error: std::io::Error) -> LibraryError {
    LibraryError::Io(error.to_string())
}

/// Where a listed path is: relative to the root if that exists, else relative
/// to the `MD5` folder. `None` when neither stays inside the root.
fn locate(root: &Path, md5_dir: &Path, listed: &str) -> Option<PathBuf> {
    let from_root: Option<PathBuf> = resolve_inside(root, root, listed);
    let from_md5: Option<PathBuf> = resolve_inside(root, md5_dir, listed);
    match (from_root, from_md5) {
        (Some(a), Some(b)) => Some(if a.exists() || !b.exists() { a } else { b }),
        (a, b) => a.or(b),
    }
}

/// `listed` (with `\` or `/`) taken relative to `base` (the root or a folder
/// directly inside it), with `.` and `..` removed lexically. `None` if the
/// path is absolute, climbs out of `root`, or names `root` itself.
fn resolve_inside(root: &Path, base: &Path, listed: &str) -> Option<PathBuf> {
    if listed.starts_with(['/', '\\']) || has_drive_letter(listed) {
        return None;
    }
    let mut parts: Vec<std::ffi::OsString> = base
        .strip_prefix(root)
        .ok()?
        .components()
        .map(|part| part.as_os_str().to_owned())
        .collect();
    for part in listed.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name.into()),
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(root.join(parts.iter().collect::<PathBuf>()))
}

/// True for `C:` or `C:\...` at the start of a path.
fn has_drive_letter(path: &str) -> bool {
    let bytes: &[u8] = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// True for a file named `fg-optional-*` (any case).
fn is_optional(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        let name = name.to_string_lossy().to_ascii_lowercase();
        name.starts_with(OPTIONAL_PREFIX)
    })
}

/// Why a file failed its check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckReason {
    /// The file is there but its hash differs.
    Mismatch,
    /// The file is not there.
    Missing,
    /// The file could not be read.
    Unreadable,
    /// The file is really outside the repack (a symbolic link), so it was not read.
    Refused,
}

/// The result of [`verify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyOutcome {
    /// How many files were hashed to the end (matching or not).
    pub checked: u32,
    /// The files that failed, in list order.
    pub bad: Vec<(PathBuf, CheckReason)>,
    /// True if the cancel flag stopped the check; the rest of the result is partial.
    pub cancelled: bool,
}

/// What [`prepare`] found out about one check before any hashing.
enum Prepared {
    /// An optional file that is missing: nothing to do.
    Skip,
    /// Failed without reading it.
    Bad(CheckReason),
    /// Ready to hash: the real path and its size.
    Hash { path: PathBuf, len: u64 },
}

/// Hashes every check. Blocking: run it in `spawn_blocking`.
///
/// `on_progress` gets a percent of the bytes of the existing files, at most
/// once per percent change, and ends with 100 unless cancelled. `cancel` is
/// polled before every read. A file whose real location (after symbolic
/// links) is not inside the check's root is not read.
pub fn verify(
    checks: &[Check],
    on_progress: &mut dyn FnMut(u8),
    cancel: &AtomicBool,
) -> VerifyOutcome {
    let mut outcome = VerifyOutcome {
        checked: 0,
        bad: Vec::new(),
        cancelled: cancel.load(Ordering::Relaxed),
    };
    if outcome.cancelled {
        return outcome;
    }

    let Some(prepared) = prepare_all(checks, cancel) else {
        outcome.cancelled = true;
        return outcome;
    };
    let total: u64 = prepared
        .iter()
        .map(|item| match item {
            Prepared::Hash { len, .. } => *len,
            _ => 0,
        })
        .sum();
    let mut progress = Progress {
        total,
        done: 0,
        last: None,
    };
    let mut buffer: Vec<u8> = vec![0; CHUNK_BYTES];

    for (check, item) in checks.iter().zip(prepared) {
        match item {
            Prepared::Skip => {}
            Prepared::Bad(reason) => outcome.bad.push((check.path.clone(), reason)),
            Prepared::Hash { path, .. } => {
                let hashed: std::io::Result<Option<String>> =
                    hash_file(&path, &mut buffer, cancel, &mut |bytes| {
                        progress.add(bytes, on_progress);
                    });
                match hashed {
                    Ok(None) => {
                        outcome.cancelled = true;
                        return outcome;
                    }
                    Ok(Some(hash)) => {
                        outcome.checked += 1;
                        if !hash.eq_ignore_ascii_case(&check.expected) {
                            outcome
                                .bad
                                .push((check.path.clone(), CheckReason::Mismatch));
                        }
                    }
                    Err(_) => outcome
                        .bad
                        .push((check.path.clone(), CheckReason::Unreadable)),
                }
            }
        }
    }
    progress.report(100, on_progress);
    outcome
}

/// [`prepare`]s every check, polling `cancel` before each one (it touches the
/// disk). `None` if cancelled.
fn prepare_all(checks: &[Check], cancel: &AtomicBool) -> Option<Vec<Prepared>> {
    let mut prepared: Vec<Prepared> = Vec::with_capacity(checks.len());
    for check in checks {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        prepared.push(prepare(check));
    }
    Some(prepared)
}

/// Counts hashed bytes and turns them into percent changes.
struct Progress {
    total: u64,
    done: u64,
    last: Option<u8>,
}

impl Progress {
    fn add(&mut self, bytes: u64, on_progress: &mut dyn FnMut(u8)) {
        self.done += bytes;
        let percent: u64 = (self.done.min(self.total) * 100)
            .checked_div(self.total)
            .unwrap_or(100);
        self.report(u8::try_from(percent).unwrap_or(100), on_progress);
    }

    /// Calls `on_progress` only when the percent differs from the last one reported.
    fn report(&mut self, percent: u8, on_progress: &mut dyn FnMut(u8)) {
        if self.last != Some(percent) {
            self.last = Some(percent);
            on_progress(percent);
        }
    }
}

/// Finds the real file for a check without reading it.
fn prepare(check: &Check) -> Prepared {
    let real: PathBuf = match std::fs::canonicalize(&check.path) {
        Ok(real) => real,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return if check.optional {
                Prepared::Skip
            } else {
                Prepared::Bad(CheckReason::Missing)
            };
        }
        Err(_) => return Prepared::Bad(CheckReason::Unreadable),
    };
    let Ok(real_root) = std::fs::canonicalize(&check.root) else {
        return Prepared::Bad(CheckReason::Unreadable);
    };
    if !real.starts_with(&real_root) {
        return Prepared::Bad(CheckReason::Refused);
    }
    match std::fs::metadata(&real) {
        Ok(meta) if meta.is_file() => Prepared::Hash {
            path: real,
            len: meta.len(),
        },
        _ => Prepared::Bad(CheckReason::Unreadable),
    }
}

/// The MD5 of a file as lowercase hex, read in chunks. `Ok(None)` if cancelled.
fn hash_file(
    path: &Path,
    buffer: &mut [u8],
    cancel: &AtomicBool,
    on_bytes: &mut dyn FnMut(u64),
) -> std::io::Result<Option<String>> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Md5::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let read: usize = match file.read(buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hasher.update(&buffer[..read]);
        on_bytes(read as u64);
    }
    let digest = hasher.finalize();
    Ok(Some(
        digest.iter().map(|byte| format!("{byte:02x}")).collect(),
    ))
}

/// A short sentence for a failed check, naming the first three bad files:
/// "fg-02.bin differs; fg-05.bin is missing; and 4 more".
pub fn failure_message(outcome: &VerifyOutcome) -> String {
    if outcome.bad.is_empty() {
        return "Files do not match.".to_owned();
    }
    let mut parts: Vec<String> = outcome
        .bad
        .iter()
        .take(3)
        .map(|(path, reason)| {
            let name: String = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            match reason {
                CheckReason::Mismatch => format!("{name} differs"),
                CheckReason::Missing => format!("{name} is missing"),
                CheckReason::Unreadable => format!("{name} could not be read"),
                CheckReason::Refused => format!("{name} is outside the repack"),
            }
        })
        .collect();
    if outcome.bad.len() > 3 {
        parts.push(format!("and {} more", outcome.bad.len() - 3));
    }
    parts.join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn md5_hex(bytes: &[u8]) -> String {
        Md5::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn entry(hash: &str, path: &str) -> Md5Entry {
        Md5Entry {
            hash: hash.to_owned(),
            path: path.to_owned(),
        }
    }

    const HASH: &str = "d41d8cd98f00b204e9800998ecf8427e";

    // ---- parse_md5_list ----

    #[test]
    fn parses_a_plain_line() {
        let text = format!("{HASH}  fg-01.bin\n");
        assert_eq!(parse_md5_list(&text), vec![entry(HASH, "fg-01.bin")]);
    }

    #[test]
    fn keeps_an_uppercase_hash_as_written() {
        let upper = HASH.to_uppercase();
        let text = format!("{upper}  a.bin");
        assert_eq!(parse_md5_list(&text), vec![entry(&upper, "a.bin")]);
    }

    #[test]
    fn accepts_the_binary_marker() {
        let text = format!("{HASH} *data\\a.bin\r\n");
        assert_eq!(parse_md5_list(&text), vec![entry(HASH, "data\\a.bin")]);
    }

    #[test]
    fn keeps_backslash_and_slash_paths_and_spaces() {
        let text = format!("{HASH}  sub\\dir/my file.bin\n");
        assert_eq!(
            parse_md5_list(&text),
            vec![entry(HASH, "sub\\dir/my file.bin")]
        );
    }

    #[test]
    fn skips_comments_blank_lines_and_junk() {
        let text = format!(
            "; made by a tool\n# another\n\n   \nnot a hash line\n{HASH}\n{HASH}  \nzz{}  x.bin\n{HASH}  ok.bin\n",
            &HASH[2..]
        );
        assert_eq!(parse_md5_list(&text), vec![entry(HASH, "ok.bin")]);
    }

    #[test]
    fn reads_a_file_that_starts_with_a_byte_order_mark() {
        let text = format!("\u{feff}{HASH}  a.bin\n");
        assert_eq!(parse_md5_list(&text), vec![entry(HASH, "a.bin")]);
    }

    #[test]
    fn a_line_with_multibyte_text_near_the_hash_does_not_panic() {
        let text = format!("{}é  a.bin\n", &HASH[..31]);
        assert!(parse_md5_list(&text).is_empty());
    }

    // ---- plan_checks ----

    /// A repack in a temp dir: `<tmp>/root/setup.exe`, `<tmp>/root/MD5/`.
    struct Fixture {
        _tmp: TempDir,
        repack: Repack,
    }

    impl Fixture {
        fn new() -> Fixture {
            let tmp = TempDir::new().unwrap();
            let root: PathBuf = tmp.path().join("root");
            let md5_dir: PathBuf = root.join("MD5");
            std::fs::create_dir_all(&md5_dir).unwrap();
            std::fs::write(root.join("setup.exe"), b"stub").unwrap();
            Fixture {
                repack: Repack {
                    setup: root.join("setup.exe"),
                    root,
                    md5_dir: Some(md5_dir),
                },
                _tmp: tmp,
            }
        }

        fn root(&self) -> &Path {
            &self.repack.root
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path: PathBuf = self.root().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }

        fn list(&self, name: &str, lines: &[&str]) {
            self.write(&format!("MD5/{name}"), lines.join("\n").as_bytes());
        }
    }

    #[test]
    fn plans_a_path_relative_to_the_root() {
        let fixture = Fixture::new();
        fixture.write("fg-01.bin", b"one");
        fixture.list("a.md5", &[&format!("{HASH}  fg-01.bin")]);

        let (checks, bad_lines) = plan_checks(&fixture.repack).unwrap();

        assert!(bad_lines.is_empty());
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].path, fixture.root().join("fg-01.bin"));
        assert_eq!(checks[0].expected, HASH);
        assert!(!checks[0].optional);
    }

    #[test]
    fn plans_a_path_relative_to_the_md5_folder_when_the_root_has_none() {
        let fixture = Fixture::new();
        fixture.write("MD5/local.bin", b"one");
        fixture.list("a.md5", &[&format!("{HASH}  local.bin")]);

        let (checks, _) = plan_checks(&fixture.repack).unwrap();

        assert_eq!(checks[0].path, fixture.root().join("MD5/local.bin"));
    }

    #[test]
    fn the_root_wins_when_both_places_have_the_file() {
        let fixture = Fixture::new();
        fixture.write("both.bin", b"root");
        fixture.write("MD5/both.bin", b"md5");
        fixture.list("a.md5", &[&format!("{HASH}  both.bin")]);

        let (checks, _) = plan_checks(&fixture.repack).unwrap();

        assert_eq!(checks[0].path, fixture.root().join("both.bin"));
    }

    #[test]
    fn a_parent_path_from_the_md5_folder_resolves_to_the_root() {
        let fixture = Fixture::new();
        fixture.write("x", b"one");
        fixture.list("a.md5", &[&format!("{HASH}  ..\\x")]);

        let (checks, bad_lines) = plan_checks(&fixture.repack).unwrap();

        assert!(bad_lines.is_empty());
        assert_eq!(checks[0].path, fixture.root().join("x"));
    }

    #[test]
    fn a_path_that_climbs_out_of_the_root_is_refused() {
        let fixture = Fixture::new();
        fixture.list(
            "a.md5",
            &[
                &format!("{HASH}  ..\\..\\x"),
                &format!("{HASH}  ..\\..\\..\\Windows\\x"),
                &format!("{HASH}  sub/../../../x"),
            ],
        );

        let (checks, bad_lines) = plan_checks(&fixture.repack).unwrap();

        assert!(checks.is_empty());
        assert_eq!(bad_lines.len(), 3);
    }

    #[test]
    fn absolute_paths_are_refused() {
        let fixture = Fixture::new();
        fixture.list(
            "a.md5",
            &[
                &format!("{HASH}  /etc/passwd"),
                &format!("{HASH}  C:\\Windows\\win.ini"),
                &format!("{HASH}  \\\\server\\share\\x"),
                &format!("{HASH}  \\Windows\\x"),
                &format!("{HASH}  ok.bin"),
            ],
        );

        let (checks, bad_lines) = plan_checks(&fixture.repack).unwrap();

        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].path, fixture.root().join("ok.bin"));
        assert_eq!(bad_lines.len(), 4);
        assert!(bad_lines.contains(&"/etc/passwd".to_owned()));
    }

    #[test]
    fn a_dot_dot_that_stays_inside_is_fine() {
        let fixture = Fixture::new();
        fixture.list("a.md5", &[&format!("{HASH}  a/b/../c.bin")]);

        let (checks, bad_lines) = plan_checks(&fixture.repack).unwrap();

        assert!(bad_lines.is_empty());
        assert_eq!(checks[0].path, fixture.root().join("a/c.bin"));
    }

    #[test]
    fn marks_optional_files() {
        let fixture = Fixture::new();
        fixture.list(
            "a.md5",
            &[
                &format!("{HASH}  fg-optional-b.bin"),
                &format!("{HASH}  FG-Optional-c.bin"),
                &format!("{HASH}  fg-01.bin"),
            ],
        );

        let (checks, _) = plan_checks(&fixture.repack).unwrap();

        let optional: Vec<bool> = checks.iter().map(|check| check.optional).collect();
        assert_eq!(optional, vec![true, true, false]);
    }

    #[test]
    fn reads_every_list_in_name_order_and_only_md5_files() {
        let fixture = Fixture::new();
        fixture.list("b.MD5", &[&format!("{HASH}  second.bin")]);
        fixture.list("a.md5", &[&format!("{HASH}  first.bin")]);
        fixture.list("notes.txt", &[&format!("{HASH}  ignored.bin")]);

        let (checks, _) = plan_checks(&fixture.repack).unwrap();

        let names: Vec<String> = checks
            .iter()
            .map(|check| {
                check
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["first.bin", "second.bin"]);
    }

    #[test]
    fn no_md5_folder_or_no_lists_gives_no_checks() {
        let mut fixture = Fixture::new();
        assert_eq!(plan_checks(&fixture.repack).unwrap(), (vec![], vec![]));

        fixture.repack.md5_dir = None;
        assert_eq!(plan_checks(&fixture.repack).unwrap(), (vec![], vec![]));
    }

    // ---- verify ----

    fn check_of(fixture: &Fixture, name: &str, bytes: &[u8]) -> Check {
        Check {
            path: fixture.root().join(name),
            expected: md5_hex(bytes),
            optional: false,
            root: fixture.root().to_path_buf(),
        }
    }

    fn run(checks: &[Check]) -> (VerifyOutcome, Vec<u8>) {
        let mut seen: Vec<u8> = Vec::new();
        let cancel = AtomicBool::new(false);
        let outcome = verify(checks, &mut |percent| seen.push(percent), &cancel);
        (outcome, seen)
    }

    #[test]
    fn verify_passes_and_progress_ends_at_100() {
        let fixture = Fixture::new();
        fixture.write("a.bin", b"alpha");
        fixture.write("b.bin", b"beta");
        let checks = vec![
            check_of(&fixture, "a.bin", b"alpha"),
            check_of(&fixture, "b.bin", b"beta"),
        ];

        let (outcome, seen) = run(&checks);

        assert_eq!(outcome.checked, 2);
        assert!(outcome.bad.is_empty());
        assert!(!outcome.cancelled);
        assert_eq!(seen.last(), Some(&100));
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
    }

    #[test]
    fn verify_compares_hashes_ignoring_case() {
        let fixture = Fixture::new();
        fixture.write("a.bin", b"alpha");
        let mut check = check_of(&fixture, "a.bin", b"alpha");
        check.expected = check.expected.to_uppercase();

        let (outcome, _) = run(&[check]);

        assert!(outcome.bad.is_empty());
    }

    #[test]
    fn verify_reports_a_mismatch() {
        let fixture = Fixture::new();
        fixture.write("a.bin", b"alpha");
        fixture.write("b.bin", b"changed");
        let checks = vec![
            check_of(&fixture, "a.bin", b"alpha"),
            check_of(&fixture, "b.bin", b"beta"),
        ];

        let (outcome, _) = run(&checks);

        assert_eq!(outcome.checked, 2);
        assert_eq!(
            outcome.bad,
            vec![(fixture.root().join("b.bin"), CheckReason::Mismatch)]
        );
    }

    #[test]
    fn verify_reports_a_missing_file() {
        let fixture = Fixture::new();
        fixture.write("a.bin", b"alpha");
        let checks = vec![
            check_of(&fixture, "a.bin", b"alpha"),
            check_of(&fixture, "gone.bin", b"x"),
        ];

        let (outcome, seen) = run(&checks);

        assert_eq!(outcome.checked, 1);
        assert_eq!(
            outcome.bad,
            vec![(fixture.root().join("gone.bin"), CheckReason::Missing)]
        );
        assert_eq!(seen.last(), Some(&100));
    }

    #[test]
    fn verify_skips_a_missing_optional_file() {
        let fixture = Fixture::new();
        fixture.write("a.bin", b"alpha");
        let mut optional = check_of(&fixture, "fg-optional-b.bin", b"x");
        optional.optional = true;
        let checks = vec![check_of(&fixture, "a.bin", b"alpha"), optional];

        let (outcome, _) = run(&checks);

        assert!(outcome.bad.is_empty());
        assert_eq!(outcome.checked, 1);
    }

    #[test]
    fn verify_still_checks_an_optional_file_that_exists() {
        let fixture = Fixture::new();
        fixture.write("fg-optional-b.bin", b"wrong");
        let mut optional = check_of(&fixture, "fg-optional-b.bin", b"right");
        optional.optional = true;

        let (outcome, _) = run(&[optional]);

        assert_eq!(outcome.bad.len(), 1);
        assert_eq!(outcome.bad[0].1, CheckReason::Mismatch);
    }

    #[test]
    fn verify_with_nothing_to_hash_still_reports_100() {
        let (outcome, seen) = run(&[]);

        assert_eq!(outcome.checked, 0);
        assert_eq!(seen, vec![100]);
    }

    #[test]
    fn verify_stops_when_cancelled_before_it_starts() {
        let fixture = Fixture::new();
        fixture.write("a.bin", b"alpha");
        let checks = vec![check_of(&fixture, "a.bin", b"alpha")];
        let cancel = AtomicBool::new(true);
        let mut seen: Vec<u8> = Vec::new();

        let outcome = verify(&checks, &mut |percent| seen.push(percent), &cancel);

        assert!(outcome.cancelled);
        assert!(seen.is_empty());
    }

    #[test]
    fn preparing_stops_when_cancelled() {
        let fixture = Fixture::new();
        fixture.write("a.bin", b"alpha");
        let checks = vec![check_of(&fixture, "a.bin", b"alpha")];

        assert!(prepare_all(&checks, &AtomicBool::new(true)).is_none());
        assert!(prepare_all(&checks, &AtomicBool::new(false)).is_some());
    }

    #[test]
    fn verify_stops_between_reads_when_cancelled_mid_file() {
        let fixture = Fixture::new();
        let data: Vec<u8> = vec![7; 3 * CHUNK_BYTES];
        fixture.write("big.bin", &data);
        let checks = vec![check_of(&fixture, "big.bin", &data)];
        let cancel = AtomicBool::new(false);
        let mut seen: Vec<u8> = Vec::new();

        let outcome = verify(
            &checks,
            &mut |percent| {
                seen.push(percent);
                cancel.store(true, Ordering::Relaxed);
            },
            &cancel,
        );

        assert!(outcome.cancelled);
        assert_eq!(seen, vec![33], "stopped after the first chunk");
    }

    #[test]
    fn verify_hashes_a_three_mebibyte_file_across_several_reads() {
        let fixture = Fixture::new();
        let data: Vec<u8> = (0..3 * CHUNK_BYTES)
            .map(|index| (index % 251) as u8)
            .collect();
        fixture.write("big.bin", &data);
        let checks = vec![check_of(&fixture, "big.bin", &data)];

        let (outcome, seen) = run(&checks);

        assert!(outcome.bad.is_empty());
        assert_eq!(outcome.checked, 1);
        assert_eq!(seen, vec![33, 66, 100]);
    }

    #[test]
    fn verify_refuses_a_file_outside_the_root_by_a_dotted_path() {
        let fixture = Fixture::new();
        let outside: PathBuf = fixture.root().parent().unwrap().join("outside.bin");
        std::fs::write(&outside, b"secret").unwrap();
        let check = Check {
            path: fixture.root().join("..").join("outside.bin"),
            expected: md5_hex(b"secret"),
            optional: false,
            root: fixture.root().to_path_buf(),
        };

        let (outcome, _) = run(std::slice::from_ref(&check));

        assert_eq!(outcome.bad, vec![(check.path, CheckReason::Refused)]);
        assert_eq!(outcome.checked, 0);
    }

    #[cfg(unix)]
    #[test]
    fn verify_refuses_a_symlink_that_points_outside_the_root() {
        let fixture = Fixture::new();
        let outside: PathBuf = fixture.root().parent().unwrap().join("outside.bin");
        std::fs::write(&outside, b"secret").unwrap();
        std::os::unix::fs::symlink(&outside, fixture.root().join("link.bin")).unwrap();
        let check = check_of(&fixture, "link.bin", b"secret");

        let (outcome, _) = run(&[check]);

        assert_eq!(
            outcome.bad,
            vec![(fixture.root().join("link.bin"), CheckReason::Refused)]
        );
        assert_eq!(outcome.checked, 0, "the target was never read");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_list_is_not_read() {
        let fixture = Fixture::new();
        fixture.write("x.bin", b"one");
        let outside: PathBuf = fixture.root().parent().unwrap().join("outside.md5");
        std::fs::write(&outside, format!("{HASH}  x.bin\n")).unwrap();
        std::os::unix::fs::symlink(&outside, fixture.root().join("MD5/link.md5")).unwrap();

        let (checks, bad_lines) = plan_checks(&fixture.repack).unwrap();

        assert!(checks.is_empty());
        assert!(bad_lines.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn verify_refuses_a_folder_symlink_that_points_outside_the_root() {
        let fixture = Fixture::new();
        let outside_dir: PathBuf = fixture.root().parent().unwrap().join("elsewhere");
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(outside_dir.join("x.bin"), b"secret").unwrap();
        std::os::unix::fs::symlink(&outside_dir, fixture.root().join("data")).unwrap();
        let check = check_of(&fixture, "data/x.bin", b"secret");

        let (outcome, _) = run(&[check]);

        assert_eq!(outcome.bad[0].1, CheckReason::Refused);
    }

    #[cfg(unix)]
    #[test]
    fn verify_follows_a_symlink_that_stays_inside_the_root() {
        let fixture = Fixture::new();
        fixture.write("real.bin", b"inside");
        std::os::unix::fs::symlink(
            fixture.root().join("real.bin"),
            fixture.root().join("link.bin"),
        )
        .unwrap();
        let check = check_of(&fixture, "link.bin", b"inside");

        let (outcome, _) = run(&[check]);

        assert!(outcome.bad.is_empty());
        assert_eq!(outcome.checked, 1);
    }

    #[test]
    fn verify_reports_a_directory_as_unreadable() {
        let fixture = Fixture::new();
        std::fs::create_dir_all(fixture.root().join("folder.bin")).unwrap();
        let check = check_of(&fixture, "folder.bin", b"x");

        let (outcome, _) = run(&[check]);

        assert_eq!(outcome.bad[0].1, CheckReason::Unreadable);
    }

    // ---- failure_message ----

    #[test]
    fn failure_message_names_three_and_counts_the_rest() {
        let bad: Vec<(PathBuf, CheckReason)> = vec![
            (PathBuf::from("/r/fg-02.bin"), CheckReason::Mismatch),
            (PathBuf::from("/r/fg-05.bin"), CheckReason::Missing),
            (PathBuf::from("/r/fg-06.bin"), CheckReason::Unreadable),
            (PathBuf::from("/r/fg-07.bin"), CheckReason::Mismatch),
            (PathBuf::from("/r/fg-08.bin"), CheckReason::Mismatch),
            (PathBuf::from("/r/fg-09.bin"), CheckReason::Mismatch),
            (PathBuf::from("/r/fg-10.bin"), CheckReason::Refused),
        ];
        let outcome = VerifyOutcome {
            checked: 10,
            bad,
            cancelled: false,
        };

        assert_eq!(
            failure_message(&outcome),
            "fg-02.bin differs; fg-05.bin is missing; fg-06.bin could not be read; and 4 more"
        );
    }

    #[test]
    fn failure_message_for_two_has_no_tail() {
        let outcome = VerifyOutcome {
            checked: 3,
            bad: vec![
                (PathBuf::from("/r/fg-02.bin"), CheckReason::Mismatch),
                (PathBuf::from("/r/fg-05.bin"), CheckReason::Missing),
            ],
            cancelled: false,
        };

        assert_eq!(
            failure_message(&outcome),
            "fg-02.bin differs; fg-05.bin is missing"
        );
    }
}
