//! Discord-flavored markdown: the rules Discord's clients apply to message content.

// Message content comes from strangers, so no input may panic a client (unwrap and expect are
// denied workspace-wide).
#![cfg_attr(
    not(test),
    deny(
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

mod cache;
mod document;
mod emoji;
mod flatten;
mod parse;
mod source_range;
pub mod utf16;

pub use document::{
    Block, BlockKind, Container, DiscordChannelLink, Document, HeadingLevel, Inline, InlineKind,
    Link, LinkId, LinkKind, Navigation, Span, SpoilerId, Style, TimestampStyle,
};

pub use cache::Cache;
pub use source_range::source_range;

use parse::{Ctx, Input, Parser, Rules};

/// Parses message content as Discord does. Every input parses; one longer than `u32::MAX`
/// bytes gives an empty document.
pub fn parse(source: &str) -> Document {
    parse_counting(source).0
}

/// Which text of an embed, for its rules (canary 649848, modules 46054 and 999915).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EmbedText {
    /// A title or a field's name: styles, emoji and timestamps, no code blocks, mentions, lists,
    /// headings or subtext; `links` false when the title is itself a link.
    Title { links: bool },
    /// The message's rules; lists and headings only for messages after 2023-03-22.
    Description { lists: bool },
    /// As a description, never headings.
    FieldValue { lists: bool },
}

/// Parses a rich embed's text with Discord's rules for it. Emoji are never jumbo there.
pub fn parse_embed(source: &str, text: EmbedText) -> Document {
    let rules = match text {
        EmbedText::Title { links } => Rules {
            blocks: false,
            quotes: false,
            mentions: false,
            everyone: false,
            links,
            lists: false,
            headings: false,
            ..Rules::MESSAGE
        },
        EmbedText::Description { lists } => Rules {
            lists,
            headings: lists,
            ..Rules::MESSAGE
        },
        EmbedText::FieldValue { lists } => Rules {
            lists,
            headings: false,
            ..Rules::MESSAGE
        },
    };
    if u32::try_from(source.len()).is_err() {
        return Document::default();
    }
    let mut parser = Parser::with(rules);
    let nodes = parser.region(&Input::source(source), 0..source.len(), Ctx::ROOT);
    flatten::flatten(&nodes, false)
}

/// Parses the content of a message a reply answers for the reply's one-line preview, with
/// Discord's inline-reply rules (canary 671549): the message's rules without quotes, a code
/// block as inline code, emoji never jumbo. The document is one paragraph at most, without
/// containers or `Break`s: headings, subtext and list items are its text, and where the content
/// breaks a line, a `Text` span covers the line feed. [`line_text`] is the text its spans show.
pub fn parse_inline_reply(source: &str) -> Document {
    parse_inline_reply_counting(source).0
}

/// Parses content for a notification's body with Discord's notification rules: one paragraph at
/// most, mentions, custom emoji, timestamps, spoilers and `<id:…>` as spans, code (spans and
/// blocks) as `Code` whose `source` keeps its backticks, and all other markdown as text.
pub fn parse_notification(source: &str) -> Document {
    parse_notification_counting(source).0
}

/// `source` with every line feed and carriage return as a space, so that it is one line and
/// every offset into it stays what it was: the text [`parse_inline_reply`]'s spans show.
pub fn line_text(source: &str) -> std::borrow::Cow<'_, str> {
    if !source.contains(['\n', '\r']) {
        return std::borrow::Cow::Borrowed(source);
    }
    std::borrow::Cow::Owned(source.replace(['\n', '\r'], " "))
}

/// A title or field name on one line, as Discord shows it: its line breaks, with the spaces
/// around them, are one space.
pub fn one_line(source: &str) -> std::borrow::Cow<'_, str> {
    if !source.contains(['\n', '\r']) {
        return std::borrow::Cow::Borrowed(source);
    }
    let mut out = String::with_capacity(source.len());
    for (index, line) in source.split(['\n', '\r']).enumerate() {
        let line = if index == 0 {
            line.trim_end()
        } else {
            line.trim()
        };
        if line.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
    }
    std::borrow::Cow::Owned(out)
}

/// A non-rich embed's text as Discord shows it: the string itself, its line breaks kept and a
/// last one dropped.
pub fn plain(source: &str) -> Document {
    if u32::try_from(source.len()).is_err() {
        return Document::default();
    }
    let inline = |kind, range: std::ops::Range<usize>| Inline {
        kind,
        style: Style::default(),
        spoiler: None,
        link: None,
        source: Span::new(range),
    };
    let mut inlines = Vec::new();
    let mut start = 0;
    for (index, _) in source.match_indices('\n') {
        let end = if source[..index].ends_with('\r') {
            index - 1
        } else {
            index
        };
        if end > start {
            inlines.push(inline(InlineKind::Text(Span::new(start..end)), start..end));
        }
        inlines.push(inline(InlineKind::Break, end..index + 1));
        start = index + 1;
    }
    if start < source.len() {
        inlines.push(inline(
            InlineKind::Text(Span::new(start..source.len())),
            start..source.len(),
        ));
    }
    if inlines
        .last()
        .is_some_and(|last| last.kind == InlineKind::Break)
    {
        inlines.pop();
    }
    if inlines.is_empty() {
        return Document::default();
    }
    let block = Block {
        kind: BlockKind::Paragraph,
        containers: Box::new([]),
        spoiler: None,
        inlines: inlines.into(),
        source: Span::new(0..source.len()),
    };
    Document::new(vec![block], Vec::new(), false, 0)
}

/// At most this many steps per byte of input, plus one (D73). About 100 at worst: 64 nested
/// italics, each reading its content again.
#[cfg(any(test, feature = "fuzzing"))]
pub const STEPS_PER_BYTE: u64 = 128;

/// `parse`, and the work it took in steps (D73).
#[cfg(any(test, feature = "fuzzing"))]
pub fn parse_with_steps(source: &str) -> (Document, u64) {
    parse_counting(source)
}

/// `parse_inline_reply`, and the work it took in steps (D73).
#[cfg(any(test, feature = "fuzzing"))]
pub fn parse_inline_reply_with_steps(source: &str) -> (Document, u64) {
    parse_inline_reply_counting(source)
}

/// `parse_notification`, and the work it took in steps (D73).
#[cfg(any(test, feature = "fuzzing"))]
pub fn parse_notification_with_steps(source: &str) -> (Document, u64) {
    parse_notification_counting(source)
}

fn parse_notification_counting(source: &str) -> (Document, u64) {
    if u32::try_from(source.len()).is_err() {
        return (Document::default(), 0);
    }
    let mut parser = Parser::with(Rules {
        blocks: true,
        quotes: false,
        emphasis: false,
        mentions: true,
        everyone: false,
        commands: false,
        links: false,
        lists: false,
        headings: false,
        escapes: false,
        line: false,
        inline_code_first: true,
    });
    let nodes = parser.region(&Input::source(source), 0..source.len(), Ctx::ROOT);
    (flatten::flatten(&nodes, false), parser.steps)
}

fn parse_inline_reply_counting(source: &str) -> (Document, u64) {
    if u32::try_from(source.len()).is_err() {
        return (Document::default(), 0);
    }
    let mut parser = Parser::with(Rules {
        line: true,
        ..Rules::MESSAGE
    });
    let nodes = parser.region(&Input::source(source), 0..source.len(), Ctx::ROOT);
    (flatten::one_line(&nodes, source), parser.steps)
}

fn parse_counting(source: &str) -> (Document, u64) {
    if u32::try_from(source.len()).is_err() {
        return (Document::default(), 0);
    }
    let mut parser = Parser::new();
    let nodes = parser.region(&Input::source(source), 0..source.len(), Ctx::ROOT);
    let jumbo = emoji::jumbo(&nodes, source);
    (flatten::flatten(&nodes, jumbo), parser.steps)
}

#[cfg(test)]
mod tests;
