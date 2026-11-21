//! Parsing and validating pasted `fuckingfast.co` links.
//!
//! A link looks like `https://fuckingfast.co/<id>#<filename>`. The id is the
//! single path segment; the filename is the URL fragment, percent-decoded and
//! made safe to use as a file name on Windows and Linux.

use percent_encoding::percent_decode_str;
use url::Url;

use crate::error::LinkError;

/// A link that passed every check: the right host, a file id and a filename.
///
/// The fields are private so a `ParsedLink` can only be made by [`parse_link`],
/// which means every value of this type is known to be valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLink {
    url: Url,
    file_id: String,
    filename: String,
}

impl ParsedLink {
    /// The full link as parsed (including the `#filename` fragment).
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// The file id, e.g. `abc123def456`. Used to build `/f/<id>/go`.
    pub fn file_id(&self) -> &str {
        &self.file_id
    }

    /// The cleaned filename, safe to create on disk.
    pub fn filename(&self) -> &str {
        &self.filename
    }
}

/// The only hosts we accept. `url` lowercases hosts, so `FuckingFast.CO` matches too.
const ALLOWED_HOSTS: [&str; 2] = ["fuckingfast.co", "www.fuckingfast.co"];

/// Characters Windows forbids in file names. Control characters are handled separately.
const ILLEGAL_FILENAME_CHARS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Parses one pasted line into a [`ParsedLink`], or says why it can't.
///
/// Leading/trailing whitespace and one leading `- ` bullet are ignored.
pub fn parse_link(raw: &str) -> Result<ParsedLink, LinkError> {
    let text: &str = strip_bullet(raw.trim());
    if text.is_empty() {
        return Err(LinkError::Empty);
    }

    let url: Url = Url::parse(text)?;
    if url.scheme() != "https" {
        return Err(LinkError::NotHttps(url.scheme().to_string()));
    }
    check_host(&url)?;
    let file_id: String = file_id_from(&url)?;
    let filename: String = filename_from(&url)?;

    Ok(ParsedLink {
        url,
        file_id,
        filename,
    })
}

/// Removes one leading `- ` (a Markdown bullet) and the spaces after it.
fn strip_bullet(text: &str) -> &str {
    match text.strip_prefix("- ") {
        Some(rest) => rest.trim_start(),
        None => text,
    }
}

/// Accepts only `fuckingfast.co` and `www.fuckingfast.co`.
fn check_host(url: &Url) -> Result<(), LinkError> {
    let host: &str = url.host_str().unwrap_or("");
    if ALLOWED_HOSTS.contains(&host) {
        Ok(())
    } else {
        Err(LinkError::WrongHost(host.to_string()))
    }
}

/// The file id is the one and only non-empty path segment, letters and digits only.
///
/// Empty segments are dropped, so a trailing slash (`/abc/`) still works.
fn file_id_from(url: &Url) -> Result<String, LinkError> {
    let bad = || LinkError::BadFileId(url.path().to_string());

    let segments: Vec<&str> = match url.path_segments() {
        Some(parts) => parts.filter(|part| !part.is_empty()).collect(),
        None => return Err(bad()),
    };
    let [id] = segments.as_slice() else {
        return Err(bad());
    };
    if id.chars().all(|c| c.is_ascii_alphanumeric()) {
        Ok(id.to_string())
    } else {
        Err(bad())
    }
}

/// The filename is the percent-decoded fragment, cleaned by [`sanitize_filename`].
fn filename_from(url: &Url) -> Result<String, LinkError> {
    let fragment: &str = url.fragment().unwrap_or("");
    let decoded = percent_decode_str(fragment).decode_utf8_lossy();
    let clean: String = sanitize_filename(&decoded);
    if clean.is_empty() {
        Err(LinkError::MissingFilename)
    } else {
        Ok(clean)
    }
}

/// Replaces characters Windows forbids with `_` and trims trailing dots and spaces
/// (Windows silently drops them, and a name of only dots would mean "this folder").
fn sanitize_filename(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| {
            if ILLEGAL_FILENAME_CHARS.contains(&c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    replaced.trim_end_matches(['.', ' ']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(raw: &str) -> ParsedLink {
        match parse_link(raw) {
            Ok(link) => link,
            Err(e) => panic!("expected {raw} to parse, got {e:?}"),
        }
    }

    #[test]
    fn accepts_plain_co_link() {
        let link = ok("https://fuckingfast.co/abc123def456#Game.part01.rar");
        assert_eq!(link.file_id(), "abc123def456");
        assert_eq!(link.filename(), "Game.part01.rar");
    }

    #[test]
    fn accepts_www_link() {
        let link = ok("https://www.fuckingfast.co/abc123def456#a.rar");
        assert_eq!(link.file_id(), "abc123def456");
    }

    #[test]
    fn accepts_uppercase_host() {
        let link = ok("https://FuckingFast.CO/abc123def456#a.rar");
        assert_eq!(link.file_id(), "abc123def456");
    }

    #[test]
    fn rejects_dot_com_host() {
        assert_eq!(
            parse_link("https://fuckingfast.com/abc123def456#a.rar"),
            Err(LinkError::WrongHost("fuckingfast.com".to_string()))
        );
    }

    #[test]
    fn rejects_other_host() {
        assert!(matches!(
            parse_link("https://example.org/abc123def456#a.rar"),
            Err(LinkError::WrongHost(_))
        ));
    }

    #[test]
    fn rejects_lookalike_subdomain() {
        assert!(matches!(
            parse_link("https://fuckingfast.co.evil.net/abc123def456#a.rar"),
            Err(LinkError::WrongHost(_))
        ));
    }

    #[test]
    fn rejects_http_scheme() {
        assert_eq!(
            parse_link("http://fuckingfast.co/abc123def456#a.rar"),
            Err(LinkError::NotHttps("http".to_string()))
        );
    }

    #[test]
    fn ignores_trailing_slash() {
        assert_eq!(
            ok("https://fuckingfast.co/abc123def456/#a.rar").file_id(),
            "abc123def456"
        );
    }

    #[test]
    fn ignores_query_string() {
        assert_eq!(
            ok("https://fuckingfast.co/abc123def456?ref=x#a.rar").file_id(),
            "abc123def456"
        );
    }

    #[test]
    fn rejects_extra_path_segments() {
        assert!(matches!(
            parse_link("https://fuckingfast.co/f/abc123def456/go#a.rar"),
            Err(LinkError::BadFileId(_))
        ));
    }

    #[test]
    fn rejects_missing_path() {
        assert!(matches!(
            parse_link("https://fuckingfast.co/#a.rar"),
            Err(LinkError::BadFileId(_))
        ));
    }

    #[test]
    fn rejects_missing_fragment() {
        assert_eq!(
            parse_link("https://fuckingfast.co/abc123def456"),
            Err(LinkError::MissingFilename)
        );
    }

    #[test]
    fn rejects_empty_fragment() {
        assert_eq!(
            parse_link("https://fuckingfast.co/abc123def456#"),
            Err(LinkError::MissingFilename)
        );
    }

    #[test]
    fn percent_decodes_filename() {
        let link = ok("https://fuckingfast.co/abc123def456#My%20Game%20%5BFitGirl%5D.part01.rar");
        assert_eq!(link.filename(), "My Game [FitGirl].part01.rar");
    }

    #[test]
    fn replaces_windows_illegal_characters() {
        let link =
            ok("https://fuckingfast.co/abc123def456#a%3Cb%3Ec%3Ad%22e%2Ff%5Cg%7Ch%3Fi%2Aj%01k.rar");
        assert_eq!(link.filename(), "a_b_c_d_e_f_g_h_i_j_k.rar");
    }

    #[test]
    fn rejects_filename_that_is_only_dots_or_spaces() {
        for fragment in ["..", ".", "%20%20"] {
            let raw = format!("https://fuckingfast.co/abc123def456#{fragment}");
            assert_eq!(parse_link(&raw), Err(LinkError::MissingFilename), "{raw}");
        }
    }

    #[test]
    fn trims_trailing_dots_and_spaces_from_filename() {
        let link = ok("https://fuckingfast.co/abc123def456#name.rar.%20");
        assert_eq!(link.filename(), "name.rar");
    }

    #[test]
    fn strips_bullet_prefix_and_whitespace() {
        let link = ok("  - https://fuckingfast.co/abc123def456#a.rar\r\n");
        assert_eq!(link.file_id(), "abc123def456");
    }

    #[test]
    fn rejects_empty_input() {
        assert_eq!(parse_link("   "), Err(LinkError::Empty));
    }

    #[test]
    fn rejects_text_that_is_not_a_url() {
        assert!(matches!(parse_link("hello"), Err(LinkError::InvalidUrl(_))));
    }
}
