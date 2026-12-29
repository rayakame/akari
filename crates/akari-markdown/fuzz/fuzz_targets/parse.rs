#![no_main]

use akari_markdown::{
    BlockKind, InlineKind, STEPS_PER_BYTE, Span, Style, line_text, parse_inline_reply_with_steps,
    parse_notification_with_steps, parse_with_steps, source_range,
};
use libfuzzer_sys::fuzz_target;

fn check(source: &str, what: &str, span: Span) {
    assert!(span.start <= span.end && span.end as usize <= source.len(), "{what} {span:?}");
    assert!(source.is_char_boundary(span.start as usize), "{what} {span:?}");
    assert!(source.is_char_boundary(span.end as usize), "{what} {span:?}");
}

fuzz_target!(|source: &str| {
    let bound = STEPS_PER_BYTE * (source.len() as u64 + 1);
    let (doc, steps) = parse_with_steps(source);
    assert!(steps <= bound, "{steps} steps for {} bytes", source.len());
    for block in doc.blocks() {
        check(source, "block", block.source);
        for inline in block.inlines.iter() {
            check(source, "inline", inline.source);
            if let InlineKind::Text(span) | InlineKind::Code(span) = inline.kind {
                check(source, "shown", span);
            }
        }
    }

    let (reply, reply_steps) = parse_inline_reply_with_steps(source);
    assert!(reply_steps <= bound, "{reply_steps} reply steps for {} bytes", source.len());
    assert!(reply.blocks().len() <= 1);
    assert!(!reply.jumbo());
    let flat = line_text(source);
    for block in reply.blocks() {
        assert_eq!(block.kind, BlockKind::Paragraph);
        assert!(block.containers.is_empty());
        check(source, "reply block", block.source);
        for inline in block.inlines.iter() {
            assert!(inline.kind != InlineKind::Break);
            check(source, "reply inline", inline.source);
            if let InlineKind::Text(span) | InlineKind::Code(span) = inline.kind {
                check(source, "reply shown", span);
                assert!(!flat[span.range()].contains(['\n', '\r']));
            }
            if let Some(link) = inline.link {
                assert!(usize::from(link.0) < reply.links().len());
            }
        }
    }

    let (notification, notification_steps) = parse_notification_with_steps(source);
    assert!(notification_steps <= bound, "{notification_steps} notification steps");
    assert!(notification.blocks().len() <= 1);
    assert!(notification.links().is_empty());
    for block in notification.blocks() {
        assert_eq!(block.kind, BlockKind::Paragraph);
        assert!(block.containers.is_empty());
        check(source, "notification block", block.source);
        for inline in block.inlines.iter() {
            assert_eq!(inline.style, Style::default());
            check(source, "notification inline", inline.source);
            if let InlineKind::Text(span) | InlineKind::Code(span) = inline.kind {
                check(source, "notification shown", span);
            }
        }
    }
    assert_eq!(source_range(source, 0..source.len()), 0..source.len());
});
