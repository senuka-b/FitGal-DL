//! The allowlists of hosts the app may request (FR-2a).
//!
//! There are two lists. [`TRUSTED_HOSTS`] holds the download hosts and
//! [`PAGE_HOSTS`] holds the FitGirl page hosts; they never overlap. A URL is
//! trusted when its scheme is `https` and its host, as parsed by the `url`
//! crate (lowercased, IDNA as punycode), is exactly one of the list being
//! checked. There is no suffix or substring matching. An IP address or a URL
//! with no host is never trusted. The port is not checked.

use url::Url;

/// The download-side hosts: the two link hosts and the download host.
pub const TRUSTED_HOSTS: [&str; 3] = ["fuckingfast.co", "www.fuckingfast.co", "dl.fuckingfast.co"];

/// The `fuckingfast.co` hosts a pasted link may use; a subset of [`TRUSTED_HOSTS`].
pub const LINK_HOSTS: [&str; 2] = ["fuckingfast.co", "www.fuckingfast.co"];

/// The FitGirl hosts a page or paste may be fetched from. Separate from
/// [`TRUSTED_HOSTS`]: nothing here is a download host.
pub const PAGE_HOSTS: [&str; 2] = ["fitgirl-repacks.site", "paste.fitgirl-repacks.site"];

/// The Steam hosts a game lookup may use, only when the user asks for one.
/// Separate from every other list: nothing here is a download, link or page
/// host.
pub const STEAM_HOSTS: [&str; 2] = ["store.steampowered.com", "api.steamcmd.net"];

/// A URL that failed [`check_trusted`] or [`check_page_trusted`]. Holds the host text only, never the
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
    check_against(url, &TRUSTED_HOSTS)
}

/// Checks that `url` is `https` and its host is exactly one of
/// [`PAGE_HOSTS`]. Download hosts fail this check.
pub fn check_page_trusted(url: &Url) -> Result<(), Untrusted> {
    check_against(url, &PAGE_HOSTS)
}

/// Checks that `url` is `https` and its host is exactly one of
/// [`STEAM_HOSTS`]. Download and page hosts fail this check.
pub fn check_steam_trusted(url: &Url) -> Result<(), Untrusted> {
    check_against(url, &STEAM_HOSTS)
}

/// Checks the host of a page's cover image: `https` and a real domain name
/// (it has a dot), never an IP address or `localhost`. Any such host passes,
/// because FitGirl posts keep their pictures on image hosts as well as on
/// their own site. The image fetch adds its own size and type limits.
pub fn check_image_trusted(url: &Url) -> Result<(), Untrusted> {
    let host: Option<&str> = match url.host() {
        Some(url::Host::Domain(domain)) => Some(domain),
        _ => None,
    };
    let Some(host) = host else {
        return Err(Untrusted {
            host: url.host_str().unwrap_or("(none)").to_owned(),
        });
    };
    if url.scheme() != "https" {
        return Err(Untrusted {
            host: format!("{host} (not https)"),
        });
    }
    let local: bool = host.eq_ignore_ascii_case("localhost")
        || host.ends_with(".localhost")
        || host.ends_with(".local");
    if !local && host.contains('.') && !host.ends_with('.') {
        Ok(())
    } else {
        Err(Untrusted {
            host: host.to_owned(),
        })
    }
}

/// The one rule behind both checks: `https`, and a host that is exactly in
/// `hosts`.
fn check_against(url: &Url, hosts: &[&str]) -> Result<(), Untrusted> {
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
    if hosts.contains(&host) {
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

    #[test]
    fn the_two_page_hosts_pass() {
        for text in [
            "https://fitgirl-repacks.site/some-game/",
            "https://paste.fitgirl-repacks.site/?abc#key",
        ] {
            assert!(check_page_trusted(&url(text)).is_ok(), "{text}");
        }
    }

    #[test]
    fn www_fitgirl_is_not_a_page_host() {
        assert!(check_page_trusted(&url("https://www.fitgirl-repacks.site/a")).is_err());
    }

    #[test]
    fn fitgirl_look_alikes_are_rejected() {
        for text in [
            "https://fitgirlrepacks.co/a",
            "https://fitgirl-repacks.cc/a",
            "https://fitgirl-repacks.website/a",
            "https://fitgirl-repacks.site.evil.com/a",
        ] {
            assert!(check_page_trusted(&url(text)).is_err(), "{text}");
        }
    }

    #[test]
    fn http_page_is_rejected() {
        let error = check_page_trusted(&url("http://fitgirl-repacks.site/a")).unwrap_err();
        assert_eq!(error.host, "fitgirl-repacks.site (not https)");
    }

    #[test]
    fn page_and_download_lists_do_not_overlap() {
        for host in PAGE_HOSTS {
            assert!(
                check_trusted(&url(&format!("https://{host}/a"))).is_err(),
                "{host}"
            );
        }
        for host in TRUSTED_HOSTS {
            assert!(
                check_page_trusted(&url(&format!("https://{host}/a"))).is_err(),
                "{host}"
            );
        }
    }

    #[test]
    fn the_two_steam_hosts_pass() {
        for text in [
            "https://store.steampowered.com/api/storesearch/?term=a",
            "https://api.steamcmd.net/v1/info/1",
        ] {
            assert!(check_steam_trusted(&url(text)).is_ok(), "{text}");
        }
    }

    #[test]
    fn steam_look_alikes_and_http_are_rejected() {
        for text in [
            "http://store.steampowered.com/a",
            "https://steampowered.com/a",
            "https://store.steampowered.com.evil.com/a",
            "https://evil.api.steamcmd.net/a",
            "https://127.0.0.1/a",
        ] {
            assert!(check_steam_trusted(&url(text)).is_err(), "{text}");
        }
    }

    #[test]
    fn steam_hosts_do_not_overlap_link_page_or_download_hosts() {
        for host in STEAM_HOSTS {
            let probe: Url = url(&format!("https://{host}/a"));
            assert!(check_trusted(&probe).is_err(), "{host}");
            assert!(check_page_trusted(&probe).is_err(), "{host}");
            assert!(!LINK_HOSTS.contains(&host), "{host}");
        }
        for host in TRUSTED_HOSTS.iter().chain(PAGE_HOSTS.iter()) {
            let probe: Url = url(&format!("https://{host}/a"));
            assert!(check_steam_trusted(&probe).is_err(), "{host}");
        }
    }

    #[test]
    fn image_hosts_need_https_and_a_domain_name() {
        for text in [
            "https://fitgirl-repacks.site/a.jpg",
            "https://i.imgur.com/a.png",
        ] {
            assert!(check_image_trusted(&url(text)).is_ok(), "{text}");
        }
        for text in [
            "http://i.imgur.com/a.png",
            "https://127.0.0.1/a.png",
            "https://[::1]/a.png",
            "https://localhost/a.png",
            "https://app.localhost/a.png",
            "https://printer.local/a.png",
            "https://LOCALHOST/a.png",
            "data:image/png;base64,AAAA",
        ] {
            assert!(check_image_trusted(&url(text)).is_err(), "{text}");
        }
    }
}
