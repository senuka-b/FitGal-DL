//! Turning a FitGirl post's HTML into the typed model.
//!
//! Pure: HTML text in, values out, no network. The post body is malformed HTML
//! (unclosed `<li>`, stray `</p>`), so it goes through `scraper`'s HTML5 parser.
//! The walk keeps only text, bold, lists and spoilers; every attribute, script,
//! style, frame and form is dropped on the way, so nothing unsafe can reach the
//! model. Size limits (text per node, blocks per post, spoiler depth, walk depth)
//! bound what a hostile body can cost.

use std::collections::HashMap;

use scraper::{CaseSensitivity, ElementRef, Html, Node, Selector};
use url::Url;

use super::model::{Block, PostCard, PostDetail, PostFile, Run, Section};
use crate::import::post::{post_links, post_paste_link};
use crate::links::parse_link;
use crate::repack::group_files;

/// The longest text node kept, in characters; the rest is cut.
const MAX_TEXT_CHARS: usize = 20_000;
/// The most blocks (counting those inside spoilers) kept per post.
const MAX_BLOCKS: usize = 400;
/// How many spoilers may be nested; deeper ones are dropped.
const MAX_SPOILER_DEPTH: usize = 3;
/// The most screenshots kept per post.
const MAX_SCREENSHOTS: usize = 24;
/// The most entries kept in one list of facts (genres, companies).
const MAX_FACT_ENTRIES: usize = 50;
/// How deep the walk follows nested elements before it stops.
const MAX_WALK_DEPTH: usize = 40;
/// The longest image address accepted, in bytes.
const MAX_URL_LEN: usize = 2048;
/// Where a relative address resolves when the post's own link is unusable.
const SITE_BASE: &str = "https://fitgirl-repacks.site/";
/// Hosts whose pictures are tracker badges, never a cover.
const TRACKER_BADGE_HOSTS: [&str; 1] = ["torrent-stats.info"];
/// Elements that are never read: they hold code, media or forms, not post text.
const SKIPPED: [&str; 14] = [
    "script", "style", "iframe", "form", "img", "video", "source", "noscript", "object", "embed",
    "svg", "template", "input", "button",
];
/// Elements whose text flows inside a paragraph.
const INLINE: [&str; 20] = [
    "a", "span", "em", "i", "b", "strong", "u", "s", "small", "big", "sub", "sup", "code", "font",
    "mark", "abbr", "cite", "del", "ins", "br",
];

/// Reads one post into a [`PostDetail`].
///
/// `link` is the post's address, `title_html` the rendered title (entities are
/// decoded), `date` an ISO date-time (its first 10 characters are kept) and
/// `content_html` the post body. A post that is not a game (a digest, an empty
/// body) still parses, with empty facts: check [`PostDetail::is_game`].
pub fn parse_post(link: &str, title_html: &str, date: &str, content_html: &str) -> PostDetail {
    // Relative image addresses resolve against the post; with a link that is not
    // an address, against the site. With neither, the post has no images.
    let base: Option<Url> = Url::parse(link).or_else(|_| Url::parse(SITE_BASE)).ok();
    let title: String = text_of(Html::parse_fragment(title_html).root_element());

    let fragment: Html = Html::parse_fragment(content_html);
    let root: ElementRef = fragment.root_element();
    let facts_paragraph: Option<ElementRef> = find_facts_paragraph(root);
    let facts: Facts = facts_paragraph.map(read_facts).unwrap_or_default();

    let card: PostCard = PostCard {
        url: link.to_string(),
        title,
        date: date.chars().take(10).collect(),
        cover: first_image(root, base.as_ref()).map(String::from),
        genres: facts.genres,
        company: facts.company,
        languages: facts.languages,
        original_size: facts.original_size,
        repack_size: facts.repack_size,
        selective: facts.selective,
    };

    let (sections, screenshots) = read_sections(root, facts_paragraph, base.as_ref());
    let files: Vec<PostFile> = read_files(content_html, &sections);
    PostDetail {
        card,
        sections,
        screenshots,
        files,
        has_paste: post_paste_link(content_html).is_some(),
    }
}

/// The post's real files: the `fuckingfast.co` file names folded into groups,
/// each with its note from the `Selective Download` list when there is one.
fn read_files(content_html: &str, sections: &[Section]) -> Vec<PostFile> {
    let names: Vec<String> = post_links(content_html)
        .iter()
        .filter_map(|raw| parse_link(raw).ok())
        .map(|parsed| parsed.filename().to_string())
        .collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let notes: HashMap<String, String> = selective_notes(sections);

    group_files(&name_refs)
        .into_iter()
        .map(|group| PostFile {
            note: notes.get(&note_key(&group.name)).cloned(),
            parts: u32::try_from(group.members.len()).unwrap_or(u32::MAX),
            name: group.name,
            kind: group.kind,
        })
        .collect()
}

/// The key a note is stored and looked up under: lower case, without a
/// trailing `.bin` or `.rar`. A file split into parts is one group named
/// without its extension, while the list names it `x.bin`.
fn note_key(name: &str) -> String {
    let lowered: String = name.to_lowercase();
    for ext in [".bin", ".rar"] {
        if let Some(stem) = lowered.strip_suffix(ext) {
            return stem.to_string();
        }
    }
    lowered
}

/// Notes from every `Selective Download` heading or spoiler: lower-cased file
/// name -> the text in brackets after it. Items without brackets are skipped.
fn selective_notes(sections: &[Section]) -> HashMap<String, String> {
    let mut notes: HashMap<String, String> = HashMap::new();
    for section in sections {
        let under_heading: bool = section.heading.as_deref().is_some_and(is_selective_title);
        collect_notes(&section.blocks, under_heading, &mut notes);
    }
    notes
}

/// True for the title of the list that explains the optional files.
fn is_selective_title(title: &str) -> bool {
    title.to_lowercase().contains("selective download")
}

/// Walks `blocks` (and the spoilers inside) and reads the list items found
/// where `inside` is true, or inside a spoiler titled `Selective Download`.
fn collect_notes(blocks: &[Block], inside: bool, notes: &mut HashMap<String, String>) {
    for block in blocks {
        match block {
            Block::List { items, .. } if inside => {
                for item in items {
                    let text: String = item.iter().map(|run| run.text.as_str()).collect();
                    if let Some((name, note)) = note_of(&text) {
                        notes.insert(note_key(name), note.to_string());
                    }
                }
            }
            Block::Spoiler { title, blocks } => {
                collect_notes(blocks, inside || is_selective_title(title), notes);
            }
            _ => {}
        }
    }
}

/// Splits `name (note)` into the name and the text in brackets.
fn note_of(item: &str) -> Option<(&str, &str)> {
    let (name, rest) = item.trim().split_once(char::is_whitespace)?;
    let note: &str = rest.trim().strip_prefix('(')?.strip_suffix(')')?.trim();
    (!note.is_empty()).then_some((name, note))
}

/// Reads a whole post page (the HTML the site serves at the post's address)
/// into a [`PostDetail`].
///
/// The title comes from the first `h1.entry-title`, the date from the
/// `datetime` of the first `time.entry-date`, and the body from the first
/// `div.entry-content`. A page without that body (an error page, a paste, a
/// layout the reader does not know) is `None`, not an empty post.
pub fn page_detail(url: &str, page_html: &str) -> Option<PostDetail> {
    let (Ok(body_sel), Ok(title_sel), Ok(date_sel)) = (
        Selector::parse("div.entry-content"),
        Selector::parse("h1.entry-title"),
        Selector::parse("time.entry-date"),
    ) else {
        return None;
    };
    let page: Html = Html::parse_document(page_html);
    let content: ElementRef = page.select(&body_sel).next()?;
    let title: String = page
        .select(&title_sel)
        .next()
        .map(|heading| heading.inner_html())
        .unwrap_or_default();
    let date: &str = page
        .select(&date_sel)
        .next()
        .and_then(|time| time.value().attr("datetime"))
        .unwrap_or_default();
    Some(parse_post(url, &title, date, &content.inner_html()))
}

/// Resolves an image address found in a post: against `base` when relative,
/// `http` upgraded to `https`.
///
/// Returns `None` for any other scheme (`javascript:`, `data:`, `file:`,
/// `ftp:`), an address with a user name or password, one without a host, or one
/// that is empty or absurdly long.
pub fn upgrade_image_url(raw: &str, base: &Url) -> Option<Url> {
    let raw: &str = raw.trim();
    if raw.is_empty() || raw.len() > MAX_URL_LEN {
        return None;
    }
    let mut url: Url = base.join(raw).ok()?;
    if !url.username().is_empty() || url.password().is_some() || url.host_str().is_none() {
        return None;
    }
    match url.scheme() {
        "https" => {}
        "http" => url.set_scheme("https").ok()?,
        _ => return None,
    }
    Some(url)
}

/// A child of an element: a text node or an element. Comments and the rest are
/// not passed on.
#[derive(Clone, Copy)]
enum Piece<'a> {
    Text(&'a str),
    Element(ElementRef<'a>),
}

/// The text and element children of `parent`, in order.
fn pieces<'a>(parent: ElementRef<'a>) -> impl Iterator<Item = Piece<'a>> {
    parent.children().filter_map(|child| match child.value() {
        Node::Text(text) => Some(Piece::Text(text)),
        Node::Element(_) => ElementRef::wrap(child).map(Piece::Element),
        _ => None,
    })
}

/// `text` cut to [`MAX_TEXT_CHARS`] characters.
fn limit(text: &str) -> &str {
    match text.char_indices().nth(MAX_TEXT_CHARS) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

/// Collapses every run of whitespace to one space and trims the ends.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<&str>>().join(" ")
}

/// The visible text under `el`, whitespace collapsed, skipped elements left out.
fn text_of(el: ElementRef) -> String {
    let mut raw: String = String::new();
    push_raw_text(el, &mut raw, 0);
    collapse(&raw)
}

/// Appends the text under `el` as it is written (whitespace kept).
fn push_raw_text(el: ElementRef, out: &mut String, depth: usize) {
    if depth > MAX_WALK_DEPTH || SKIPPED.contains(&el.value().name()) {
        return;
    }
    for piece in pieces(el) {
        match piece {
            Piece::Text(text) => out.push_str(limit(text)),
            Piece::Element(child) => push_raw_text(child, out, depth + 1),
        }
    }
}

/// The first usable picture under `root`: not a tracker badge, `http(s)` only.
fn first_image(root: ElementRef, base: Option<&Url>) -> Option<Url> {
    root.descendent_elements().find_map(|el| image_of(el, base))
}

/// The address of `el` if it is an `<img>` with an acceptable, non-badge source
/// that does not sit inside an element the walk skips (`template`, `form`, ...).
fn image_of(el: ElementRef, base: Option<&Url>) -> Option<Url> {
    if el.value().name() != "img" {
        return None;
    }
    let hidden: bool = el
        .ancestors()
        .filter_map(ElementRef::wrap)
        .any(|ancestor| SKIPPED.contains(&ancestor.value().name()));
    if hidden {
        return None;
    }
    let url: Url = upgrade_image_url(el.value().attr("src")?, base?)?;
    let host: &str = url.host_str()?;
    let is_badge: bool = TRACKER_BADGE_HOSTS
        .iter()
        .any(|badge| host == *badge || host.ends_with(&format!(".{badge}")));
    (!is_badge).then_some(url)
}

/// The facts read from the facts paragraph.
#[derive(Default)]
struct Facts {
    genres: Vec<String>,
    company: Option<String>,
    languages: Option<String>,
    original_size: Option<String>,
    repack_size: Option<String>,
    selective: bool,
}

/// The first `<p>` that holds `Repack Size:`, `Original Size:` or `Genres/Tags:`.
fn find_facts_paragraph(root: ElementRef) -> Option<ElementRef> {
    root.descendent_elements().find(|el| {
        el.value().name() == "p" && {
            let text: String = text_of(*el);
            ["Repack Size:", "Original Size:", "Genres/Tags:"]
                .iter()
                .any(|marker| text.contains(marker))
        }
    })
}

/// Reads the fact lines (split at `<br>`) of the facts paragraph.
fn read_facts(paragraph: ElementRef) -> Facts {
    let mut facts: Facts = Facts::default();
    for (text, anchors) in fact_lines(paragraph) {
        let Some((key, value)) = text.split_once(':') else {
            continue;
        };
        match collapse(key).to_lowercase().as_str() {
            "genres/tags" => {
                facts.genres = if anchors.is_empty() {
                    split_list(value)
                } else {
                    anchors.into_iter().take(MAX_FACT_ENTRIES).collect()
                };
            }
            "company" | "companies" => {
                let names: Vec<String> = split_list(value);
                facts.company = (!names.is_empty()).then(|| names.join(", "));
            }
            "languages" => facts.languages = clean_value(value),
            "original size" => facts.original_size = clean_value(value),
            "repack size" => {
                facts.selective = value.to_lowercase().contains("[selective download]");
                facts.repack_size = clean_value(value);
            }
            _ => {}
        }
    }
    facts
}

/// The lines of a facts paragraph: each line's text and the texts of its links.
fn fact_lines(paragraph: ElementRef) -> Vec<(String, Vec<String>)> {
    let mut lines: Vec<(String, Vec<String>)> = Vec::new();
    let mut text: String = String::new();
    let mut anchors: Vec<String> = Vec::new();
    for piece in pieces(paragraph) {
        match piece {
            Piece::Text(raw) => text.push_str(limit(raw)),
            Piece::Element(el) if el.value().name() == "br" => {
                lines.push((std::mem::take(&mut text), std::mem::take(&mut anchors)));
            }
            Piece::Element(el) => {
                let mut raw: String = String::new();
                push_raw_text(el, &mut raw, 0);
                if el.value().name() == "a" && !collapse(&raw).is_empty() {
                    anchors.push(collapse(&raw));
                }
                text.push_str(&raw);
            }
        }
    }
    lines.push((text, anchors));
    lines
}

/// Removes `[...]` marks from `text`.
fn strip_brackets(text: &str) -> String {
    let mut out: String = String::with_capacity(text.len());
    let mut depth: usize = 0;
    for c in text.chars() {
        match c {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// A fact value without its `[...]` marks and extra spaces; `None` when empty.
fn clean_value(value: &str) -> Option<String> {
    let cleaned: String = collapse(&strip_brackets(value));
    (!cleaned.is_empty()).then_some(cleaned)
}

/// A comma-separated fact value as its non-empty, cleaned entries.
fn split_list(value: &str) -> Vec<String> {
    strip_brackets(value)
        .split(',')
        .map(collapse)
        .filter(|entry| !entry.is_empty())
        .take(MAX_FACT_ENTRIES)
        .collect()
}

/// What a section's heading says to do with its content.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Keep,
    Dropped,
    Screenshots,
}

/// Walks the top-level nodes, splitting at each `<h3>`.
///
/// Returns the kept sections and the screenshot addresses.
fn read_sections<'a>(
    root: ElementRef<'a>,
    facts_paragraph: Option<ElementRef<'a>>,
    base: Option<&Url>,
) -> (Vec<Section>, Vec<String>) {
    let mut walker: Walker = Walker {
        facts_paragraph,
        budget: MAX_BLOCKS,
    };
    let mut sections: Vec<Section> = Vec::new();
    let mut screenshots: Vec<String> = Vec::new();
    let mut level: Level = Level::new(facts_paragraph);
    let mut heading: Option<String> = None;
    let mut mode: Mode = Mode::Keep;

    for piece in pieces(root) {
        if let Piece::Element(el) = piece
            && el.value().name() == "h3"
        {
            walker.flush(&mut level);
            close_section(
                &mut sections,
                heading.take(),
                std::mem::take(&mut level.blocks),
            );
            let text: String = text_of(el);
            mode = mode_for(&text);
            heading = (!text.is_empty()).then_some(text);
            continue;
        }
        match mode {
            Mode::Keep => walker.place(&mut level, piece, 0, 0),
            Mode::Screenshots => collect_screenshots(piece, base, &mut screenshots),
            Mode::Dropped => {}
        }
    }
    walker.flush(&mut level);
    close_section(&mut sections, heading, std::mem::take(&mut level.blocks));
    (sections, screenshots)
}

/// What to do with the section under a heading.
fn mode_for(heading: &str) -> Mode {
    let lowered: String = heading.to_lowercase();
    if lowered.starts_with("download mirrors") || lowered.starts_with("game updates") {
        Mode::Dropped
    } else if lowered.starts_with("screenshots") {
        Mode::Screenshots
    } else {
        Mode::Keep
    }
}

/// Keeps a section only when it has blocks.
fn close_section(sections: &mut Vec<Section>, heading: Option<String>, blocks: Vec<Block>) {
    if !blocks.is_empty() {
        sections.push(Section { heading, blocks });
    }
}

/// Adds every picture in `piece` to `screenshots` (no duplicates, capped).
fn collect_screenshots(piece: Piece, base: Option<&Url>, screenshots: &mut Vec<String>) {
    let Piece::Element(el) = piece else {
        return;
    };
    for candidate in std::iter::once(el).chain(el.descendent_elements()) {
        if screenshots.len() >= MAX_SCREENSHOTS {
            return;
        }
        if let Some(url) = image_of(candidate, base) {
            let address: String = String::from(url);
            if !screenshots.contains(&address) {
                screenshots.push(address);
            }
        }
    }
}

/// Blocks being collected at one nesting level, plus the paragraph in progress.
struct Level<'a> {
    runs: RunBuilder<'a>,
    blocks: Vec<Block>,
}

impl<'a> Level<'a> {
    fn new(skip: Option<ElementRef<'a>>) -> Level<'a> {
        Level {
            runs: RunBuilder::new(skip),
            blocks: Vec::new(),
        }
    }
}

/// Turns elements into blocks while keeping the post-wide block budget.
struct Walker<'a> {
    /// The facts paragraph: it is data for the card, not a block.
    facts_paragraph: Option<ElementRef<'a>>,
    /// Blocks that may still be added.
    budget: usize,
}

impl<'a> Walker<'a> {
    /// Adds a block unless the budget is spent.
    fn push(&mut self, level: &mut Level<'a>, block: Block) {
        if self.budget > 0 {
            self.budget -= 1;
            level.blocks.push(block);
        }
    }

    /// Ends the paragraph in progress, if it has any text.
    fn flush(&mut self, level: &mut Level<'a>) {
        let fresh: RunBuilder = RunBuilder::new(self.facts_paragraph);
        let runs: RunBuilder = std::mem::replace(&mut level.runs, fresh);
        if let Some(runs) = runs.finish() {
            self.push(level, Block::Paragraph { runs });
        }
    }

    /// Handles one node of a container: loose text and inline elements join the
    /// paragraph in progress, block elements become blocks.
    fn place(
        &mut self,
        level: &mut Level<'a>,
        piece: Piece<'a>,
        spoiler_depth: usize,
        depth: usize,
    ) {
        match piece {
            Piece::Text(text) => level.runs.text(text, false),
            Piece::Element(el) => self.place_element(level, el, spoiler_depth, depth),
        }
    }

    fn place_element(
        &mut self,
        level: &mut Level<'a>,
        el: ElementRef<'a>,
        spoiler_depth: usize,
        depth: usize,
    ) {
        let name: &str = el.value().name();
        if depth > MAX_WALK_DEPTH || SKIPPED.contains(&name) || self.facts_paragraph == Some(el) {
            return;
        }
        if INLINE.contains(&name) {
            level.runs.element(el, false, depth);
            return;
        }
        self.flush(level);
        match name {
            "p" => {
                let mut runs: RunBuilder = RunBuilder::new(self.facts_paragraph);
                runs.fill(el, false, depth);
                if let Some(runs) = runs.finish() {
                    self.push(level, Block::Paragraph { runs });
                }
            }
            "ul" | "ol" => self.list(level, el, name == "ol", depth),
            "div"
                if el
                    .value()
                    .has_class("su-spoiler", CaseSensitivity::CaseSensitive) =>
            {
                self.spoiler(level, el, spoiler_depth, depth);
            }
            _ => {
                for child in pieces(el) {
                    self.place(level, child, spoiler_depth, depth + 1);
                }
                self.flush(level);
            }
        }
    }

    /// A list: one item per `<li>`, nested lists flattened into their item.
    fn list(&mut self, level: &mut Level<'a>, el: ElementRef<'a>, ordered: bool, depth: usize) {
        let mut items: Vec<Vec<Run>> = Vec::new();
        for child in pieces(el) {
            let Piece::Element(item) = child else {
                continue;
            };
            if item.value().name() != "li" || items.len() >= MAX_BLOCKS {
                continue;
            }
            let mut runs: RunBuilder = RunBuilder::new(self.facts_paragraph);
            runs.fill(item, false, depth + 1);
            if let Some(runs) = runs.finish() {
                items.push(runs);
            }
        }
        if !items.is_empty() {
            self.push(level, Block::List { ordered, items });
        }
    }

    /// A spoiler: its title and the blocks of its content. Nesting stops at
    /// [`MAX_SPOILER_DEPTH`].
    fn spoiler(
        &mut self,
        level: &mut Level<'a>,
        el: ElementRef<'a>,
        spoiler_depth: usize,
        depth: usize,
    ) {
        if spoiler_depth >= MAX_SPOILER_DEPTH {
            return;
        }
        let with_class = |class: &str| {
            el.descendent_elements().find(|child| {
                child
                    .value()
                    .has_class(class, CaseSensitivity::CaseSensitive)
            })
        };
        let title: String = with_class("su-spoiler-title")
            .map(text_of)
            .unwrap_or_default();
        let mut inner: Level<'a> = Level::new(self.facts_paragraph);
        if let Some(content) = with_class("su-spoiler-content") {
            for child in pieces(content) {
                self.place(&mut inner, child, spoiler_depth + 1, depth + 1);
            }
        }
        self.flush(&mut inner);
        if !inner.blocks.is_empty() {
            self.push(
                level,
                Block::Spoiler {
                    title,
                    blocks: inner.blocks,
                },
            );
        }
    }
}

/// Collects the text of one paragraph as runs: whitespace collapsed, `<br>` as
/// a `\n`, bold kept.
struct RunBuilder<'a> {
    /// The facts paragraph: data for the card, never text, even when it sits
    /// inside an inline element.
    skip: Option<ElementRef<'a>>,
    runs: Vec<Run>,
    /// Nothing written yet on this line, so a space is not wanted.
    at_line_start: bool,
    /// Whitespace was seen; a space is written before the next word.
    space_pending: bool,
}

impl<'a> RunBuilder<'a> {
    fn new(skip: Option<ElementRef<'a>>) -> RunBuilder<'a> {
        RunBuilder {
            skip,
            runs: Vec::new(),
            at_line_start: true,
            space_pending: false,
        }
    }

    /// Appends `text` to the last run when it has the same style, else starts a run.
    fn append(&mut self, text: &str, bold: bool) {
        match self.runs.last_mut() {
            Some(last) if last.bold == bold => last.text.push_str(text),
            _ => self.runs.push(Run {
                text: text.to_string(),
                bold,
            }),
        }
    }

    /// Adds a text node.
    fn text(&mut self, raw: &str, bold: bool) {
        let raw: &str = limit(raw);
        if raw.starts_with(char::is_whitespace) {
            self.space_pending = true;
        }
        let mut words = raw.split_whitespace().peekable();
        while let Some(word) = words.next() {
            if self.space_pending && !self.at_line_start {
                // The space belongs to the text before it, whatever its style.
                let last_bold: bool = self.runs.last().is_some_and(|run| run.bold);
                self.append(" ", last_bold);
            }
            self.space_pending = false;
            self.at_line_start = false;
            self.append(word, bold);
            if words.peek().is_some() {
                self.space_pending = true;
            }
        }
        if raw.ends_with(char::is_whitespace) {
            self.space_pending = true;
        }
    }

    /// Adds a `<br>` as a `\n`, unless the line is still empty. A doubled `<br>`
    /// therefore gives one line break, not a blank line.
    fn line_break(&mut self) {
        if self.at_line_start {
            return;
        }
        if let Some(last) = self.runs.last_mut() {
            let kept: usize = last.text.trim_end_matches(' ').len();
            last.text.truncate(kept);
        }
        self.append("\n", false);
        self.at_line_start = true;
        self.space_pending = false;
    }

    /// Adds an element: `<br>` breaks the line, `<b>` and `<strong>` are bold,
    /// block-like elements inside a paragraph (a nested list) only separate
    /// their text with a space, anything else contributes its text.
    fn element(&mut self, el: ElementRef<'a>, bold: bool, depth: usize) {
        let name: &str = el.value().name();
        if depth > MAX_WALK_DEPTH || SKIPPED.contains(&name) || self.skip == Some(el) {
            return;
        }
        if name == "br" {
            self.line_break();
            return;
        }
        let is_inline: bool = INLINE.contains(&name);
        if !is_inline {
            self.space_pending = true;
        }
        self.fill(el, bold || name == "b" || name == "strong", depth);
        if !is_inline {
            self.space_pending = true;
        }
    }

    /// Adds everything inside `el`.
    fn fill(&mut self, el: ElementRef<'a>, bold: bool, depth: usize) {
        for piece in pieces(el) {
            match piece {
                Piece::Text(text) => self.text(text, bold),
                Piece::Element(child) => self.element(child, bold, depth + 1),
            }
        }
    }

    /// The finished runs without trailing whitespace; `None` when there is no text.
    fn finish(mut self) -> Option<Vec<Run>> {
        while let Some(last) = self.runs.last_mut() {
            let kept: usize = last.text.trim_end().len();
            last.text.truncate(kept);
            if !last.text.is_empty() {
                break;
            }
            self.runs.pop();
        }
        self.runs.retain(|run| !run.text.is_empty());
        (!self.runs.is_empty()).then_some(self.runs)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use url::Url;

    use super::*;
    use crate::browse::model::{Block, PostDetail};
    use crate::repack::FileKind;

    const FIXTURE: &str = include_str!("../../tests/fixtures/browse-search.json");
    const SITE: &str = "https://fitgirl-repacks.site/x/";

    /// Parses post `index` of the fixture (0 digest, 1 REKA, 2 Witcher 3).
    fn fixture_post(index: usize) -> PostDetail {
        let posts: Value = serde_json::from_str(FIXTURE).unwrap();
        let post: &Value = &posts[index];
        parse_post(
            post["link"].as_str().unwrap(),
            post["title"]["rendered"].as_str().unwrap(),
            post["date"].as_str().unwrap(),
            post["content"]["rendered"].as_str().unwrap(),
        )
    }

    /// Parses a hand-written content fragment.
    fn parse(content: &str) -> PostDetail {
        parse_post(SITE, "Title", "2026-01-01T00:00:00", content)
    }

    fn count_blocks(blocks: &[Block]) -> usize {
        blocks
            .iter()
            .map(|block| match block {
                Block::Spoiler { blocks, .. } => 1 + count_blocks(blocks),
                _ => 1,
            })
            .sum()
    }

    fn spoiler_depth(blocks: &[Block]) -> usize {
        blocks
            .iter()
            .map(|block| match block {
                Block::Spoiler { blocks, .. } => 1 + spoiler_depth(blocks),
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }

    fn all_blocks(detail: &PostDetail) -> Vec<&Block> {
        detail.sections.iter().flat_map(|s| &s.blocks).collect()
    }

    #[test]
    fn the_digest_post_is_not_a_game() {
        assert!(!fixture_post(0).is_game());
        assert!(fixture_post(1).is_game());
    }

    #[test]
    fn reka_card_has_every_fact() {
        let card = fixture_post(1).card;
        assert_eq!(
            card.company.as_deref(),
            Some("Fireshine Games, Shochiku, Emberstorm Entertainment")
        );
        assert_eq!(card.company.unwrap().split(", ").count(), 3);
        assert_eq!(card.original_size.as_deref(), Some("3.6 GB"));
        assert_eq!(card.repack_size.as_deref(), Some("1.2 GB"));
        assert_eq!(card.languages.as_deref(), Some("RUS/ENG/MULTI9"));
        assert_eq!(card.genres, ["Adventure", "Third-person", "3D"]);
        assert!(!card.selective);
        assert_eq!(card.date.len(), 10);
        assert!(card.date.starts_with("2026-"));
        assert_eq!(card.url, "https://fitgirl-repacks.site/reka/");
        assert!(card.cover.unwrap().starts_with("https://i3.imageban.ru/"));
    }

    #[test]
    fn witcher_card_is_selective_with_seven_genres() {
        let card = fixture_post(2).card;
        assert_eq!(card.repack_size.as_deref(), Some("from 37.3 GB"));
        assert_eq!(card.original_size.as_deref(), Some("95.8 GB"));
        assert_eq!(card.company.as_deref(), Some("CD PROJEKT RED"));
        assert_eq!(card.genres.len(), 7);
        assert!(card.selective);
    }

    #[test]
    fn witcher_files_and_paste_match_the_import_reader() {
        let detail = fixture_post(2);
        assert_eq!(detail.files.len(), 1);
        assert_eq!(detail.files[0].kind, FileKind::Main);
        assert_eq!(detail.files[0].parts, 4);
        assert!(detail.has_paste);
        let reka = fixture_post(1);
        assert_eq!(reka.files.len(), 1);
        assert_eq!(reka.files[0].parts, 1);
        assert!(!reka.has_paste);
    }

    /// A post body with two optional files, a two-part main file and a
    /// `Selective Download` spoiler listing them.
    fn selective_post(bonus_in_list: &str) -> PostDetail {
        let tag = "_--_fitgirl-repacks.site_--_";
        let body = format!(
            "<p><a href=\"https://fuckingfast.co/a#fg-optional-bonus-content.bin\">one</a></p>\
             <p><a href=\"https://fuckingfast.co/b#fg-optional-czech.bin\">two</a></p>\
             <p><a href=\"https://fuckingfast.co/c#G{tag}.part01.rar\">three</a></p>\
             <p><a href=\"https://fuckingfast.co/d#G{tag}.part02.rar\">four</a></p>\
             <div class=\"su-spoiler\"><div class=\"su-spoiler-title\">Selective Download</div>\
             <div class=\"su-spoiler-content\"><ul>\
             <li>{bonus_in_list}\
             <li>&#8212;&#8211; Languages with voiceovers\
             <li>fg-optional-czech.bin</ul></div></div>"
        );
        parse(&body)
    }

    #[test]
    fn selective_download_notes_attach_to_files() {
        let detail = selective_post("fg-optional-bonus-content.bin (OSTs, ArtBook, Comic, Guide)");
        assert_eq!(detail.files.len(), 3);
        let bonus = &detail.files[0];
        assert_eq!(bonus.kind, FileKind::Optional);
        assert_eq!(bonus.note.as_deref(), Some("OSTs, ArtBook, Comic, Guide"));
        let czech = &detail.files[1];
        assert_eq!(czech.note, None);
        let main = &detail.files[2];
        assert_eq!(main.kind, FileKind::Main);
        assert_eq!(main.parts, 2);
        assert_eq!(main.note, None);
    }

    #[test]
    fn notes_match_case_insensitively() {
        let detail = selective_post("FG-Optional-Bonus-Content.BIN (x)");
        assert_eq!(detail.files[0].note.as_deref(), Some("x"));
    }

    /// A real post: the `Selective Download` spoiler follows `Repack Features`
    /// and the list has `&#8212;&#8211;` separator items.
    #[test]
    fn real_post_selective_notes_reach_the_files() {
        let body = include_str!("../../tests/fixtures/post-tlou-selective.html");
        let detail = parse(body);
        let note = |name: &str| {
            detail
                .files
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case(name))
                .and_then(|f| f.note.clone())
        };
        assert_eq!(
            note("fg-optional-credits-and-bts"),
            Some("Credits & Behind the Scenes videos".to_string()),
            "{:?}",
            detail.files
        );
        assert_eq!(
            note("fg-optional-bonus-content.bin"),
            Some("OSTs, ArtBook, Comic, Guide".to_string())
        );
        assert_eq!(note("fg-optional-french.bin"), None);
    }

    #[test]
    fn torrent_and_updates_sections_are_dropped() {
        for index in [1, 2] {
            let detail = fixture_post(index);
            for section in &detail.sections {
                let heading: String = section.heading.clone().unwrap_or_default();
                assert!(!heading.starts_with("Download Mirrors"), "{heading}");
                assert!(!heading.starts_with("Game Updates"), "{heading}");
            }
            let json: String = serde_json::to_string(&detail).unwrap();
            for gone in ["1337x", "ElAmigos", "filecrypt", "Tapochek", "magnet"] {
                assert!(!json.contains(gone), "{gone}");
            }
        }
    }

    #[test]
    fn the_facts_paragraph_leaves_no_block_behind() {
        let detail = fixture_post(1);
        let json: String = serde_json::to_string(&detail.sections).unwrap();
        assert!(!json.contains("Repack Size"));
        assert!(!json.contains("Genres/Tags"));
        let headings: Vec<Option<&str>> = detail
            .sections
            .iter()
            .map(|s| s.heading.as_deref())
            .collect();
        assert_eq!(headings, [Some("Repack Features")]);
    }

    #[test]
    fn screenshots_are_https_thumbnails() {
        let detail = fixture_post(2);
        assert!(detail.screenshots.len() >= 2);
        assert!(detail.screenshots.len() <= 24);
        for shot in &detail.screenshots {
            assert!(shot.starts_with("https://s01.riotpixels.net/"), "{shot}");
        }
    }

    #[test]
    fn the_description_spoiler_keeps_its_paragraphs_and_list() {
        let detail = fixture_post(2);
        let spoiler = all_blocks(&detail)
            .into_iter()
            .find_map(|block| match block {
                Block::Spoiler { title, blocks } if title == "Game Description" => Some(blocks),
                _ => None,
            })
            .unwrap();
        let paragraphs = spoiler
            .iter()
            .filter(|b| matches!(b, Block::Paragraph { .. }))
            .count();
        assert!(paragraphs >= 3, "{paragraphs}");
        let items = spoiler
            .iter()
            .find_map(|block| match block {
                Block::List { items, ordered } => Some((items, *ordered)),
                _ => None,
            })
            .unwrap();
        assert!(items.0.len() >= 5);
        assert!(!items.1);
        // The opening line is bold and ends in a line break before the text.
        match &spoiler[0] {
            Block::Paragraph { runs } => {
                assert!(runs[0].bold);
                assert!(runs[0].text.starts_with("THE MOST AWARDED"));
                assert!(runs.iter().any(|run| run.text.starts_with('\n')));
            }
            other => panic!("expected a paragraph, got {other:?}"),
        }
    }

    #[test]
    fn title_entities_are_decoded() {
        assert_eq!(
            fixture_post(1).card.title,
            "REKA: Deluxe Edition \u{2013} v1.0.21 + Bonus OST"
        );
        let detail = parse_post(SITE, "<b>A &amp; B</b> &#8211; C", "2026-01-01", "");
        assert_eq!(detail.card.title, "A & B \u{2013} C");
    }

    #[test]
    fn tracker_badge_is_not_the_cover() {
        let detail = parse(
            r#"<p><img src="https://torrent-stats.info/a/b.png"><img src="//i1.imageban.ru/c.jpg"></p>"#,
        );
        assert_eq!(
            detail.card.cover.as_deref(),
            Some("https://i1.imageban.ru/c.jpg")
        );
    }

    #[test]
    fn hostile_markup_leaves_no_trace() {
        let detail = parse(
            r#"<script>alert(1)</script><style>.x{color:red}</style>
<iframe src="https://evil.test/frame"></iframe>
<h3>Head<script>alert(9)</script></h3>
<p onclick="boom()">hello <a href="javascript:alert(2)">link</a>
<img src="javascript:alert(3)" onerror="boom()"><img src="data:image/png;base64,AAAA">
<form action="https://evil.test"><input value="secret"></form></p>"#,
        );
        let json: String = serde_json::to_string(&detail).unwrap();
        for bad in [
            "script",
            "alert",
            "style",
            "iframe",
            "onclick",
            "onerror",
            "javascript",
            "data:",
            "boom",
            "evil",
            "secret",
            "color",
        ] {
            assert!(!json.contains(bad), "{bad} in {json}");
        }
        assert!(json.contains("hello link"));
        assert_eq!(detail.card.cover, None);
    }

    #[test]
    fn nesting_deeper_than_the_walk_limit_is_dropped() {
        let nest =
            |levels: usize| format!("{}deep{}", "<div>".repeat(levels), "</div>".repeat(levels));
        let shallow = serde_json::to_string(&parse(&nest(20))).unwrap();
        assert!(shallow.contains("deep"));
        let deep = serde_json::to_string(&parse(&nest(100))).unwrap();
        assert!(!deep.contains("deep"));
    }

    fn all_blocks_owned(detail: &PostDetail) -> Vec<Block> {
        all_blocks(detail).into_iter().cloned().collect()
    }

    #[test]
    fn spoiler_nesting_stops_at_depth_three() {
        let mut html = String::new();
        for level in 0..6 {
            html.push_str(&format!(
                r#"<div class="su-spoiler"><div class="su-spoiler-title">L{level}</div><div class="su-spoiler-content"><p>text {level}</p>"#
            ));
        }
        html.push_str(&"</div></div>".repeat(6));
        let detail = parse(&html);
        let blocks = all_blocks_owned(&detail);
        assert_eq!(spoiler_depth(&blocks), 3);
        let json: String = serde_json::to_string(&detail).unwrap();
        assert!(json.contains("text 2"));
        assert!(!json.contains("text 3"));
    }

    #[test]
    fn a_huge_text_node_is_cut() {
        let detail = parse(&format!("<p>{}</p>", "a".repeat(30_000)));
        match all_blocks(&detail)[0] {
            Block::Paragraph { runs } => {
                let chars: usize = runs.iter().map(|run| run.text.chars().count()).sum();
                assert_eq!(chars, 20_000);
            }
            other => panic!("expected a paragraph, got {other:?}"),
        }
    }

    #[test]
    fn blocks_are_capped_at_400() {
        let detail = parse(&"<p>x</p>".repeat(500));
        assert_eq!(count_blocks(&all_blocks_owned(&detail)), 400);
    }

    #[test]
    fn runs_keep_bold_line_breaks_and_collapse_whitespace() {
        let detail = parse("<p>one   two <b>three</b><br>\nfour <span>five</span></p>");
        match all_blocks(&detail)[0] {
            Block::Paragraph { runs } => {
                let joined: String = runs.iter().map(|run| run.text.as_str()).collect();
                assert_eq!(joined, "one two three\nfour five");
                assert!(runs.iter().any(|run| run.bold && run.text == "three"));
            }
            other => panic!("expected a paragraph, got {other:?}"),
        }
    }

    #[test]
    fn lists_flatten_nested_lists_into_their_item() {
        let detail = parse("<ol><li>a<ul><li>b</ul><li>c</ol>");
        match all_blocks(&detail)[0] {
            Block::List { ordered, items } => {
                assert!(*ordered);
                assert_eq!(items.len(), 2);
                assert_eq!(items[0][0].text, "a b");
            }
            other => panic!("expected a list, got {other:?}"),
        }
    }

    #[test]
    fn upgrade_image_url_rules() {
        let base: Url = Url::parse("https://fitgirl-repacks.site/post/").unwrap();
        let ok = |raw: &str| upgrade_image_url(raw, &base).map(|url| url.to_string());
        assert_eq!(
            ok("/wp-content/a.png").as_deref(),
            Some("https://fitgirl-repacks.site/wp-content/a.png")
        );
        assert_eq!(
            ok("b.png").as_deref(),
            Some("https://fitgirl-repacks.site/post/b.png")
        );
        assert_eq!(
            ok("http://s01.riotpixels.net/x.jpg").as_deref(),
            Some("https://s01.riotpixels.net/x.jpg")
        );
        assert_eq!(
            ok("https://i1.imageban.ru/x.jpg").as_deref(),
            Some("https://i1.imageban.ru/x.jpg")
        );
        assert_eq!(ok("https://user:pw@example.com/x.png"), None);
        assert_eq!(ok("https://user@example.com/x.png"), None);
        assert_eq!(ok("javascript:alert(1)"), None);
        assert_eq!(ok("data:image/png;base64,AAAA"), None);
        assert_eq!(ok("file:///etc/passwd"), None);
        assert_eq!(ok("ftp://example.com/x.png"), None);
        assert_eq!(ok(""), None);
        assert_eq!(
            ok(&format!("https://example.com/{}", "a".repeat(3000))),
            None
        );
    }

    #[test]
    fn screenshots_are_capped_at_24_and_deduplicated() {
        let mut html = String::from("<h3>Screenshots (Click to enlarge)</h3><p>");
        for index in (0..5).chain(0..30).chain(0..5) {
            html.push_str(&format!(r#"<img src="https://shots.example/{index}.jpg">"#));
        }
        html.push_str("</p>");
        let shots = parse(&html).screenshots;
        assert_eq!(shots.len(), 24);
        let mut unique = shots.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 24);
        assert_eq!(shots[0], "https://shots.example/0.jpg");
    }

    #[test]
    fn an_empty_heading_starts_a_section_without_a_title() {
        let detail = parse("<h3></h3><p>x</p>");
        assert_eq!(detail.sections.len(), 1);
        assert_eq!(detail.sections[0].heading, None);
    }

    #[test]
    fn empty_content_gives_an_empty_non_game_post() {
        let detail = parse("");
        assert!(!detail.is_game());
        assert!(detail.sections.is_empty());
        assert!(detail.screenshots.is_empty());
        assert!(detail.files.is_empty());
        assert!(!detail.has_paste);
        assert_eq!(detail.card.cover, None);
    }

    #[test]
    fn a_multibyte_text_node_is_cut_on_a_char_boundary() {
        let detail = parse(&format!("<p>{}</p>", "\u{e9}".repeat(20_001)));
        match all_blocks(&detail)[0] {
            Block::Paragraph { runs } => {
                let text: String = runs.iter().map(|run| run.text.as_str()).collect();
                assert_eq!(text.chars().count(), 20_000);
                assert!(text.chars().all(|c| c == '\u{e9}'));
            }
            other => panic!("expected a paragraph, got {other:?}"),
        }
    }

    #[test]
    fn pictures_inside_skipped_elements_are_ignored() {
        let detail = parse(
            r#"<form><img src="https://bad.example/form.jpg"></form>
<template><img src="https://bad.example/template.jpg"></template>
<video><img src="https://bad.example/video.jpg"></video>
<object><img src="https://bad.example/object.jpg"></object>
<p><img src="https://good.example/ok.jpg"></p>
<h3>Screenshots</h3>
<form><img src="https://bad.example/shot.jpg"></form>
<p><img src="https://good.example/shot.jpg"></p>"#,
        );
        assert_eq!(
            detail.card.cover.as_deref(),
            Some("https://good.example/ok.jpg")
        );
        assert_eq!(detail.screenshots, ["https://good.example/shot.jpg"]);
    }

    #[test]
    fn a_facts_paragraph_inside_an_inline_element_is_not_a_block() {
        let detail = parse("<span><p>Repack Size: <b>1.2 GB</b></p></span><p>after</p>");
        assert_eq!(detail.card.repack_size.as_deref(), Some("1.2 GB"));
        let json: String = serde_json::to_string(&detail.sections).unwrap();
        assert!(!json.contains("Repack Size"));
        assert!(!json.contains("1.2 GB"));
        assert!(json.contains("after"));
    }

    const POST_PAGE: &str = include_str!("../../tests/fixtures/post-page.html");

    #[test]
    fn page_detail_reads_title_date_and_facts_from_a_post_page() {
        let detail = page_detail("https://fitgirl-repacks.site/cyberpunk-2077/", POST_PAGE)
            .expect("the fixture has an entry-content");
        assert_eq!(
            detail.card.title,
            "Cyberpunk 2077: Ultimate Edition \u{2013} v2.5 + All DLCs + Bonus Content + REDmod"
        );
        assert_eq!(detail.card.date, "2026-10-25");
        assert_eq!(detail.card.repack_size.as_deref(), Some("from 49.5 GB"));
        assert_eq!(detail.card.original_size.as_deref(), Some("140.3 GB"));
        assert_eq!(
            detail.card.cover.as_deref(),
            Some("https://i1.imageban.ru/out/2023/12/07/4045364e148cf4383f193e18b5bf405c.jpg")
        );
        assert_eq!(detail.files.len(), 1);
        assert_eq!(detail.files[0].parts, 2);
    }

    #[test]
    fn a_page_without_entry_content_has_no_detail() {
        let page = "<html><body><h1 class=\"entry-title\">Hi</h1><p>nothing</p></body></html>";
        assert!(page_detail(SITE, page).is_none());
    }
}
