//! The one allowlist of hosts the app may request (FR-2a).
//!
//! A URL is trusted when its scheme is `https` and its host, as parsed by the
//! `url` crate (lowercased, IDNA as punycode), is exactly one of
//! [`TRUSTED_HOSTS`]. There is no suffix or substring matching. An IP address
//! or a URL with no host is never trusted. The port is not checked.

use url::Url;

/// The only hosts we request: the two page hosts and the download host.
pub const TRUSTED_HOSTS: [&str; 3] = ["fuckingfast.co", "www.fuckingfast.co", "dl.fuckingfast.co"];

/// The page hosts a pasted link may use; a subset of [`TRUSTED_HOSTS`].
pub const LINK_HOSTS: [&str; 2] = ["fuckingfast.co", "www.fuckingfast.co"];

/// A URL that failed [`check_trusted`]. Holds the host text only, never the
/// path, query, fragment or userinfo.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("untrusted domain: {host}")]
pub struct Untrusted {
    /// The host as parsed, `"(none)"` when missing, with `" (not https)"`
    /// appended when the scheme is what failed.
    pub host: String,
}

/// Checks that `url` is `https` and its host is exactly one of
/// [`TRUSTED_HOSTS`].
pub fn check_trusted(url: &Url) -> Result<(), Untrusted> {
    let Some(host) = url.host_str() else {
        return Err(Untrusted {
            host: "(none)".to_owned(),
        });
    };
    if url.scheme() != "https" {
        return Err(Untrusted {
            host: format!("{host} (not https)"),
        });
    }
    if TRUSTED_HOSTS.contains(&host) {
        Ok(())
    } else {
        Err(Untrusted {
            host: host.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn the_three_trusted_hosts_pass() {
        for text in [
            "https://fuckingfast.co/a",
            "https://www.fuckingfast.co/a",
            "https://dl.fuckingfast.co/dl/x?y=1#z",
        ] {
            assert!(check_trusted(&url(text)).is_ok(), "{text}");
        }
    }

    #[test]
    fn host_case_does_not_matter() {
        assert!(check_trusted(&url("https://FuckingFast.CO/a")).is_ok());
        assert!(check_trusted(&url("https://DL.FUCKINGFAST.CO/a")).is_ok());
    }

    #[test]
    fn an_explicit_default_port_still_passes() {
        assert!(check_trusted(&url("https://dl.fuckingfast.co:443/a")).is_ok());
    }

    #[test]
    fn http_is_rejected_and_says_so() {
        let error = check_trusted(&url("http://fuckingfast.co/a")).unwrap_err();
        assert_eq!(error.host, "fuckingfast.co (not https)");
    }

    #[test]
    fn look_alike_hosts_are_rejected() {
        for text in [
            "https://fuckingfast.co.evil.com/a",
            "https://evilfuckingfast.co/a",
            "https://fuckingfast.com/a",
            "https://sub.dl.fuckingfast.co/a",
            "https://fuckingfast.co./a",
        ] {
            assert!(check_trusted(&url(text)).is_err(), "{text}");
        }
        let error = check_trusted(&url("https://fuckingfast.co@evil.example/a")).unwrap_err();
        assert_eq!(error.host, "evil.example");
    }

    #[test]
    fn an_ip_address_is_rejected() {
        assert!(check_trusted(&url("https://127.0.0.1/a")).is_err());
        assert!(check_trusted(&url("https://[::1]/a")).is_err());
    }

    #[test]
    fn a_url_without_a_host_is_rejected() {
        let error = check_trusted(&url("data:text/plain,hi")).unwrap_err();
        assert_eq!(error.host, "(none)");
    }

    #[test]
    fn non_https_schemes_are_rejected() {
        let file = check_trusted(&url("file:///etc/passwd")).unwrap_err();
        assert_eq!(file.host, "(none)");
        let ftp = check_trusted(&url("ftp://fuckingfast.co/a")).unwrap_err();
        assert_eq!(ftp.host, "fuckingfast.co (not https)");
    }

    #[test]
    fn the_error_never_holds_the_path() {
        let error =
            check_trusted(&url("https://evil.example/dl/secret-path?token=abc#frag")).unwrap_err();
        for text in [format!("{error}"), format!("{error:?}")] {
            assert!(!text.contains("secret-path"), "{text}");
            assert!(!text.contains("token"), "{text}");
        }
    }

    #[test]
    fn link_hosts_are_a_subset_of_the_trusted_hosts() {
        for host in LINK_HOSTS {
            assert!(TRUSTED_HOSTS.contains(&host), "{host}");
        }
    }
}
