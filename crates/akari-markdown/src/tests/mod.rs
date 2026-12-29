mod bounds;
mod cache;
mod corpus;
mod cost;
mod embeds;
mod emoji;
mod links;
mod notification;
mod outline;
mod properties;
mod replies;
mod source_range;
mod stack;
mod text;
mod utf16;

use crate::{Document, InlineKind, Span};

pub(crate) fn spans(doc: &Document) -> Vec<(&'static str, Span)> {
    let mut out = Vec::new();
    for block in doc.blocks() {
        out.push(("block", block.source));
        if let crate::BlockKind::CodeBlock { language: Some(l) } = block.kind {
            out.push(("language", l));
        }
        for inline in block.inlines.iter() {
            out.push(("inline source", inline.source));
            match inline.kind {
                InlineKind::Text(s) | InlineKind::Code(s) => out.push(("display", s)),
                InlineKind::Command { name, .. } | InlineKind::CustomEmoji { name, .. } => {
                    out.push(("name", name));
                }
                _ => {}
            }
        }
    }
    out
}
