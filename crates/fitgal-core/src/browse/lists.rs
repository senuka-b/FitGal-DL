//! Reading the site's top-list pages into ranked entries.
//!
//! The pages `/popular-repacks/` and `/popular-repacks-of-the-year/` hold Jetpack
//! "top posts" widgets: a `div.jetpack_top_posts_widget` with an
//! `h2.widgettitle` ("Most Popular Repacks of the Month", "Today's Most Popular
//! Repacks", ...) and one `div.widget-grid-view-image` per game, each wrapping an
//! `a[href][title]`. The entries are already in rank order, so the document
//! order is the rank.
//!
//! Pure: HTML text in, values out, no network. The entries are later used as
//! request targets, so every link must pass the page trust check and point at a
//! post; anything else (another host, a category, a paste) is skipped.

use std::collections::HashSet;

use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::import::fetcher::{PageKind, page_kind};
use crate::trust::check_page_trusted;

/// The most entries kept in one list; the rest is cut.
pub const MAX_LIST_ENTRIES: usize = 200;

/// One of the ranked lists the site publishes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopList {
    /// Today's most popular repacks.
    Today,
    /// This week's most popular repacks.
    Week,
    /// This month's most popular repacks.
    Month,
    /// The top repacks of the year.
    Year,
}

/// The site page a [`TopList`] is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListSource {
    /// `/popular-repacks/`: holds the today, week and month lists.
    Popular,
    /// `/popular-repacks-of-the-year/`: holds the year list.
    PopularYear,
}

impl TopList {
    /// The page that carries this list.
    pub fn source(self) -> ListSource {
        match self {
            TopList::Today | TopList::Week | TopList::Month => ListSource::Popular,
            TopList::Year => ListSource::PopularYear,
        }
    }
}

impl ListSource {
    /// The path of the page on the site.
    pub fn path(self) -> &'static str {
        match self {
            ListSource::Popular => "/popular-repacks/",
            ListSource::PopularYear => "/popular-repacks-of-the-year/",
        }
    }
}

/// One ranked game in a top list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListEntry {
    /// The post's address; always a trusted site post.
    pub url: Url,
    /// The post's title, entities decoded.
    pub title: String,
}

/// Reads every top-list widget on a page, in document order.
///
/// A widget is named by its title: "today", else "week", else "month", else
/// "year" (case-insensitive). A widget with none of those is ignored. Within a
/// list the entries keep their order, repeated addresses and untrusted or
/// non-post links are dropped, and at most [`MAX_LIST_ENTRIES`] are kept.
pub fn parse_lists(html: &str) -> Vec<(TopList, Vec<ListEntry>)> {
    let (Ok(widget_sel), Ok(title_sel), Ok(link_sel)) = (
        Selector::parse("div.jetpack_top_posts_widget"),
        Selector::parse(".widgettitle"),
        Selector::parse("div.widget-grid-view-image a[href]"),
    ) else {
        return Vec::new();
    };

    let document: Html = Html::parse_document(html);
    let mut lists: Vec<(TopList, Vec<ListEntry>)> = Vec::new();
    for widget in document.select(&widget_sel) {
        let Some(title) = widget.select(&title_sel).next() else {
            continue;
        };
        let Some(list) = list_named(&text_of(title)) else {
            continue;
        };
        let mut seen: HashSet<Url> = HashSet::new();
        let mut entries: Vec<ListEntry> = Vec::new();
        for anchor in widget.select(&link_sel) {
            if entries.len() >= MAX_LIST_ENTRIES {
                break;
            }
            let Some(entry) = read_entry(anchor) else {
                continue;
            };
            if seen.insert(entry.url.clone()) {
                entries.push(entry);
            }
        }
        lists.push((list, entries));
    }
    lists
}

/// Names a list from its widget title, or `None` when it is not one we show.
fn list_named(title: &str) -> Option<TopList> {
    let lower: String = title.to_lowercase();
    if lower.contains("today") {
        Some(TopList::Today)
    } else if lower.contains("week") {
        Some(TopList::Week)
    } else if lower.contains("month") {
        Some(TopList::Month)
    } else if lower.contains("year") {
        Some(TopList::Year)
    } else {
        None
    }
}

/// Reads one anchor into an entry, or `None` when its link is not a trusted
/// post or it has no title.
fn read_entry(anchor: ElementRef) -> Option<ListEntry> {
    let url: Url = Url::parse(anchor.value().attr("href")?).ok()?;
    check_page_trusted(&url).ok()?;
    if page_kind(&url) != Some(PageKind::Post) {
        return None;
    }
    let title: String = match anchor.value().attr("title").map(str::trim) {
        Some(attr) if !attr.is_empty() => attr.to_string(),
        _ => text_of(anchor),
    };
    if title.is_empty() {
        return None;
    }
    Some(ListEntry { url, title })
}

/// The element's text with surrounding whitespace removed.
fn text_of(element: ElementRef) -> String {
    element.text().collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const POPULAR: &str = include_str!("../../tests/fixtures/browse-popular.html");
    const POPULAR_YEAR: &str = include_str!("../../tests/fixtures/browse-popular-year.html");

    fn list_of(lists: &[(TopList, Vec<ListEntry>)], which: TopList) -> &[ListEntry] {
        &lists
            .iter()
            .find(|(l, _)| *l == which)
            .expect("list present")
            .1
    }

    #[test]
    fn the_popular_page_gives_today_week_and_month() {
        let lists = parse_lists(POPULAR);
        // The site puts month in the content, week in the sidebar, today in the footer.
        let order: Vec<TopList> = lists.iter().map(|(l, _)| *l).collect();
        assert_eq!(order, [TopList::Month, TopList::Week, TopList::Today]);
        for (_, entries) in &lists {
            assert_eq!(entries.len(), 4);
        }
        let month = list_of(&lists, TopList::Month);
        assert!(
            month
                .iter()
                .all(|e| e.url.host_str() == Some("fitgirl-repacks.site"))
        );
    }

    #[test]
    fn the_year_page_gives_the_year_list() {
        let lists = parse_lists(POPULAR_YEAR);
        let year = lists.iter().find(|(l, _)| *l == TopList::Year);
        assert_eq!(year.map(|(_, e)| e.len()), Some(4));
    }

    #[test]
    fn an_entry_off_the_site_is_skipped() {
        let lists = parse_lists(POPULAR);
        let month = list_of(&lists, TopList::Month);
        assert!(
            month
                .iter()
                .all(|e| !e.url.as_str().contains("example.com"))
        );
    }

    #[test]
    fn a_repeated_entry_is_skipped() {
        let lists = parse_lists(POPULAR);
        let month = list_of(&lists, TopList::Month);
        let unique: HashSet<&Url> = month.iter().map(|e| &e.url).collect();
        assert_eq!(unique.len(), month.len());
        assert!(month.iter().all(|e| e.title != "Repeated First Entry"));
    }

    #[test]
    fn entities_in_titles_are_decoded() {
        let html = r#"<div class="jetpack_top_posts_widget"><h2 class="widgettitle">Top of the Year</h2>
            <div class="widget-grid-view-image"><a href="https://fitgirl-repacks.site/spider-man/"
            title="Marvel&#8217;s Spider-Man"><img src="x.jpg"/></a></div></div>"#;
        let lists = parse_lists(html);
        assert_eq!(lists[0].1[0].title, "Marvel\u{2019}s Spider-Man");
    }

    #[test]
    fn a_page_without_widgets_gives_no_lists() {
        assert!(parse_lists("<html></html>").is_empty());
    }

    #[test]
    fn entries_stop_at_the_cap() {
        let mut html = String::from(
            r#"<div class="jetpack_top_posts_widget"><h2 class="widgettitle">Month</h2>"#,
        );
        for n in 0..250 {
            html.push_str(&format!(
                r#"<div class="widget-grid-view-image"><a href="https://fitgirl-repacks.site/game-{n}/" title="Game {n}"></a></div>"#
            ));
        }
        html.push_str("</div>");
        let lists = parse_lists(&html);
        assert_eq!(lists[0].1.len(), MAX_LIST_ENTRIES);
    }

    #[test]
    fn ranks_follow_document_order() {
        let lists = parse_lists(POPULAR);
        let month = list_of(&lists, TopList::Month);
        assert_eq!(
            month[0].url.as_str(),
            "https://fitgirl-repacks.site/call-of-duty-modern-warfare-4/"
        );
    }
}
