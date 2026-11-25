//! Reading a FitGirl post's HTML: its `fuckingfast.co` links, or the link to
//! its paste. Pure: text in, values out, no network.

use url::Url;

use crate::links::{href_values, is_link_host_url};

/// The words on the link that points at the FuckingFast paste.
const PASTE_LABEL: &str = "filehoster: fuckingfast";

/// The host FitGirl's pastes live on.
pub(super) const PASTE_HOST: &str = "paste.fitgirl-repacks.site";

/// Every `fuckingfast.co` link in the post, in page order.
///
/// Entities in the `href` are decoded and exact duplicates are dropped. Links
/// to other hosts (DataNodes and the like) are skipped.
pub fn post_links(html: &str) -> Vec<String> {
    let mut links: Vec<String> = Vec::new();
    for href in href_values(html) {
        let link: String = decode_entities(&href);
        if is_link_host_url(&link) && !links.contains(&link) {
            links.push(link);
        }
    }
    links
}

/// The paste a post links to, if the post has one.
///
/// It is the `<a>` whose text starts with `Filehoster: FuckingFast`, and only
/// counts when it points at the FitGirl paste host over `https`.
pub fn post_paste_link(html: &str) -> Option<Url> {
    let lowered: String = html.to_ascii_lowercase();
    let label_at: usize = lowered.find(PASTE_LABEL)?;
    // Lowercasing ASCII keeps byte offsets, so `label_at` indexes `html` too.
    let before: &str = html[..label_at].trim_end();
    let tag: &str = &before[before.rfind("<a ")?..];
    if !tag.ends_with('>') {
        return None;
    }
    let href: String = decode_entities(&href_values(tag).into_iter().next()?);
    let url: Url = Url::parse(&href).ok()?;
    let on_paste_host: bool = url.scheme() == "https" && url.host_str() == Some(PASTE_HOST);
    on_paste_host.then_some(url)
}

/// Decodes `&#038;`, which WordPress writes for `&` ([`href_values`] already
/// handles `&amp;`).
fn decode_entities(text: &str) -> String {
    text.replace("&#038;", "&").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../tests/fixtures/post-tlou.html");

    /// A post whose FuckingFast item links to a paste and has no inline list.
    const NO_INLINE_LIST: &str = r#"<ul>
<li><a href="https://paste.fitgirl-repacks.site/?abc123#KeyKeyKey" target="_blank">Filehoster: FuckingFast</a> (REALLY Fucking Fast)</li>
</ul>"#;

    #[test]
    fn post_links_keeps_only_fuckingfast_in_order() {
        let links: Vec<String> = post_links(FIXTURE);
        assert_eq!(links.len(), 4);
        assert_eq!(
            links[0],
            "https://fuckingfast.co/rqcl3yvdcq3j#setup-FIXED.exe"
        );
        assert!(links[1].ends_with("#steam_api64.dll"));
        assert!(links[2].ends_with(".part01.rar"));
        assert!(links[3].ends_with(".part02.rar"));
        assert!(links.iter().all(|link| !link.contains("datanodes.to")));
    }

    #[test]
    fn html_entities_in_hrefs_are_decoded() {
        let html: &str = concat!(
            r#"<a href="https://fuckingfast.co/aaa111?x=1&#038;y=2#one.rar">one</a>"#,
            r#"<a href="https://fuckingfast.co/bbb222?x=1&amp;y=2#two.rar">two</a>"#,
        );
        assert_eq!(
            post_links(html),
            vec![
                "https://fuckingfast.co/aaa111?x=1&y=2#one.rar".to_string(),
                "https://fuckingfast.co/bbb222?x=1&y=2#two.rar".to_string(),
            ]
        );
    }

    #[test]
    fn exact_duplicates_are_dropped() {
        let html: &str = concat!(
            r#"<a href="https://fuckingfast.co/aaa111#a.rar">a</a>"#,
            r#"<a href="https://fuckingfast.co/bbb222#b.rar">b</a>"#,
            r#"<a href="https://fuckingfast.co/aaa111#a.rar">a again</a>"#,
            r#"<a href="https://fuckingfast.co/aaa111#other.rar">same id, other name</a>"#,
        );
        let links: Vec<String> = post_links(html);
        assert_eq!(links.len(), 3);
        assert_eq!(links[0], "https://fuckingfast.co/aaa111#a.rar");
        assert_eq!(links[1], "https://fuckingfast.co/bbb222#b.rar");
    }

    #[test]
    fn paste_link_is_found_by_its_label() {
        let url: Url = post_paste_link(NO_INLINE_LIST).expect("paste link");
        assert_eq!(
            url.as_str(),
            "https://paste.fitgirl-repacks.site/?abc123#KeyKeyKey"
        );
        assert!(post_links(NO_INLINE_LIST).is_empty());

        let elsewhere: String = NO_INLINE_LIST.replace("paste.fitgirl-repacks.site", "example.com");
        assert_eq!(post_paste_link(&elsewhere), None);
    }

    #[test]
    fn paste_link_ignores_other_hosters_labels() {
        // The fixture's FuckingFast item links to a paste, and the DataNodes
        // item does too; only the labelled one counts.
        let url: Url = post_paste_link(FIXTURE).expect("paste link");
        assert!(url.as_str().contains("4e9d5110a8fd8f09"));
    }
}
