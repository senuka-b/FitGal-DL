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

/// The post's main picture, if it has one: the `og:image` meta tag, else the
/// first `<img>` inside the entry content. A relative address is resolved
/// against `page`. Only `http` and `https` addresses are returned; whether the
/// host may be fetched is the fetcher's call.
pub fn post_image_url(html: &str, page: &Url) -> Option<Url> {
    let candidate: String = og_image(html).or_else(|| first_entry_image(html))?;
    let url: Url = page.join(&decode_entities(candidate.trim())).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// The `content` of the first `<meta property="og:image">` tag.
fn og_image(html: &str) -> Option<String> {
    let lowered: String = html.to_ascii_lowercase();
    let mut from: usize = 0;
    while let Some(found) = lowered[from..].find("<meta") {
        let start: usize = from + found;
        let end: usize = start + lowered[start..].find('>')?;
        let tag: &str = &html[start..=end];
        let is_og: bool = tag_attr(tag, "property")
            .or_else(|| tag_attr(tag, "name"))
            .is_some_and(|value: String| value.eq_ignore_ascii_case("og:image"));
        if is_og && let Some(content) = tag_attr(tag, "content").filter(|c| !c.trim().is_empty()) {
            return Some(content);
        }
        from = end;
    }
    None
}

/// The `src` of the first `<img>` after the `entry-content` marker.
fn first_entry_image(html: &str) -> Option<String> {
    let lowered: String = html.to_ascii_lowercase();
    let body: usize = lowered.find("entry-content")?;
    let mut from: usize = body;
    while let Some(found) = lowered[from..].find("<img") {
        let start: usize = from + found;
        let end: usize = start + lowered[start..].find('>')?;
        let tag: &str = &html[start..=end];
        let resolves_to_web: Option<String> = tag_attr(tag, "src").filter(|src: &String| {
            Url::parse("https://base.invalid/")
                .and_then(|base: Url| base.join(&decode_entities(src.trim())))
                .is_ok_and(|url: Url| matches!(url.scheme(), "http" | "https"))
                && !src.trim().is_empty()
        });
        if let Some(src) = resolves_to_web {
            return Some(src);
        }
        from = end;
    }
    None
}

/// The value of attribute `name` in one tag (quoted with `"` or `'`), matched
/// whole-word and without regard to case, so `data-src` is not `src`.
fn tag_attr(tag: &str, name: &str) -> Option<String> {
    let lowered: String = tag.to_ascii_lowercase();
    let mut from: usize = 0;
    while let Some(found) = lowered[from..].find(name) {
        let start: usize = from + found;
        from = start + name.len();
        let boundary: bool = lowered[..start]
            .chars()
            .next_back()
            .is_some_and(|c: char| c.is_ascii_whitespace());
        if !boundary {
            continue;
        }
        let rest: &str = tag[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let rest: &str = rest.trim_start();
        let quote: char = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let value: &str = &rest[1..];
        return Some(value[..value.find(quote)?].to_owned());
    }
    None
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

    fn page() -> Url {
        Url::parse("https://fitgirl-repacks.site/some-game/").unwrap()
    }

    #[test]
    fn og_image_wins_in_either_attribute_order() {
        let html: &str = concat!(
            r#"<meta name="viewport" content="width=device-width">"#,
            r#"<meta content="https://fitgirl-repacks.site/wp-content/cover.jpg?a=1&#038;b=2" property="og:image" />"#,
            r#"<div class="entry-content"><img src="/other.png"></div>"#,
        );
        assert_eq!(
            post_image_url(html, &page()).unwrap().as_str(),
            "https://fitgirl-repacks.site/wp-content/cover.jpg?a=1&b=2"
        );
    }

    #[test]
    fn first_entry_image_is_the_fallback_and_skips_data_src() {
        let html: &str = concat!(
            r#"<img src="/logo.png"><div class='entry-content'>"#,
            r#"<img data-src="/lazy.png" SRC='/wp-content/box.webp' alt="x">"#,
            r#"<img src="/second.png"></div>"#,
        );
        assert_eq!(
            post_image_url(html, &page()).unwrap().as_str(),
            "https://fitgirl-repacks.site/wp-content/box.webp"
        );
    }

    #[test]
    fn a_page_without_a_picture_gives_none() {
        assert_eq!(post_image_url("<p>no picture</p>", &page()), None);
    }

    #[test]
    fn a_data_placeholder_is_skipped_for_the_next_image() {
        let html: &str = concat!(
            r#"<div class="entry-content">"#,
            r#"<img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=">"#,
            r#"<img src="/wp-content/real.jpg"></div>"#,
        );
        assert_eq!(
            post_image_url(html, &page()).unwrap().as_str(),
            "https://fitgirl-repacks.site/wp-content/real.jpg"
        );
    }

    #[test]
    fn a_real_post_gives_its_og_image() {
        let html: &str = include_str!("../../tests/fixtures/post-cover.html");
        assert_eq!(
            post_image_url(html, &page()).unwrap().as_str(),
            "https://fitgirl-repacks.site/wp-content/uploads/2024/05/Example-Game-box.jpg"
        );
    }

    #[test]
    fn non_web_image_addresses_are_dropped() {
        let html: &str = r#"<meta property="og:image" content="data:image/png;base64,AAAA">"#;
        assert_eq!(post_image_url(html, &page()), None);
    }
}
