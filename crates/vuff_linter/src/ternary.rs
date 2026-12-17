//! Continuation lines of a ternary chain, which `style_indent` misreads.

use std::collections::HashSet;
use std::path::Path;

use sv_parser::{NodeEvent, RefNode, SyntaxTree};

/// Byte offsets at which a multi-line ternary chain `:` is followed by
/// a newline in `src`. The line that begins right after each such
/// newline is a chain continuation: its leading indent is anchored to
/// the column right after the chain's `=` / `<=` (a non-grid column),
/// so `style_indent` should not flag it.
pub(crate) fn ternary_continuation_line_starts(
    src: &str,
    path: &Path,
    tree: &SyntaxTree,
) -> HashSet<usize> {
    struct Chain {
        colons: Vec<usize>,
        multiline: bool,
    }
    let mut chains: Vec<Chain> = Vec::new();
    let mut depth: u32 = 0;
    let mut root_chain_idx: Option<usize> = None;

    for ev in tree.into_iter().event() {
        match ev {
            NodeEvent::Enter(RefNode::ConditionalExpression(ce)) => {
                depth += 1;
                let Some((_, colon_offset)) = tree
                    .get_origin(&ce.nodes.4.nodes.0)
                    .filter(|(origin, _)| origin.as_path() == path)
                else {
                    continue;
                };
                let trailing = src.get(colon_offset + 1..).unwrap_or("");
                let has_newline = trailing
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .any(|c| c == '\n');

                let idx = *root_chain_idx.get_or_insert_with(|| {
                    chains.push(Chain {
                        colons: Vec::new(),
                        multiline: false,
                    });
                    chains.len() - 1
                });
                chains[idx].colons.push(colon_offset);
                chains[idx].multiline |= has_newline;
            }
            NodeEvent::Leave(RefNode::ConditionalExpression(_)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    root_chain_idx = None;
                }
            }
            _ => {}
        }
    }

    let mut starts: HashSet<usize> = HashSet::new();
    for chain in chains {
        if !chain.multiline {
            continue;
        }
        for colon in chain.colons {
            // First newline after `:`; the byte right after it is the
            // continuation line's start.
            if let Some(rel_nl) = src.get(colon..).and_then(|s| s.find('\n')) {
                starts.insert(colon + rel_nl + 1);
            }
        }
    }
    starts
}

/// Whether the `style_indent` failure at byte offset `pos` lands on a
/// ternary continuation line. svlint's `style_indent` rule reports the
/// start of the matched `\n[ ]*` region, so the offending indent lives
/// just after the run of newline bytes — skip past them, then check
/// against the precomputed chain-continuation line starts.
pub(crate) fn is_ternary_continuation_indent(
    src: &str,
    chain_continuation_starts: &HashSet<usize>,
    pos: usize,
) -> bool {
    let bytes = src.as_bytes();
    let mut p = pos.min(bytes.len());
    while p < bytes.len() && matches!(bytes[p], b'\n' | b'\r') {
        p += 1;
    }
    chain_continuation_starts.contains(&p)
}
