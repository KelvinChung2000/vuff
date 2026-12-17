//! Inter-token trivia normalization. Given the raw byte slice between two
//! tokens, emit the appropriate whitespace/comment sequence into the
//! `Formatter`'s IR buffer.

use vuff_formatter::FormatElement;

use crate::align::Column;
use crate::context::Formatter;
use crate::trivia::{TriviaSegment, TriviaSlice};

/// Scan a single physical line and return the block-comment state after
/// it. Handles multiple opens/closes on one line; a `//` starts a line
/// comment that extinguishes any remaining `/*` on that line.
pub(crate) fn block_state_after(mut in_block: bool, line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if !in_block {
            if &bytes[i..i + 2] == b"//" {
                return in_block;
            }
            if &bytes[i..i + 2] == b"/*" {
                in_block = true;
                i += 2;
                continue;
            }
        } else if &bytes[i..i + 2] == b"*/" {
            in_block = false;
            i += 2;
            continue;
        }
        i += 1;
    }
    in_block
}

#[derive(Clone, Copy)]
pub(crate) struct SliceLayout {
    pub(crate) is_leading: bool,
    pub(crate) tail_depth: u32,
    pub(crate) tail: Tail,
    pub(crate) head_attaches: bool,
}

/// How the token after the gap follows a segment on the same line.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tail {
    Break,
    Space,
    Attach,
}

/// Emit a classified [`TriviaSlice`] into the formatter's IR buffer.
///
/// `body_depth` is the depth of a segment outside every `\`ifdef` body.
/// Each segment adds its own `chain_extra` to it.
pub(crate) fn emit_trivia_slice(
    f: &mut Formatter,
    slice: &TriviaSlice,
    body_depth: u32,
    layout: SliceLayout,
) {
    if slice.segments.is_empty() {
        emit_pure_whitespace_gap(f, slice.pp_newline_count, layout);
        return;
    }

    // Comments / preserved directive lines stand outside any in-progress
    // statement. A surviving `\`define X Y` at top level leaves
    // `in_statement = true` because nothing in the token stream resets it,
    // which would over-shift the following comment by one continuation
    // indent. Suppress for the duration of this slice and restore at the
    // end.
    let saved = (f.depth, f.in_statement);
    f.in_statement = false;
    let mut last_was_inline_only = false;

    for (idx, seg) in slice.segments.iter().enumerate() {
        let is_first = idx == 0;
        match seg {
            TriviaSegment::Blank => {
                ensure_fresh_line(f);
                f.push_hardline();
                last_was_inline_only = false;
            }
            TriviaSegment::LineComment {
                text,
                nl_before,
                nl_after,
                chain_extra,
                ..
            }
            | TriviaSegment::BlockComment {
                text,
                nl_before,
                nl_after,
                chain_extra,
            }
            | TriviaSegment::EmptyMacroCall {
                call_text: text,
                nl_before,
                nl_after,
                chain_extra,
            } => {
                if *nl_before {
                    let depth = body_depth + *chain_extra;
                    place_on_fresh_line(f, is_first && layout.is_leading, depth);
                } else {
                    continue_line(f, seg, layout.is_leading);
                }
                push_multiline_text(f, text);
                last_was_inline_only = !*nl_after;
            }
            TriviaSegment::IfdefKeyword {
                text,
                nl_before,
                nl_after,
                chain_extra,
                position,
            } => {
                let depth = f.chain_keyword_depth(*position, body_depth + *chain_extra);
                if *nl_before {
                    place_on_fresh_line(f, is_first && layout.is_leading, depth);
                } else if !(is_first && layout.head_attaches) {
                    f.push_static(" ");
                }
                f.push_text(text.clone());
                last_was_inline_only = !*nl_after;
            }
            TriviaSegment::DirectiveLine { text, chain_extra } => {
                let depth = body_depth + *chain_extra;
                place_on_fresh_line(f, is_first && layout.is_leading, depth);
                f.push_text(text.clone());
                last_was_inline_only = false;
            }
            TriviaSegment::SkippedBody {
                text,
                nl_before: false,
                nl_after,
                ..
            } => {
                f.push_static(" ");
                f.push_text(text.clone());
                last_was_inline_only = !*nl_after;
            }
            TriviaSegment::SkippedBody {
                text, chain_extra, ..
            } => {
                // First line lands at column 0; `push_skipped_body_text`
                // writes the indent itself so each continuation line
                // also gets it.
                let depth = f
                    .open_chains
                    .last()
                    .map_or(body_depth + *chain_extra, |keyword_depth| keyword_depth + 1);
                place_on_fresh_line(f, is_first && layout.is_leading, 0);
                push_skipped_body_text(f, text, depth);
                last_was_inline_only = false;
            }
        }
    }

    (f.depth, f.in_statement) = saved;

    if last_was_inline_only && layout.tail != Tail::Break {
        if !(slice.ends_complete() && layout.tail == Tail::Attach) {
            f.push_static(" ");
        }
    } else {
        ensure_fresh_line(f);
        f.depth = layout.tail_depth;
        f.push_indent_for_new_line();
        f.depth = saved.0;
    }
}

fn continue_line(f: &mut Formatter, segment: &TriviaSegment, opens_file: bool) {
    if !opens_file || f.col != 0 {
        f.push_static(" ");
    }
    if let TriviaSegment::LineComment { source, .. } = segment {
        f.push_cell(Column::Comment, *source);
    }
}

fn place_on_fresh_line(f: &mut Formatter, opens_file: bool, depth: u32) {
    if !(opens_file && f.out.is_empty()) {
        ensure_fresh_line(f);
    }
    if depth > 0 {
        f.depth = depth;
        f.push_indent_for_new_line();
    }
}

fn emit_pure_whitespace_gap(f: &mut Formatter, newlines: u32, layout: SliceLayout) {
    if newlines == 0 {
        if !layout.is_leading && f.col != 0 {
            f.push_static(" ");
        }
        return;
    }
    for _ in 0..newlines.min(2) {
        f.push_hardline();
    }
    let saved_depth = f.depth;
    f.depth = layout.tail_depth;
    f.push_indent_for_new_line();
    f.depth = saved_depth;
}

pub(crate) fn ensure_fresh_line(f: &mut Formatter) {
    if f.col != 0 {
        f.push_hardline();
    }
}

/// Push text that may contain `\n`, splitting on newlines and emitting
/// one hard-line between each line so the IR carries newlines as
/// `HardLine` rather than embedded in `Text`. Each continuation line is
/// pushed verbatim — its original indent is part of the text.
fn push_multiline_text(f: &mut Formatter, text: &str) {
    if !text.contains('\n') {
        f.push_text(text.to_owned());
        return;
    }
    let mut first = true;
    for line in text.split('\n') {
        if !first {
            f.push_hardline();
        }
        first = false;
        if !line.is_empty() {
            f.push_text(line.to_owned());
        }
    }
}

/// Re-indent the verbatim text of a `taken=false` branch onto the
/// formatter's grid. Each line's leading whitespace (tabs and spaces,
/// where one tab counts as `indent_width` spaces) is converted to a
/// column count; the smallest column across non-blank lines is treated
/// as level 0 and stripped, then `base_depth + relative_levels` of
/// `indent_text` is prepended. Sub-indent-width residue carries over
/// as raw spaces so weird alignment inside the body isn't destroyed.
///
/// `place_on_fresh_line` is expected to have positioned the cursor at
/// column 0 — this helper writes its own indent on every line.
fn push_skipped_body_text(f: &mut Formatter, text: &str, base_depth: u32) {
    let tab_width = usize::from(f.indent_width.max(1));
    let lead_columns = |line: &str| -> usize {
        let mut col = 0usize;
        for b in line.bytes() {
            match b {
                b' ' => col += 1,
                b'\t' => col += tab_width,
                _ => break,
            }
        }
        col
    };

    let common_columns = text
        .split('\n')
        .filter(|l| !l.is_empty() && !l.bytes().all(|b| b == b' ' || b == b'\t'))
        .map(lead_columns)
        .min()
        .unwrap_or(0);

    let mut first = true;
    for line in text.split('\n') {
        if !first {
            f.push_hardline();
        }
        first = false;
        if line.is_empty() {
            continue;
        }
        let lead_byte_count = line
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        let lead_cols = lead_columns(line);
        let rel_cols = lead_cols.saturating_sub(common_columns);
        let rel_levels = rel_cols / tab_width;
        let rel_residue = rel_cols % tab_width;
        let rest = &line[lead_byte_count..];
        let total_levels = base_depth as usize + rel_levels;
        let mut buf =
            String::with_capacity(f.indent_text.len() * total_levels + rel_residue + rest.len());
        for _ in 0..total_levels {
            buf.push_str(&f.indent_text);
        }
        for _ in 0..rel_residue {
            buf.push(' ');
        }
        buf.push_str(rest);
        f.push_text(buf);
    }
}

/// Pop trailing hard-lines / blank indent texts and re-add exactly one
/// terminating hard-line. Ensures every file ends with a single `\n`.
pub(crate) fn ensure_trailing_newline(out: &mut Vec<FormatElement>) {
    while let Some(last) = out.last() {
        match last {
            FormatElement::HardLine | FormatElement::EmptyLine => {
                out.pop();
            }
            FormatElement::Text(s) if s.chars().all(|c| c == ' ' || c == '\t') => {
                out.pop();
            }
            FormatElement::StaticText(s) if s.chars().all(|c| c == ' ' || c == '\t') => {
                out.pop();
            }
            _ => break,
        }
    }
    out.push(FormatElement::HardLine);
}
