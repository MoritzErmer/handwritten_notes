//! Renders markdown source of text strokes into display text with ranged text attributes,
//! similar to the reading view in Obsidian.

// Imports
use super::textstroke::{FontStyle, RangedTextAttribute, TextAttribute, TextStyle};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use rnote_compose::Color;

const BULLET_MARKERS: [&str; 3] = ["• ", "◦ ", "▪ "];
const LIST_CONTINUATION: &str = "    ";
const QUOTE_PREFIX: &str = "▍ ";
const RULE_TEXT: &str = "────────────────────";
const MONOSPACE_FAMILY: &str = "monospace";

fn link_color() -> Color {
    Color::new(0.10, 0.37, 0.71, 1.0)
}

fn code_color() -> Color {
    Color::new(0.75, 0.11, 0.16, 1.0)
}

fn muted_color() -> Color {
    Color::new(0.37, 0.36, 0.39, 1.0)
}

fn heading_scale(level: HeadingLevel) -> f64 {
    match level {
        HeadingLevel::H1 => 1.8,
        HeadingLevel::H2 => 1.5,
        HeadingLevel::H3 => 1.3,
        HeadingLevel::H4 => 1.15,
        HeadingLevel::H5 => 1.05,
        HeadingLevel::H6 => 1.0,
    }
}

#[derive(Debug, Clone)]
struct Container {
    /// Prefix on every line except the first one of the container.
    continuation: &'static str,
    /// Whether the prefix should be drawn muted (block quotes).
    muted: bool,
}

#[derive(Debug, Clone, Copy)]
enum ListKind {
    Bullet,
    Ordered(u64),
}

struct Renderer<'a> {
    source: &'a str,
    base: &'a TextStyle,
    out: String,
    attrs: Vec<RangedTextAttribute>,
    open: Vec<(usize, Vec<TextAttribute>)>,
    containers: Vec<Container>,
    lists: Vec<ListKind>,
    /// Marker replacing the prefix of the innermost container on the next line start (list bullets).
    pending_marker: Option<String>,
    at_line_start: bool,
    /// Source offset of the end of the last finished top-level block.
    last_block_end: Option<usize>,
    table_cell_index: usize,
}

impl<'a> Renderer<'a> {
    fn new(source: &'a str, base: &'a TextStyle) -> Self {
        Self {
            source,
            base,
            out: String::with_capacity(source.len()),
            attrs: Vec::new(),
            open: Vec::new(),
            containers: Vec::new(),
            lists: Vec::new(),
            pending_marker: None,
            at_line_start: true,
            last_block_end: None,
            table_cell_index: 0,
        }
    }

    fn push_attrs(&mut self, attrs: Vec<TextAttribute>) {
        self.open.push((self.out.len(), attrs));
    }

    fn pop_attrs(&mut self) {
        if let Some((start, attrs)) = self.open.pop() {
            self.add_attrs(start, attrs);
        }
    }

    fn add_attrs(&mut self, start: usize, attrs: Vec<TextAttribute>) {
        let end = self.out.len();
        if end <= start {
            return;
        }
        for attribute in attrs {
            self.attrs.push(RangedTextAttribute {
                range: start..end,
                attribute,
            });
        }
    }

    fn write_prefix(&mut self) {
        let n = self.containers.len();
        for i in 0..n {
            let container = self.containers[i].clone();
            let start = self.out.len();
            if i + 1 == n
                && let Some(marker) = self.pending_marker.take()
            {
                self.out.push_str(&marker);
                continue;
            }
            if container.muted {
                self.out.push_str(QUOTE_PREFIX);
                self.add_attrs(start, vec![TextAttribute::TextColor(muted_color())]);
            } else {
                self.out.push_str(container.continuation);
            }
        }
        self.at_line_start = false;
    }

    fn newline(&mut self) {
        self.out.push('\n');
        self.at_line_start = true;
    }

    fn ensure_line_start(&mut self) {
        if !self.at_line_start {
            self.newline();
        }
    }

    fn write(&mut self, text: &str) {
        let mut first = true;
        for segment in text.split('\n') {
            if !first {
                if self.at_line_start {
                    // an empty line: still keep the container prefixes visible
                    self.write_prefix();
                }
                self.newline();
            }
            first = false;
            if segment.is_empty() {
                continue;
            }
            if self.at_line_start {
                self.write_prefix();
            }
            self.out.push_str(segment);
        }
    }

    fn start_block(&mut self, source_start: usize) {
        if self.out.is_empty() && self.last_block_end.is_none() {
            return;
        }
        self.ensure_line_start();
        // Keep blank lines between top-level blocks like they were written in the source.
        if self.containers.is_empty()
            && let Some(prev_end) = self.last_block_end
            && prev_end <= source_start
        {
            let between = &self.source[prev_end..source_start];
            let total_newlines = between.matches('\n').count()
                + usize::from(self.source[..prev_end].ends_with('\n'));
            for _ in 1..total_newlines {
                self.newline();
            }
        }
    }

    fn end_block(&mut self, source_end: usize) {
        if self.containers.is_empty() {
            self.last_block_end = Some(source_end);
        }
    }

    fn render(mut self) -> (String, Vec<RangedTextAttribute>) {
        let options = Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_TABLES
            | Options::ENABLE_GFM;
        let source = self.source;
        let parser = Parser::new_ext(source, options).into_offset_iter();

        for (event, range) in parser {
            match event {
                Event::Start(tag) => self.start_tag(tag, range.start),
                Event::End(tag) => self.end_tag(tag, range.end),
                Event::Text(text) => self.write(&text),
                Event::Code(code) => {
                    if self.at_line_start {
                        self.write_prefix();
                    }
                    let start = self.out.len();
                    self.out.push_str(&code);
                    self.add_attrs(
                        start,
                        vec![
                            TextAttribute::FontFamily(String::from(MONOSPACE_FAMILY)),
                            TextAttribute::TextColor(code_color()),
                        ],
                    );
                }
                Event::InlineMath(math) | Event::DisplayMath(math) => self.write(&math),
                Event::Html(html) | Event::InlineHtml(html) => self.write(&html),
                Event::FootnoteReference(name) => self.write(&format!("[{name}]")),
                Event::SoftBreak | Event::HardBreak => self.newline(),
                Event::Rule => {
                    self.start_block(range.start);
                    let start = self.out.len();
                    self.write(RULE_TEXT);
                    self.add_attrs(start, vec![TextAttribute::TextColor(muted_color())]);
                    self.end_block(range.end);
                }
                Event::TaskListMarker(checked) => {
                    let marker = if checked { "☑ " } else { "☐ " };
                    if self.pending_marker.is_some() {
                        self.pending_marker = Some(String::from(marker));
                    } else {
                        self.write(marker);
                    }
                }
            }
        }

        // Close anything left open
        while !self.open.is_empty() {
            self.pop_attrs();
        }

        // Trailing line breaks only add empty space
        let trimmed_len = self.out.trim_end_matches('\n').len();
        self.out.truncate(trimmed_len);
        for attr in self.attrs.iter_mut() {
            attr.range.end = attr.range.end.min(trimmed_len);
            attr.range.start = attr.range.start.min(attr.range.end);
        }
        self.attrs.retain(|attr| !attr.range.is_empty());

        (self.out, self.attrs)
    }

    fn start_tag(&mut self, tag: Tag, source_start: usize) {
        match tag {
            Tag::Paragraph => self.start_block(source_start),
            Tag::Heading { level, .. } => {
                self.start_block(source_start);
                self.push_attrs(vec![
                    TextAttribute::FontWeight(700),
                    TextAttribute::FontSize(self.base.font_size * heading_scale(level)),
                ]);
            }
            Tag::BlockQuote(_) => {
                self.start_block(source_start);
                self.containers.push(Container {
                    continuation: QUOTE_PREFIX,
                    muted: true,
                });
                self.push_attrs(vec![TextAttribute::TextColor(muted_color())]);
            }
            Tag::CodeBlock(_) => {
                self.start_block(source_start);
                self.push_attrs(vec![TextAttribute::FontFamily(String::from(
                    MONOSPACE_FAMILY,
                ))]);
            }
            Tag::List(first_number) => {
                if self.lists.is_empty() {
                    self.start_block(source_start);
                } else {
                    self.ensure_line_start();
                }
                self.lists.push(match first_number {
                    Some(n) => ListKind::Ordered(n),
                    None => ListKind::Bullet,
                });
            }
            Tag::Item => {
                self.ensure_line_start();
                let depth = self.lists.len().saturating_sub(1);
                let marker = match self.lists.last_mut() {
                    Some(ListKind::Ordered(n)) => {
                        let marker = format!("{n}. ");
                        *n += 1;
                        marker
                    }
                    _ => String::from(BULLET_MARKERS[depth % BULLET_MARKERS.len()]),
                };
                self.containers.push(Container {
                    continuation: LIST_CONTINUATION,
                    muted: false,
                });
                self.pending_marker = Some(marker);
            }
            Tag::Emphasis => self.push_attrs(vec![TextAttribute::Style(FontStyle::Italic)]),
            Tag::Strong => self.push_attrs(vec![TextAttribute::FontWeight(700)]),
            Tag::Strikethrough => self.push_attrs(vec![TextAttribute::Strikethrough(true)]),
            Tag::Link { .. } => self.push_attrs(vec![
                TextAttribute::Underline(true),
                TextAttribute::TextColor(link_color()),
            ]),
            Tag::Image { .. } => self.push_attrs(vec![TextAttribute::TextColor(muted_color())]),
            Tag::Table(_) => self.start_block(source_start),
            Tag::TableHead => {
                self.ensure_line_start();
                self.table_cell_index = 0;
                self.push_attrs(vec![TextAttribute::FontWeight(700)]);
            }
            Tag::TableRow => {
                self.ensure_line_start();
                self.table_cell_index = 0;
            }
            Tag::TableCell => {
                if self.table_cell_index > 0 {
                    let start = self.out.len();
                    self.write("  │  ");
                    self.add_attrs(start, vec![TextAttribute::TextColor(muted_color())]);
                }
                self.table_cell_index += 1;
            }
            Tag::FootnoteDefinition(name) => {
                self.start_block(source_start);
                self.write(&format!("[{name}]: "));
            }
            Tag::HtmlBlock
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_)
            | Tag::Superscript
            | Tag::Subscript => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd, source_end: usize) {
        match tag {
            TagEnd::Paragraph => self.end_block(source_end),
            TagEnd::Heading(_) => {
                self.pop_attrs();
                self.end_block(source_end);
            }
            TagEnd::BlockQuote(_) => {
                self.pop_attrs();
                self.containers.pop();
                self.end_block(source_end);
            }
            TagEnd::CodeBlock => {
                self.pop_attrs();
                self.end_block(source_end);
            }
            TagEnd::List(_) => {
                self.lists.pop();
                self.end_block(source_end);
            }
            TagEnd::Item => {
                // An empty item still shows its marker
                if self.pending_marker.is_some() {
                    self.write_prefix();
                }
                self.containers.pop();
            }
            TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image
            | TagEnd::TableHead => self.pop_attrs(),
            TagEnd::Table => self.end_block(source_end),
            TagEnd::FootnoteDefinition => self.end_block(source_end),
            TagEnd::TableRow
            | TagEnd::TableCell
            | TagEnd::HtmlBlock
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_)
            | TagEnd::Superscript
            | TagEnd::Subscript => {}
        }
    }
}

/// Render markdown source into the text that is displayed and a text style that carries the formatting.
///
/// The ranged attributes of the given base style are dropped, because their ranges refer to the source.
pub fn render(source: &str, base: &TextStyle) -> (String, TextStyle) {
    let (text, attrs) = Renderer::new(source, base).render();
    let mut style = base.clone();
    style.ranged_text_attributes = attrs;
    (text, style)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(source: &str) -> String {
        render(source, &TextStyle::default()).0
    }

    #[test]
    fn headings_and_emphasis() {
        let (out, style) = render("# Titel\nein **fetter** Text", &TextStyle::default());
        assert_eq!(out, "Titel\nein fetter Text");
        assert!(style.ranged_text_attributes.iter().any(|a| a.range == (0..5)
            && matches!(a.attribute, TextAttribute::FontSize(s) if s > TextStyle::FONT_SIZE_DEFAULT)));
        let bold = out.find("fetter").unwrap();
        assert!(
            style
                .ranged_text_attributes
                .iter()
                .any(|a| a.range == (bold..bold + 6)
                    && matches!(a.attribute, TextAttribute::FontWeight(700)))
        );
    }

    #[test]
    fn keeps_line_breaks_and_blank_lines() {
        assert_eq!(text("a\nb\n\nc"), "a\nb\n\nc");
        assert_eq!(text("a\n\n\n\nc"), "a\n\n\n\nc");
        assert_eq!(text("# T\ntext"), "T\ntext");
        assert_eq!(text("# T\n\ntext"), "T\n\ntext");
    }

    #[test]
    fn lists_and_tasks() {
        assert_eq!(text("- eins\n- zwei"), "• eins\n• zwei");
        assert_eq!(text("1. eins\n2. zwei"), "1. eins\n2. zwei");
        assert_eq!(text("- [ ] offen\n- [x] fertig"), "☐ offen\n☑ fertig");
        assert_eq!(text("- a\n  - b"), "• a\n    ◦ b");
    }

    #[test]
    fn quotes_code_and_rules() {
        assert_eq!(text("> zitat\n> weiter"), "▍ zitat\n▍ weiter");
        assert_eq!(text("```\nlet x = 1;\n```"), "let x = 1;");
        assert_eq!(text("a\n\n---\n\nb"), format!("a\n\n{RULE_TEXT}\n\nb"));
        assert_eq!(text("[Link](https://example.com)"), "Link");
    }

    #[test]
    fn attribute_ranges_stay_in_bounds() {
        for source in [
            "",
            "#",
            "- ",
            "> ",
            "**a",
            "```\n",
            "| a | b |\n|---|---|\n| 1 | 2 |",
        ] {
            let (out, style) = render(source, &TextStyle::default());
            for attr in style.ranged_text_attributes {
                assert!(attr.range.end <= out.len());
                assert!(out.is_char_boundary(attr.range.start));
                assert!(out.is_char_boundary(attr.range.end));
            }
        }
    }
}
