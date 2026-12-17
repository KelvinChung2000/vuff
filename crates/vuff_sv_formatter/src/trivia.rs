//! Trivia layer.
//!
//! For each gap between consecutive tokens in the preprocessed stream
//! (plus a leading slot before the first token and a trailing slot
//! after the last), classify what the user wrote in the *original*
//! source into typed segments: blank lines, line / block comments,
//! surviving directive lines (`` `define ``, `` `undef ``, …), the
//! preprocessor-stripped `` `ifdef `` / `` `elsif `` / `` `else `` /
//! `` `endif `` keyword lines, the verbatim bytes of a `taken=false`
//! branch, and macro call sites whose expansion is empty.
//!
//! The classifier decides what each segment is, never where it
//! renders — indent and spacing live in the emitter
//! ([`crate::tokens::trivia::emit_trivia_slice`]).

use crate::align::SourcePlace;
use std::ops::Range;

use vuff_sv_ast::{DirectiveDetail, DirectiveKind, IfdefBranchKind, Parsed, PpRange};

use crate::expr::call_site;
use crate::extent::TokenExtent;
use crate::indent_map::{chain_depth_at, collect_body_intervals};
use crate::tokens::trivia::block_state_after;

/// Per-token-boundary classification of the original source. `slices[i]`
/// covers the gap *before* `tokens[i]`; `slices[tokens.len()]` covers
/// from after the last token to end-of-file. Always has length
/// `tokens.len() + 1`.
#[derive(Debug, Default)]
pub(crate) struct TriviaMap {
    pub(crate) slices: Vec<TriviaSlice>,
    pub(crate) in_inline_chain: Vec<bool>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TriviaSlice {
    /// Number of `\n` bytes in the preprocessed gap. Drives spacing for
    /// pure-whitespace gaps (no segments) — 0 → single space, 1 →
    /// newline, ≥2 → blank line.
    pub(crate) pp_newline_count: u32,
    /// Segments in original-source order.
    pub(crate) segments: Vec<TriviaSegment>,
}

impl TriviaSlice {
    pub(crate) fn has_visible_segment(&self) -> bool {
        self.segments
            .iter()
            .any(|segment| !matches!(segment, TriviaSegment::Blank))
    }

    pub(crate) fn is_inline_blank(&self) -> bool {
        self.segments.is_empty() && self.pp_newline_count == 0
    }

    /// A `;`, `,` or `)` can follow the last segment without a space.
    pub(crate) fn ends_complete(&self) -> bool {
        matches!(
            self.segments.last(),
            Some(
                TriviaSegment::EmptyMacroCall { .. }
                    | TriviaSegment::IfdefKeyword {
                        position: ChainPosition::Closes,
                        ..
                    }
            )
        )
    }

    pub(crate) fn breaks_line(&self) -> bool {
        self.segments.iter().any(|segment| match segment {
            TriviaSegment::LineComment {
                nl_before,
                nl_after,
                ..
            }
            | TriviaSegment::BlockComment {
                nl_before,
                nl_after,
                ..
            }
            | TriviaSegment::EmptyMacroCall {
                nl_before,
                nl_after,
                ..
            }
            | TriviaSegment::IfdefKeyword {
                nl_before,
                nl_after,
                ..
            }
            | TriviaSegment::SkippedBody {
                nl_before,
                nl_after,
                ..
            } => *nl_before || *nl_after,
            TriviaSegment::Blank | TriviaSegment::DirectiveLine { .. } => true,
        }) || (self.segments.is_empty() && self.pp_newline_count > 0)
    }

    /// The last segment stands first on its line.
    pub(crate) fn starts_line(&self) -> bool {
        match self.segments.last() {
            Some(
                TriviaSegment::LineComment { nl_before, .. }
                | TriviaSegment::BlockComment { nl_before, .. }
                | TriviaSegment::EmptyMacroCall { nl_before, .. }
                | TriviaSegment::IfdefKeyword { nl_before, .. }
                | TriviaSegment::SkippedBody { nl_before, .. },
            ) => *nl_before,
            Some(TriviaSegment::Blank | TriviaSegment::DirectiveLine { .. }) => true,
            None => false,
        }
    }

    pub(crate) fn ends_line(&self) -> bool {
        self.segments
            .last()
            .map_or(self.pp_newline_count > 0, |segment| match segment {
                TriviaSegment::LineComment { nl_after, .. }
                | TriviaSegment::BlockComment { nl_after, .. }
                | TriviaSegment::EmptyMacroCall { nl_after, .. }
                | TriviaSegment::IfdefKeyword { nl_after, .. }
                | TriviaSegment::SkippedBody { nl_after, .. } => *nl_after,
                TriviaSegment::Blank | TriviaSegment::DirectiveLine { .. } => true,
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChainPosition {
    Opens,
    Continues,
    Closes,
}

/// One classified piece of the original source between two real tokens.
#[derive(Debug, Clone)]
pub(crate) enum TriviaSegment {
    /// One blank line. Two consecutive `Blank` segments collapse to a
    /// single visual gap at emission time.
    Blank,
    /// `// …` comment. `text` includes the leading `//`.
    /// `nl_before`/`nl_after` describe whether the comment's source
    /// line is preceded / followed by a newline within the gap, which
    /// fully determines the four layouts:
    ///   * both → own line (hardline + indent + text + hardline)
    ///   * only `nl_after` → after prev token (space + text + hardline)
    ///   * only `nl_before` → before next token (hardline + indent + text + space)
    ///   * neither → between prev and next on same line (space + text + space)
    LineComment {
        text: String,
        source: SourcePlace,
        nl_before: bool,
        nl_after: bool,
        chain_extra: u32,
    },
    /// `/* … */` comment, verbatim. May span multiple lines. Same
    /// layout flags as `LineComment` (`nl_before` refers to the
    /// comment's first line, `nl_after` to its last).
    BlockComment {
        text: String,
        nl_before: bool,
        nl_after: bool,
        chain_extra: u32,
    },
    /// `` `define `` / `` `undef `` / `` `include `` / `` `timescale ``
    /// / etc. — a directive line that survives preprocessing. Emitted
    /// on its own line at the surrounding scope's indent. `chain_extra`
    /// is the count of `\`ifdef` branch bodies enclosing the line; an
    /// active `\`define` inside a taken `\`ifdef` body is one level
    /// deeper than the keyword itself.
    DirectiveLine { text: String, chain_extra: u32 },
    /// `` `ifdef `` / `` `ifndef `` / `` `elsif `` / `` `else `` /
    /// `` `endif `` — keyword line stripped by the preprocessor before
    /// tokenization. The keyword sits *between* branches (outside any
    /// branch body), so `chain_extra` only counts outer enclosing
    /// chains, not the keyword's own. A chain written on one line stays
    /// on it, else both newline flags are set.
    IfdefKeyword {
        text: String,
        nl_before: bool,
        nl_after: bool,
        chain_extra: u32,
        position: ChainPosition,
    },
    /// Verbatim body of a `taken=false` branch. `text` is the raw bytes
    /// the preprocessor dropped, with original indentation preserved
    /// and trailing newline / horizontal whitespace stripped.
    /// `chain_extra` already includes the +1 for being inside this
    /// chain's body.
    SkippedBody {
        text: String,
        nl_before: bool,
        nl_after: bool,
        chain_extra: u32,
    },
    /// Macro call site whose expansion was empty (e.g. `\`debug(x)`
    /// when `\`define debug(x)` has no body). Laid out like a comment.
    EmptyMacroCall {
        call_text: String,
        nl_before: bool,
        nl_after: bool,
        chain_extra: u32,
    },
}

pub(crate) fn build(parsed: &Parsed, extents: &[TokenExtent]) -> TriviaMap {
    let intervals = collect_body_intervals(parsed);
    let (directives, inline_chains) = collect_directives(parsed, &intervals);

    let slices = (0..=extents.len())
        .map(|i| {
            let before = i.checked_sub(1).map(|previous| extents[previous]);
            let after = extents.get(i);
            let preprocessed = before.map_or(0, |e| e.preprocessed.end)
                ..after.map_or(parsed.text.len(), |e| e.preprocessed.begin);
            let original = before.map_or(0, |e| e.original.end)
                ..after.map_or(parsed.original.len(), |e| e.original.begin);
            TriviaSlice {
                pp_newline_count: parsed.text[preprocessed].matches('\n').count() as u32,
                segments: classify(parsed, &directives, &intervals, original, i == 0),
            }
        })
        .collect();
    let in_inline_chain = extents
        .iter()
        .map(|extent| {
            inline_chains
                .iter()
                .any(|chain| chain.contains(&extent.original.begin))
        })
        .collect();

    TriviaMap {
        slices,
        in_inline_chain,
    }
}

/// One directive emission unit, anchored at a single original byte.
/// Each `\`ifdef` / `\`else` / `\`endif` / branch body / empty macro
/// call becomes its own entry; whole-chain expansion happens at
/// collection time.
#[derive(Clone)]
struct DirectiveEntry {
    /// Anchor — the byte where the segment "begins" in the original
    /// source. Used to bucket the entry into a trivia slot.
    anchor: usize,
    /// Half-open range of bytes the entry consumes. The classifier
    /// jumps the cursor to `consume.end` after emitting the entry, so
    /// the same bytes don't get scanned a second time as plain text.
    consume: PpRange,
    segment: TriviaSegment,
    is_inline: bool,
}

fn collect_directives(
    parsed: &Parsed,
    intervals: &[(usize, usize)],
) -> (Vec<DirectiveEntry>, Vec<Range<usize>>) {
    // Single tree walk: gather IfdefChain records and every skipped-body
    // range together. Then run a linear sweep to find the outer-most
    // skipped bodies, and drop chains nested inside one (the outer's
    // `SkippedBody` segment already covers them verbatim).
    let mut chains: Vec<(PpRange, &vuff_sv_ast::IfdefChain)> = Vec::new();
    let mut entries: Vec<DirectiveEntry> = Vec::new();
    let mut all_skipped: Vec<(usize, usize)> = Vec::new();

    for d in parsed.tree.directives() {
        if d.original_path != parsed.original_path {
            continue;
        }
        match d.kind {
            DirectiveKind::IfdefChain => {
                let DirectiveDetail::IfdefChain(ref chain) = d.detail else {
                    continue;
                };
                for b in &chain.branches {
                    if !b.taken {
                        if let Some(body) = &b.body_original_range {
                            all_skipped.push((body.begin, body.end));
                        }
                    }
                }
                chains.push((d.original_range, chain));
            }
            DirectiveKind::MacroUsage if d.pp_range.is_none() => {
                let Some(call_site) = call_site(parsed, d) else {
                    continue;
                };
                entries.push(DirectiveEntry {
                    anchor: call_site.begin,
                    consume: call_site,
                    segment: TriviaSegment::EmptyMacroCall {
                        call_text: parsed.original[call_site.begin..call_site.end].to_owned(),
                        nl_before: true,
                        nl_after: true,
                        chain_extra: chain_depth_at(intervals, call_site.begin),
                    },
                    is_inline: true,
                });
            }
            _ => {
                // Other directive flavors that the preprocessor
                // preserved in the post-pp text reach the classifier
                // as ordinary `\``-leading lines via line scanning.
            }
        }
    }

    let mut inline_chains = Vec::new();
    let outer_skipped = outermost_ranges(all_skipped);
    for (range, chain) in chains {
        if range_inside_any(&range, &outer_skipped) {
            continue;
        }
        let marks = chain_marks(&parsed.original, &range, chain);
        if marks.is_inline {
            inline_chains.push(marks.span.clone());
        }
        expand_chain(&parsed.original, chain, &marks, intervals, &mut entries);
    }
    entries.sort_by_key(|e| e.anchor);
    (entries, inline_chains)
}

/// Pick the outermost ranges from a set of `(begin, end)` pairs that are
/// either disjoint or strictly nested. Linear after sort.
fn outermost_ranges(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    if ranges.is_empty() {
        return ranges;
    }
    // Sort by begin asc; ties → end desc so a wrapping range comes first.
    ranges.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut outer: Vec<(usize, usize)> = Vec::new();
    let mut current_end: usize = 0;
    for r in ranges {
        if outer.is_empty() || r.0 >= current_end {
            current_end = r.1;
            outer.push(r);
        }
    }
    outer
}

struct ChainMarks {
    /// One range per branch keyword, then the `` `endif ``.
    keywords: Vec<Range<usize>>,
    span: Range<usize>,
    is_inline: bool,
}

fn chain_marks(src: &str, chain_range: &PpRange, chain: &vuff_sv_ast::IfdefChain) -> ChainMarks {
    let mut keywords: Vec<Range<usize>> = chain
        .branches
        .iter()
        .map(|branch| {
            let begin = branch.keyword_original_range.begin - "`".len();
            let keyword = &src[begin..branch.keyword_original_range.end];
            let end = begin + keyword.trim_end().len();
            let name = branch.condition.as_deref().map_or(0, |condition| {
                let rest = &src[end..];
                rest.len() - rest.trim_start().len() + condition.len()
            });
            begin..end + name
        })
        .collect();
    let endif = chain_range.begin
        + src[chain_range.begin..chain_range.end]
            .rfind("`endif")
            .expect("the preprocessor accepts only closed chains");
    keywords.push(endif..endif + "`endif".len());

    let span = keywords[0].start..endif + "`endif".len();
    let is_inline = !src[span.clone()].contains('\n');
    if !is_inline {
        for keyword in &mut keywords {
            keyword.end += trailing_comment_len(&src[keyword.end..]);
        }
    }
    ChainMarks {
        keywords,
        span,
        is_inline,
    }
}

fn trailing_comment_len(rest: &str) -> usize {
    let line = rest.lines().next().unwrap_or_default().trim_end();
    let comment = line.trim_start();
    let fills_line = comment.starts_with("//")
        || (comment.starts_with("/*") && comment.find("*/") == Some(comment.len() - "*/".len()));
    if fills_line {
        line.len()
    } else {
        0
    }
}

fn expand_chain(
    src: &str,
    chain: &vuff_sv_ast::IfdefChain,
    marks: &ChainMarks,
    intervals: &[(usize, usize)],
    entries: &mut Vec<DirectiveEntry>,
) {
    for (i, keyword) in marks.keywords.iter().enumerate() {
        let branch = chain.branches.get(i);
        entries.push(DirectiveEntry {
            anchor: keyword.start,
            consume: PpRange {
                begin: keyword.start,
                end: keyword.end,
            },
            segment: TriviaSegment::IfdefKeyword {
                text: src[keyword.clone()].to_owned(),
                nl_before: true,
                nl_after: true,
                chain_extra: chain_depth_at(intervals, keyword.start),
                position: match branch.map(|b| b.kind) {
                    Some(IfdefBranchKind::Ifdef | IfdefBranchKind::Ifndef) => ChainPosition::Opens,
                    Some(IfdefBranchKind::Elsif | IfdefBranchKind::Else) => {
                        ChainPosition::Continues
                    }
                    None => ChainPosition::Closes,
                },
            },
            is_inline: marks.is_inline,
        });
        let Some(body) = branch.filter(|b| !b.taken).and_then(|b| {
            let body = b.body_original_range.as_ref()?;
            let lines = skipped_body_lines(src, keyword.end..marks.keywords[i + 1].start)?;
            Some((chain_depth_at(intervals, body.begin), lines))
        }) else {
            continue;
        };
        let (chain_extra, lines) = body;
        entries.push(DirectiveEntry {
            anchor: lines.start,
            consume: PpRange {
                begin: lines.start,
                end: lines.end,
            },
            segment: TriviaSegment::SkippedBody {
                text: src[lines].to_owned(),
                nl_before: true,
                nl_after: true,
                chain_extra,
            },
            is_inline: marks.is_inline,
        });
    }
}

/// The code of a `taken=false` branch, from the indent of its first line
/// to its last visible character. `None` for a blank branch.
fn skipped_body_lines(src: &str, branch: Range<usize>) -> Option<Range<usize>> {
    let text = &src[branch.clone()];
    let first_visible = text.find(|c: char| !c.is_whitespace())?;
    let begin = text[..first_visible]
        .rfind('\n')
        .map_or(first_visible, |newline| newline + "\n".len());
    Some(branch.start + begin..branch.start + text.trim_end().len())
}

fn range_inside_any(r: &PpRange, ranges: &[(usize, usize)]) -> bool {
    ranges.iter().any(|&(b, e)| b <= r.begin && r.end <= e)
}

fn classify(
    parsed: &Parsed,
    directives: &[DirectiveEntry],
    intervals: &[(usize, usize)],
    range: Range<usize>,
    is_leading: bool,
) -> Vec<TriviaSegment> {
    if range.start >= range.end {
        return Vec::new();
    }
    let mut gap = GapClassifier {
        src: &parsed.original,
        intervals,
        out: Vec::new(),
        blank_run: 0,
        crossed_newline: is_leading,
        consumed_terminator: is_leading,
    };
    let mut cursor = range.start;
    let first = directives.partition_point(|e| e.anchor < range.start);
    for entry in &directives[first..] {
        if entry.anchor >= range.end {
            break;
        }
        if entry.anchor < cursor {
            continue;
        }
        gap.consume_plain_lines(cursor, entry.anchor);
        let rest = &parsed.original[entry.consume.end.min(range.end)..range.end];
        let blanks = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let ends_line = rest[blanks..].starts_with('\n');
        gap.push_directive(entry, ends_line);

        cursor = entry.consume.end.max(cursor + 1);
        if ends_line {
            cursor += blanks + "\n".len();
        }
    }
    gap.consume_plain_lines(cursor, range.end);
    gap.flush_blank_run();
    gap.out
}

struct GapClassifier<'a> {
    src: &'a str,
    intervals: &'a [(usize, usize)],
    out: Vec<TriviaSegment>,
    blank_run: u32,
    crossed_newline: bool,
    consumed_terminator: bool,
}

impl GapClassifier<'_> {
    fn flush_blank_run(&mut self) {
        let threshold = if self.consumed_terminator { 1 } else { 2 };
        if self.blank_run >= threshold {
            self.out.push(TriviaSegment::Blank);
        }
        self.blank_run = 0;
    }

    fn push_segment(&mut self, segment: TriviaSegment) {
        self.flush_blank_run();
        self.out.push(segment);
        self.consumed_terminator = true;
    }

    fn push_directive(&mut self, entry: &DirectiveEntry, ends_line: bool) {
        let mut segment = entry.segment.clone();
        if let TriviaSegment::EmptyMacroCall {
            nl_before,
            nl_after,
            ..
        }
        | TriviaSegment::IfdefKeyword {
            nl_before,
            nl_after,
            ..
        }
        | TriviaSegment::SkippedBody {
            nl_before,
            nl_after,
            ..
        } = &mut segment
        {
            *nl_before = self.crossed_newline || !entry.is_inline;
            *nl_after = ends_line || !entry.is_inline;
            self.crossed_newline = *nl_after;
        }
        self.push_segment(segment);
    }

    fn consume_plain_lines(&mut self, from: usize, to: usize) {
        let mut cursor = from;
        let mut in_block = false;
        while cursor < to {
            let nl = self.src[cursor..to].find('\n');
            let line_end = nl.map_or(to, |i| cursor + i + 1);
            let had_newline = nl.is_some();
            let line = self.src[cursor..line_end]
                .trim_end_matches('\n')
                .trim_end_matches([' ', '\t']);
            let trimmed = line.trim_start_matches([' ', '\t']);

            if in_block {
                if let Some(TriviaSegment::BlockComment { text, .. }) = self.out.last_mut() {
                    text.push('\n');
                    text.push_str(line);
                }
                in_block = block_state_after(in_block, line);
            } else if trimmed.is_empty() {
                self.blank_run += u32::from(had_newline);
            } else if let Some(segment) = classify_line(
                self.src,
                cursor + line.len() - trimmed.len(),
                trimmed,
                chain_depth_at(self.intervals, cursor + line.len() - trimmed.len()),
                self.crossed_newline,
                had_newline,
            ) {
                self.push_segment(segment);
                self.crossed_newline = false;
                in_block = block_state_after(false, line);
            } else {
                self.blank_run = 0;
            }
            self.crossed_newline |= had_newline;
            cursor = line_end;
        }
    }
}

/// Classify a single non-empty trimmed line of original source. Returns
/// `None` when the line is plain code (which means the trivia window
/// boundaries straddled a token — caller drops the line).
fn classify_line(
    source: &str,
    offset: usize,
    trimmed: &str,
    chain_extra: u32,
    nl_before: bool,
    nl_after: bool,
) -> Option<TriviaSegment> {
    if trimmed.starts_with("//") {
        return Some(TriviaSegment::LineComment {
            text: trimmed.to_owned(),
            source: SourcePlace::of(source, offset),
            nl_before,
            nl_after,
            chain_extra,
        });
    }
    if trimmed.starts_with("/*") {
        return Some(TriviaSegment::BlockComment {
            text: trimmed.to_owned(),
            nl_before,
            nl_after,
            chain_extra,
        });
    }
    if trimmed.starts_with('`') {
        return Some(TriviaSegment::DirectiveLine {
            text: trimmed.to_owned(),
            chain_extra,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::build_macro_calls;
    use crate::extent::token_extents;
    use std::path::PathBuf;
    use vuff_sv_ast::{parse, tokens};

    fn build_for(src: &str) -> (Parsed, TriviaMap) {
        let parsed = parse(src, &PathBuf::from("test.sv")).expect("parse ok");
        let toks = tokens(&parsed.tree);
        let extents = token_extents(&parsed, &toks, &build_macro_calls(&parsed, &toks));
        let map = build(&parsed, &extents);
        (parsed, map)
    }

    #[test]
    fn empty_source_one_slice() {
        let (_p, map) = build_for("");
        assert_eq!(map.slices.len(), 1, "one slice for tokenless input");
    }

    #[test]
    fn no_trivia_between_tokens() {
        let (_p, map) = build_for("module m;endmodule\n");
        for (i, s) in map.slices.iter().enumerate() {
            assert!(
                s.segments.is_empty(),
                "slot {i} should be segment-free: {:?}",
                s.segments
            );
        }
    }

    #[test]
    fn line_comment_classified() {
        let src = "module m;\n// hi\nendmodule\n";
        let (_p, map) = build_for(src);
        let any_line_comment = map.slices.iter().any(|s| {
            s.segments
                .iter()
                .any(|seg| matches!(seg, TriviaSegment::LineComment { .. }))
        });
        assert!(any_line_comment, "expected a LineComment somewhere");
    }

    #[test]
    fn blank_line_classified() {
        let src = "module m;\n\nendmodule\n";
        let (_p, map) = build_for(src);
        let blank_count: usize = map
            .slices
            .iter()
            .map(|s| {
                s.segments
                    .iter()
                    .filter(|s| matches!(s, TriviaSegment::Blank))
                    .count()
            })
            .sum();
        assert_eq!(blank_count, 1, "exactly one blank-line segment");
    }

    #[test]
    fn ifdef_chain_classified() {
        let src = "module m;\n`ifdef A\n  logic a;\n`else\n  logic b;\n`endif\nendmodule\n";
        let (_p, map) = build_for(src);
        let mut keyword_count = 0;
        let mut skipped_body_count = 0;
        for s in &map.slices {
            for seg in &s.segments {
                match seg {
                    TriviaSegment::IfdefKeyword { .. } => keyword_count += 1,
                    TriviaSegment::SkippedBody { .. } => skipped_body_count += 1,
                    _ => {}
                }
            }
        }
        // `ifdef A`, `else`, `endif` → 3 keywords. `B` body skipped.
        assert_eq!(keyword_count, 3, "ifdef/else/endif keywords");
        assert_eq!(skipped_body_count, 1, "one skipped body (else branch)");
    }
}
