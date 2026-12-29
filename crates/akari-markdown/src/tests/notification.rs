// Discord's notification rules (module 451909's unparse with isNotification): code spans and blocks
// kept whole, mentions, custom emoji, timestamps, spoilers and `<id:…>`; nothing else is markdown.

use proptest::prelude::*;

use super::corpus::cases;
use super::outline::{quoted, token};
use crate::{
    BlockKind, Document, InlineKind, Navigation, Style, TimestampStyle, parse_notification,
};

// The notation of tests/corpus-notification.txt after "p: ": text as the banner shows it, a code
// span by its source, a spoiler as one run.
fn runs(doc: &Document, source: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut spoiler = None;
    let flush = |text: &mut String, out: &mut Vec<String>| {
        if !text.is_empty() {
            out.push(quoted(text));
            text.clear();
        }
    };
    for block in doc.blocks() {
        for inline in block.inlines.iter() {
            if let Some(id) = inline.spoiler {
                if spoiler != Some(id) {
                    flush(&mut text, &mut out);
                    out.push("spoiler".into());
                    spoiler = Some(id);
                }
                continue;
            }
            spoiler = None;
            match inline.kind {
                InlineKind::Text(span) => text.push_str(&source[span.range()]),
                InlineKind::Break => text.push_str(&source[inline.source.range()]),
                InlineKind::Code(_) => {
                    flush(&mut text, &mut out);
                    out.push(format!("code{}", quoted(&source[inline.source.range()])));
                }
                other => {
                    flush(&mut text, &mut out);
                    out.push(token(&other, source));
                }
            }
        }
    }
    flush(&mut text, &mut out);
    out.join(" ")
}

fn one_paragraph(doc: &Document, source: &str) {
    assert!(doc.blocks().len() <= 1, "{source:?}: {:?}", doc.blocks());
    assert!(doc.links().is_empty(), "{source:?}");
    assert!(!doc.jumbo(), "{source:?}");
    for block in doc.blocks() {
        assert_eq!(block.kind, BlockKind::Paragraph, "{source:?}");
        assert!(block.containers.is_empty(), "{source:?}");
        for inline in block.inlines.iter() {
            assert_eq!(inline.style, Style::default(), "{source:?}");
            assert!(inline.link.is_none(), "{source:?}");
        }
    }
}

#[test]
fn notification_rules_leave_styles_quotes_headings_lists_and_links_literal() {
    for source in [
        "**bold** *italic* _italic_ __underline__ ~~strike~~ ***both***",
        "> a quote",
        ">>> a quote\nover lines",
        "-# subtext",
        "# Heading\n## Two\n### Three",
        "- one\n- two\n* three",
        "1. one\n2. two",
        "[text](https://a.example) and [text](<https://b.example>)",
        "https://a.example/path and <https://b.example>",
        "<mail@example.com> <+1 555 010 0199>",
        "@everyone @here",
        "</command:123456789012345678>",
        "¯\\_(ツ)_/¯",
    ] {
        let doc = parse_notification(source);

        one_paragraph(&doc, source);
        let kinds: Vec<InlineKind> = doc.blocks()[0].inlines.iter().map(|i| i.kind).collect();
        let tokens = kinds
            .iter()
            .filter(|kind| !matches!(kind, InlineKind::Text(_) | InlineKind::Break))
            .count();
        assert_eq!(tokens, 0, "{source:?}: {kinds:?}");
        assert_eq!(runs(&doc, source), quoted(source), "{source:?}");
    }
    let source = "\\*not italic\\* \\<@1> \\||x\\||";
    assert_eq!(
        runs(&parse_notification(source), source),
        r#""\\*not italic\\* \\" @user:1 " \\" spoiler"#,
        "a backslash escapes nothing"
    );
    assert!(parse_notification("").blocks().is_empty());
}

#[test]
fn code_spans_and_blocks_keep_their_backticks() {
    for (source, expected) in [
        ("a `b` c", r#""a " code"`b`" " c""#),
        ("``a`b``", r#"code"``a`b``""#),
        ("`` ` ``", r#"code"`` ` ``""#),
        ("```js\nlet a;\n```", r#"code"```js\nlet a;\n```""#),
        (
            "see\n```\n**not bold** <@1>\n```\nend",
            r#""see\n" code"```\n**not bold** <@1>\n```" "\nend""#,
        ),
        (
            "before ```x``` after",
            r#""before " code"```x```" " after""#,
        ),
        (
            "```ansi\n\u{1b}[31mred\u{1b}[0m\n```",
            "code\"```ansi\\n\\u{1b}[31mred\\u{1b}[0m\\n```\"",
        ),
        ("`a` ||`b`||", r#"code"`a`" " " spoiler"#),
        ("`unclosed", r#""`unclosed""#),
    ] {
        let doc = parse_notification(source);

        one_paragraph(&doc, source);
        assert_eq!(runs(&doc, source), expected, "{source:?}");
    }
    let source = "```rs\nfn f() {}\n```";
    let doc = parse_notification(source);
    let [code] = &doc.blocks()[0].inlines[..] else {
        panic!("one code span: {doc:?}");
    };
    assert_eq!(
        code.kind,
        InlineKind::Code(crate::Span { start: 3, end: 16 })
    );
    assert_eq!(
        code.source.range(),
        0..source.len(),
        "the fences are the code's own"
    );
}

#[test]
fn mentions_channels_roles_emoji_timestamps_and_spoilers_are_spans() {
    let source = "<@1> <@!2> <@&3> <#4> <:wave:5> <a:dance:6> <t:1700000000:R> <t:-1> \
                  <id:home> <id:browse> <id:linked-roles:7> 😀";
    let doc = parse_notification(source);

    one_paragraph(&doc, source);
    let kinds: Vec<InlineKind> = doc.blocks()[0]
        .inlines
        .iter()
        .map(|inline| inline.kind)
        .filter(|kind| !matches!(kind, InlineKind::Text(_)))
        .collect();
    assert!(
        matches!(
            kinds[..],
            [
                InlineKind::UserMention(1),
                InlineKind::UserMention(2),
                InlineKind::RoleMention(3),
                InlineKind::ChannelMention(4),
                InlineKind::CustomEmoji {
                    id: 5,
                    animated: false,
                    ..
                },
                InlineKind::CustomEmoji {
                    id: 6,
                    animated: true,
                    ..
                },
                InlineKind::Timestamp {
                    seconds: 1_700_000_000,
                    style: TimestampStyle::Relative
                },
                InlineKind::Timestamp {
                    seconds: -1,
                    style: TimestampStyle::LongDateShortTime
                },
                InlineKind::Navigation(Navigation::Guide),
                InlineKind::Navigation(Navigation::Browse),
                InlineKind::Navigation(Navigation::LinkedRoles(Some(7))),
            ]
        ),
        "{kinds:?}"
    );
    assert!(
        runs(&doc, source).ends_with(r#"" 😀""#),
        "a Unicode emoji is its text"
    );

    let source = "||secret <@1> **x**|| shown ||more||";
    let doc = parse_notification(source);
    one_paragraph(&doc, source);
    assert_eq!(doc.spoiler_count(), 2);
    assert_eq!(runs(&doc, source), r#"spoiler " shown " spoiler"#);
    let hidden: Vec<Option<u16>> = doc.blocks()[0]
        .inlines
        .iter()
        .map(|inline| inline.spoiler.map(|id| id.0))
        .collect();
    assert_eq!(
        hidden,
        [Some(0), Some(0), Some(0), None, Some(1)],
        "the spoiler's mention is its own span"
    );
}

#[test]
fn the_notification_corpus_matches() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus-notification.txt");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut failures = Vec::new();
    let all = cases("corpus-notification.txt", &text);
    for case in &all {
        let actual = format!("p: {}", runs(&parse_notification(&case.input), &case.input));
        if actual != case.expected {
            failures.push(format!(
                "{}\n  expected: {}\n  actual:   {actual}",
                case.name, case.expected
            ));
        }
    }
    assert!(all.len() > 50, "{}", all.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_corpus_input_is_one_paragraph_of_text_code_and_tokens() {
    let mut count = 0;
    for (_, case) in super::corpus::all_cases() {
        check_invariants(&case.input).unwrap();
        count += 1;
    }
    assert!(count > 100, "{count}");
}

fn check_invariants(source: &str) -> Result<(), TestCaseError> {
    let (doc, steps) = crate::parse_notification_with_steps(source);
    let bound = crate::STEPS_PER_BYTE * (source.len() as u64 + 1);
    prop_assert!(
        steps <= bound,
        "{steps} steps > {bound} for {} bytes",
        source.len()
    );
    prop_assert!(doc.blocks().len() <= 1, "{source:?}");
    prop_assert!(doc.links().is_empty());
    prop_assert!(!doc.jumbo());
    let mut end = 0;
    for block in doc.blocks() {
        prop_assert_eq!(block.kind, BlockKind::Paragraph);
        prop_assert!(block.containers.is_empty());
        for inline in block.inlines.iter() {
            prop_assert_eq!(inline.style, Style::default());
            prop_assert!(source.get(inline.source.range()).is_some());
            prop_assert!(inline.source.start >= end, "{source:?}: out of order");
            end = inline.source.end;
            prop_assert!(
                !matches!(
                    inline.kind,
                    InlineKind::Everyone | InlineKind::Here | InlineKind::Command { .. }
                ),
                "{source:?}: {:?}",
                inline.kind
            );
            if let InlineKind::Text(span) = inline.kind {
                prop_assert_eq!(span, inline.source, "{:?}: text is its source", source);
            }
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn any_content_is_one_bounded_paragraph(source in super::properties::markdown()) {
        check_invariants(&source)?;
    }
}
