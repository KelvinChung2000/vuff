//! Token extents, macro call runs, and inter-token trivia classification.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use vuff_sv_ast::{
    DirectiveDetail, DirectiveKind, DirectiveSpan, IfdefBranchKind, PackageImportDeclaration,
    Parsed, PpRange, RefNode, Token,
};

use crate::align::SourcePlace;

#[derive(Debug, Clone)]
pub(crate) struct TokenExtent {
    pub(crate) pp: Range<usize>,
    pub(crate) orig: Range<usize>,
}

#[derive(Debug)]
pub(crate) struct MacroRun<'a> {
    pub(crate) expansion: PpRange,
    pub(crate) last_token: usize,
    pub(crate) call_site: PpRange,
    pub(crate) call_text: &'a str,
}

#[derive(Debug, Default)]
pub(crate) struct MacroCallInfo<'a> {
    pub(crate) run_at_start: HashMap<usize, MacroRun<'a>>,
    pub(crate) skip_tok: HashSet<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChainPosition {
    Opens,
    Continues,
    Closes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SegKind {
    Blank,
    LineComment(SourcePlace),
    BlockComment,
    DirectiveLine,
    IfdefKeyword(ChainPosition),
    SkippedBody,
    EmptyMacroCall,
}

#[derive(Debug, Clone)]
pub(crate) struct TriviaSeg<'a> {
    pub(crate) kind: SegKind,
    pub(crate) text: Cow<'a, str>,
    pub(crate) nl_before: bool,
    pub(crate) nl_after: bool,
    pub(crate) chain_extra: u32,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TriviaSlice<'a> {
    pub(crate) pp_newline_count: u32,
    pub(crate) segments: Vec<TriviaSeg<'a>>,
}

impl TriviaSlice<'_> {
    pub(crate) fn has_visible_segment(&self) -> bool {
        self.segments.iter().any(|s| s.kind != SegKind::Blank)
    }

    pub(crate) fn is_inline_blank(&self) -> bool {
        self.segments.is_empty() && self.pp_newline_count == 0
    }

    pub(crate) fn ends_complete(&self) -> bool {
        self.segments.last().is_some_and(|s| {
            matches!(
                s.kind,
                SegKind::EmptyMacroCall | SegKind::IfdefKeyword(ChainPosition::Closes)
            )
        })
    }

    pub(crate) fn breaks_line(&self) -> bool {
        self.segments.iter().any(|s| s.nl_before || s.nl_after)
            || (self.segments.is_empty() && self.pp_newline_count > 0)
    }

    pub(crate) fn starts_line(&self) -> bool {
        self.segments.last().is_some_and(|s| s.nl_before)
    }

    pub(crate) fn ends_line(&self) -> bool {
        self.segments
            .last()
            .map_or(self.pp_newline_count > 0, |s| s.nl_after)
    }
}

pub(crate) struct PrepData<'a> {
    pub(crate) macro_calls: MacroCallInfo<'a>,
    pub(crate) extents: Vec<TokenExtent>,
    pub(crate) chain_depth: Vec<u32>,
    pub(crate) slices: Vec<TriviaSlice<'a>>,
    pub(crate) in_inline_chain: Vec<bool>,
}

pub(crate) fn build<'a>(parsed: &'a Parsed, tokens: &[Token<'_>]) -> PrepData<'a> {
    let macro_calls = build_macro_calls(parsed, tokens);
    let extents = token_extents(parsed, tokens, &macro_calls);
    let DirectivesData {
        intervals,
        entries: directives,
        inline_chains,
    } = collect_directives_and_intervals(parsed);
    let chain_depth = extents
        .iter()
        .map(|e| chain_depth_at(&intervals, e.orig.start))
        .collect();

    let slices = (0..=extents.len())
        .map(|i| {
            let before = i.checked_sub(1).map(|p| &extents[p]);
            let after = extents.get(i);
            let pp =
                before.map_or(0, |e| e.pp.end)..after.map_or(parsed.text.len(), |e| e.pp.start);
            let orig = before.map_or(0, |e| e.orig.end)
                ..after.map_or(parsed.original.len(), |e| e.orig.start);
            TriviaSlice {
                pp_newline_count: parsed.text[pp].matches('\n').count() as u32,
                segments: classify(&parsed.original, &directives, &intervals, orig, i == 0),
            }
        })
        .collect();
    let in_inline_chain = extents
        .iter()
        .map(|e| inline_chains.iter().any(|c| c.contains(&e.orig.start)))
        .collect();

    PrepData {
        macro_calls,
        extents,
        chain_depth,
        slices,
        in_inline_chain,
    }
}

fn build_macro_calls<'a>(parsed: &'a Parsed, tokens: &[Token<'_>]) -> MacroCallInfo<'a> {
    let mut info = MacroCallInfo::default();
    for d in parsed.tree.directives() {
        let (Some(cs), Some(expansion)) = (call_site(parsed, d), d.pp_range) else {
            continue;
        };
        let first = tokens.partition_point(|t| t.offset < expansion.begin);
        let end = tokens.partition_point(|t| t.offset < expansion.end);
        if first < end {
            info.skip_tok.extend(first + 1..end);
            info.run_at_start.insert(
                first,
                MacroRun {
                    expansion,
                    last_token: end - 1,
                    call_site: cs,
                    call_text: &parsed.original[cs.begin..cs.end],
                },
            );
        }
    }
    info
}

fn call_site(parsed: &Parsed, d: &DirectiveSpan) -> Option<PpRange> {
    if d.original_path != parsed.original_path {
        return None;
    }
    let begin = match d.kind {
        DirectiveKind::MacroUsage => d.original_range.begin,
        DirectiveKind::PositionMacro => d.original_range.begin - 1,
        _ => return None,
    };
    let end = begin
        + parsed.original[begin..d.original_range.end]
            .trim_end()
            .len();
    Some(PpRange { begin, end })
}

fn token_extents(
    parsed: &Parsed,
    tokens: &[Token<'_>],
    macro_calls: &MacroCallInfo<'_>,
) -> Vec<TokenExtent> {
    let mut extents: Vec<TokenExtent> = Vec::with_capacity(tokens.len());
    for (i, tok) in tokens.iter().enumerate() {
        let extent = match (extents.last(), macro_calls.run_at_start.get(&i)) {
            (Some(prev), _) if macro_calls.skip_tok.contains(&i) => TokenExtent {
                pp: prev.pp.end..prev.pp.end,
                orig: prev.orig.end..prev.orig.end,
            },
            (_, Some(run)) => TokenExtent {
                pp: run.expansion.begin..run.expansion.end,
                orig: run.call_site.begin..run.call_site.end,
            },
            (prev, None) => {
                let floor = prev.map_or(0, |e| e.orig.end);
                let begin = parsed
                    .origin_in_original(tok.offset)
                    .unwrap_or(floor)
                    .max(floor);
                let end = parsed
                    .origin_in_original(tok.end() - 1)
                    .map_or(begin + tok.len, |b| b + 1)
                    .max(begin + 1);
                TokenExtent {
                    pp: tok.offset..tok.end(),
                    orig: begin..end,
                }
            }
        };
        extents.push(extent);
    }
    extents
}

fn chain_depth_at(intervals: &[(usize, usize)], pos: usize) -> u32 {
    intervals
        .iter()
        .filter(|&&(b, e)| b <= pos && pos < e)
        .count() as u32
}

#[derive(Clone)]
struct DirectiveEntry<'a> {
    anchor: usize,
    consume_end: usize,
    segment: TriviaSeg<'a>,
    is_inline: bool,
}

struct DirectivesData<'a> {
    intervals: Vec<(usize, usize)>,
    entries: Vec<DirectiveEntry<'a>>,
    inline_chains: Vec<Range<usize>>,
}

fn collect_directives_and_intervals<'a>(parsed: &'a Parsed) -> DirectivesData<'a> {
    let mut intervals = Vec::new();
    let mut empty_calls = Vec::new();
    let mut chains = Vec::new();
    let mut all_skipped = Vec::new();

    for d in parsed.tree.directives() {
        if d.original_path != parsed.original_path {
            continue;
        }
        match &d.detail {
            DirectiveDetail::IfdefChain(chain) => {
                for b in &chain.branches {
                    if let Some(body) = &b.body_original_range {
                        intervals.push((body.begin, body.end));
                        if !b.taken {
                            all_skipped.push((body.begin, body.end));
                        }
                    }
                }
                chains.push((d.original_range, chain));
            }
            DirectiveDetail::MacroUsage(_) if d.pp_range.is_none() => {
                empty_calls.extend(call_site(parsed, d));
            }
            _ => {}
        }
    }

    empty_calls.sort_by_key(|c| c.begin);
    let mut open: Vec<PpRange> = Vec::new();
    let mut blocks = Vec::new();
    for call in &empty_calls {
        let text = &parsed.original[call.begin + 1..call.end];
        let end = text
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(text.len());
        let name = text[..end].to_ascii_lowercase();
        if name.ends_with("_begin") {
            open.push(*call);
        } else if name.ends_with("_end") {
            if let Some(opener) = open.pop() {
                if chain_depth_at(&intervals, opener.begin)
                    == chain_depth_at(&intervals, call.begin)
                {
                    blocks.push((opener.end, call.begin));
                }
            }
        }
    }
    intervals.extend(blocks);

    let mut entries: Vec<DirectiveEntry<'a>> = empty_calls
        .into_iter()
        .map(|cs| DirectiveEntry {
            anchor: cs.begin,
            consume_end: cs.end,
            segment: TriviaSeg {
                kind: SegKind::EmptyMacroCall,
                text: Cow::Borrowed(&parsed.original[cs.begin..cs.end]),
                nl_before: true,
                nl_after: true,
                chain_extra: chain_depth_at(&intervals, cs.begin),
            },
            is_inline: true,
        })
        .collect();

    all_skipped.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut outer_skipped: Vec<(usize, usize)> = Vec::new();
    for r in all_skipped {
        if outer_skipped.last().map_or(true, |&(_, e)| r.0 >= e) {
            outer_skipped.push(r);
        }
    }

    let mut inline_chains = Vec::new();
    for (range, chain) in chains {
        if outer_skipped
            .iter()
            .any(|&(b, e)| b <= range.begin && range.end <= e)
        {
            continue;
        }
        let (keywords, span, is_inline) = chain_marks(&parsed.original, &range, chain);
        if is_inline {
            inline_chains.push(span);
        }
        expand_chain(
            &parsed.original,
            chain,
            &keywords,
            is_inline,
            &intervals,
            &mut entries,
        );
    }
    entries.sort_by_key(|e| e.anchor);
    DirectivesData {
        intervals,
        entries,
        inline_chains,
    }
}

fn chain_marks(
    src: &str,
    range: &PpRange,
    chain: &vuff_sv_ast::IfdefChain,
) -> (Vec<Range<usize>>, Range<usize>, bool) {
    let mut keywords: Vec<Range<usize>> = chain
        .branches
        .iter()
        .map(|b| {
            let begin = b.keyword_original_range.begin - 1;
            let end = begin + src[begin..b.keyword_original_range.end].trim_end().len();
            let extra = b.condition.as_deref().map_or(0, |cond| {
                let rest = &src[end..];
                rest.len() - rest.trim_start().len() + cond.len()
            });
            begin..end + extra
        })
        .collect();
    let endif = range.begin
        + src[range.begin..range.end]
            .rfind("`endif")
            .expect("closed chain");
    keywords.push(endif..endif + 6);
    let span = keywords[0].start..endif + 6;
    let is_inline = !src[span.clone()].contains('\n');
    if !is_inline {
        for kw in &mut keywords {
            let line = src[kw.end..].lines().next().unwrap_or_default().trim_end();
            let c = line.trim_start();
            if c.starts_with("//") || (c.starts_with("/*") && c.find("*/") == Some(c.len() - 2)) {
                kw.end += line.len();
            }
        }
    }
    (keywords, span, is_inline)
}

fn expand_chain<'a>(
    src: &'a str,
    chain: &vuff_sv_ast::IfdefChain,
    keywords: &[Range<usize>],
    is_inline: bool,
    intervals: &[(usize, usize)],
    entries: &mut Vec<DirectiveEntry<'a>>,
) {
    for (i, kw) in keywords.iter().enumerate() {
        let branch = chain.branches.get(i);
        let pos = match branch.map(|b| b.kind) {
            Some(IfdefBranchKind::Ifdef | IfdefBranchKind::Ifndef) => ChainPosition::Opens,
            Some(IfdefBranchKind::Elsif | IfdefBranchKind::Else) => ChainPosition::Continues,
            None => ChainPosition::Closes,
        };
        entries.push(DirectiveEntry {
            anchor: kw.start,
            consume_end: kw.end,
            segment: TriviaSeg {
                kind: SegKind::IfdefKeyword(pos),
                text: Cow::Borrowed(&src[kw.clone()]),
                nl_before: true,
                nl_after: true,
                chain_extra: chain_depth_at(intervals, kw.start),
            },
            is_inline,
        });
        let Some((chain_extra, lines)) = branch.filter(|b| !b.taken).and_then(|b| {
            let body = b.body_original_range.as_ref()?;
            let span = kw.end..keywords[i + 1].start;
            let text = &src[span.clone()];
            let first = text.find(|c: char| !c.is_whitespace())?;
            let begin = text[..first].rfind('\n').map_or(first, |n| n + 1);
            Some((
                chain_depth_at(intervals, body.begin),
                span.start + begin..span.start + text.trim_end().len(),
            ))
        }) else {
            continue;
        };
        entries.push(DirectiveEntry {
            anchor: lines.start,
            consume_end: lines.end,
            segment: TriviaSeg {
                kind: SegKind::SkippedBody,
                text: Cow::Borrowed(&src[lines]),
                nl_before: true,
                nl_after: true,
                chain_extra,
            },
            is_inline,
        });
    }
}

fn classify<'a>(
    src: &'a str,
    directives: &[DirectiveEntry<'a>],
    intervals: &[(usize, usize)],
    range: Range<usize>,
    is_leading: bool,
) -> Vec<TriviaSeg<'a>> {
    if range.start >= range.end {
        return Vec::new();
    }
    let mut out: Vec<TriviaSeg<'a>> = Vec::new();
    let (mut blank_run, mut crossed_nl, mut consumed_term) = (0u32, is_leading, is_leading);
    let flush = |out: &mut Vec<TriviaSeg<'a>>, blank_run: &mut u32, consumed_term: bool| {
        if *blank_run >= if consumed_term { 1 } else { 2 } {
            out.push(TriviaSeg {
                kind: SegKind::Blank,
                text: Cow::Borrowed(""),
                nl_before: true,
                nl_after: true,
                chain_extra: 0,
            });
        }
        *blank_run = 0;
    };
    let consume_plain = |from: usize,
                         to: usize,
                         out: &mut Vec<TriviaSeg<'a>>,
                         blank_run: &mut u32,
                         crossed_nl: &mut bool,
                         consumed_term: &mut bool| {
        let mut cursor = from;
        let mut in_block = false;
        while cursor < to {
            let nl = src[cursor..to].find('\n');
            let line_end = nl.map_or(to, |i| cursor + i + 1);
            let had_nl = nl.is_some();
            let line = src[cursor..line_end]
                .trim_end_matches('\n')
                .trim_end_matches([' ', '\t']);
            let trimmed = line.trim_start_matches([' ', '\t']);
            if in_block {
                if let Some(seg) = out.last_mut().filter(|s| s.kind == SegKind::BlockComment) {
                    let s = seg.text.to_mut();
                    s.push('\n');
                    s.push_str(line);
                }
                in_block = block_state_after(in_block, line);
            } else if trimmed.is_empty() {
                *blank_run += u32::from(had_nl);
            } else {
                let offset = cursor + line.len() - trimmed.len();
                let kind = if trimmed.starts_with("//") {
                    Some((
                        SegKind::LineComment(SourcePlace::of(src, offset)),
                        *crossed_nl,
                        had_nl,
                    ))
                } else if trimmed.starts_with("/*") {
                    Some((SegKind::BlockComment, *crossed_nl, had_nl))
                } else if trimmed.starts_with('`') {
                    Some((SegKind::DirectiveLine, true, true))
                } else {
                    None
                };
                if let Some((kind, nl_before, nl_after)) = kind {
                    flush(out, blank_run, *consumed_term);
                    out.push(TriviaSeg {
                        kind,
                        text: Cow::Borrowed(trimmed),
                        nl_before,
                        nl_after,
                        chain_extra: chain_depth_at(intervals, offset),
                    });
                    *consumed_term = true;
                    *crossed_nl = false;
                    in_block = block_state_after(false, line);
                } else {
                    *blank_run = 0;
                }
            }
            *crossed_nl |= had_nl;
            cursor = line_end;
        }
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
        consume_plain(
            cursor,
            entry.anchor,
            &mut out,
            &mut blank_run,
            &mut crossed_nl,
            &mut consumed_term,
        );
        let rest = &src[entry.consume_end.min(range.end)..range.end];
        let blanks = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let ends_line = rest[blanks..].starts_with('\n');
        let mut seg = entry.segment.clone();
        seg.nl_before = crossed_nl || !entry.is_inline;
        seg.nl_after = ends_line || !entry.is_inline;
        crossed_nl = seg.nl_after;
        flush(&mut out, &mut blank_run, consumed_term);
        out.push(seg);
        consumed_term = true;
        cursor = entry.consume_end.max(cursor + 1) + usize::from(ends_line) * (blanks + 1);
    }
    consume_plain(
        cursor,
        range.end,
        &mut out,
        &mut blank_run,
        &mut crossed_nl,
        &mut consumed_term,
    );
    flush(&mut out, &mut blank_run, consumed_term);
    out
}

pub(crate) fn block_state_after(mut in_block: bool, line: &str) -> bool {
    let b = line.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        match (in_block, &b[i..i + 2]) {
            (false, b"//") => return false,
            (false, b"/*") => {
                in_block = true;
                i += 2;
            }
            (true, b"*/") => {
                in_block = false;
                i += 2;
            }
            _ => i += 1,
        }
    }
    in_block
}

pub(crate) fn header_imports<'n>(node: &RefNode<'n>) -> &'n [PackageImportDeclaration] {
    match node {
        RefNode::ModuleAnsiHeader(h) => &h.nodes.4,
        RefNode::ModuleNonansiHeader(h) => &h.nodes.4,
        RefNode::InterfaceAnsiHeader(h) => &h.nodes.4,
        RefNode::InterfaceNonansiHeader(h) => &h.nodes.4,
        RefNode::ProgramAnsiHeader(h) => &h.nodes.4,
        RefNode::ProgramNonansiHeader(h) => &h.nodes.4,
        _ => &[],
    }
}

pub(crate) fn first_offset<'n>(node: impl IntoIterator<Item = RefNode<'n>>) -> Option<usize> {
    node.into_iter().find_map(|n| match n {
        RefNode::Locate(loc) => Some(loc.offset),
        _ => None,
    })
}

pub(crate) fn first_last_offset<'n>(
    node: impl IntoIterator<Item = RefNode<'n>>,
) -> Option<(usize, usize)> {
    let (mut first, mut last) = (None, 0);
    for n in node {
        if let RefNode::Locate(loc) = n {
            first.get_or_insert(loc.offset);
            last = loc.offset;
        }
    }
    first.map(|f| (f, last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use vuff_sv_ast::{parse, tokens};

    fn kinds_of(src: &str) -> Vec<Vec<SegKind>> {
        let parsed = parse(src, &PathBuf::from("test.sv")).expect("parse ok");
        let toks = tokens(&parsed.tree);
        build(&parsed, &toks)
            .slices
            .into_iter()
            .map(|s| s.segments.into_iter().map(|seg| seg.kind).collect())
            .collect()
    }

    #[test]
    fn empty_source_one_slice() {
        assert_eq!(kinds_of("").len(), 1);
    }

    #[test]
    fn no_trivia_between_tokens() {
        for (i, segs) in kinds_of("module m;endmodule\n").iter().enumerate() {
            assert!(segs.is_empty(), "slot {i}: {segs:?}");
        }
    }

    #[test]
    fn line_comment_classified() {
        assert!(kinds_of("module m;\n// hi\nendmodule\n")
            .into_iter()
            .flatten()
            .any(|k| matches!(k, SegKind::LineComment(_))));
    }

    #[test]
    fn blank_line_classified() {
        assert_eq!(
            kinds_of("module m;\n\nendmodule\n")
                .into_iter()
                .flatten()
                .filter(|&k| k == SegKind::Blank)
                .count(),
            1
        );
    }

    #[test]
    fn ifdef_chain_classified() {
        let kinds: Vec<SegKind> =
            kinds_of("module m;\n`ifdef A\n  logic a;\n`else\n  logic b;\n`endif\nendmodule\n")
                .into_iter()
                .flatten()
                .collect();
        assert_eq!(
            kinds
                .iter()
                .filter(|k| matches!(k, SegKind::IfdefKeyword(_)))
                .count(),
            3
        );
        assert_eq!(
            kinds.iter().filter(|&&k| k == SegKind::SkippedBody).count(),
            1
        );
    }
}
