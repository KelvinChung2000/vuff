//! Compiler directives, which indent with the code that follows them.

use std::ops::Range;

use vuff_sv_ast::{DirectiveKind, Parsed, Token};

use crate::flags::{F_CLOSES_BODY, F_DIR_CONTAINS, F_DIR_RESUME, F_DIR_START};
use crate::gap::is_closer;

pub(crate) fn place_directive_lines(
    parsed: &Parsed,
    tokens: &[Token<'_>],
    flags: &mut [u32],
    cst_depth: &mut [u32],
) {
    let mut dirs: Vec<Range<usize>> = parsed
        .tree
        .directives()
        .iter()
        .filter(|d| {
            d.original_path == parsed.original_path
                && !matches!(
                    d.kind,
                    DirectiveKind::IfdefChain
                        | DirectiveKind::MacroUsage
                        | DirectiveKind::PositionMacro
                )
        })
        .filter_map(|d| d.pp_range.as_ref())
        .map(|pp| {
            tokens.partition_point(|t| t.offset < pp.begin)
                ..tokens.partition_point(|t| t.offset < pp.end)
        })
        .filter(|r| !r.is_empty())
        .collect();
    dirs.sort_by_key(|r| r.start);
    for range in dirs.into_iter().rev() {
        let next = range.end;
        let d = if next == tokens.len() {
            0
        } else {
            cst_depth[next]
                + u32::from((flags[next] & F_CLOSES_BODY) != 0 && !is_closer(tokens[next].text))
        };
        flags[range.start] |= F_DIR_START;
        if next < tokens.len() {
            flags[next] |= F_DIR_RESUME;
        }
        for i in range.clone() {
            flags[i] |= F_DIR_CONTAINS;
        }
        cst_depth[range].fill(d);
    }
}
