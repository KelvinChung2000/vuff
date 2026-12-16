//! Ternary chain detection for multi-line `?:` continuation alignment.
//!
//! A "chain" here is a set of nested `ConditionalExpression`s whose
//! continuation lines should share an anchor column when the user wrote
//! the chain across multiple lines. The trigger is per-spec: when at
//! least one `:` in the chain is followed by a newline in the original
//! source, the chain is treated as multi-line and each branch's cond
//! lines up under the chain's anchor (the column right after the `=` /
//! `<=` / etc. that the chain hangs off).
//!
//! sv-parser emits a `ConditionalExpression` whose `nodes.1` is the
//! `?` Symbol and `nodes.4` is the `:` Symbol; the inner `Locate`'s
//! `offset` is the byte offset in the preprocessed source. We treat
//! every nested `ConditionalExpression` as part of the surrounding
//! chain — that captures both the right-recursive `else` form and the
//! handful of expressions that nest a ternary inside a sub-expression.
//!
//! Output: a per-`?` map giving `(chain_id, position_in_chain)` and a
//! per-`:` map giving the chain id of the colon that just emitted (so
//! the next token, when it starts a new line, can pad to the chain's
//! anchor). The anchor column itself is captured during emission, not
//! here — we don't have the cond's source-bytes-true-leftmost token in
//! sv-parser's iter order for binary-op conds (`a && b ? c : d` parses
//! with cond = the right-side leaf), so the formatter computes the
//! anchor from the most recent assignment-operator column instead.

use std::collections::HashMap;

use vuff_sv_ast::{NodeEvent, RefNode, SyntaxTree, Token};

use crate::context::build_token_index;

#[derive(Debug, Default)]
pub(crate) struct TernaryChainInfo {
    /// Token-index of `?` → `(chain_id, position_in_chain)`. Only `?`
    /// tokens that belong to a multi-line chain are present;
    /// single-line chains contribute nothing.
    pub(crate) by_q_tok: HashMap<usize, (usize, usize)>,
    /// Token-index of `:` → chain_id. Marks the colons that fall
    /// inside a multi-line chain — the formatter consults this so
    /// continuation lines (the next CE's cond) can be aligned to the
    /// chain's anchor column.
    pub(crate) by_colon_tok: HashMap<usize, usize>,
}

pub(crate) fn build_ternary_chains(
    tree: &SyntaxTree,
    tokens: &[Token<'_>],
    source: &str,
) -> TernaryChainInfo {
    struct Frame {
        chain_id: usize,
        questions: Vec<usize>,
        multiline: bool,
    }

    let tok_idx = build_token_index(tokens);
    let mut stack: Vec<Frame> = Vec::new();
    let mut next_chain_id: usize = 0;
    let mut by_q_tok: HashMap<usize, (usize, usize)> = HashMap::new();
    let mut by_colon_tok: HashMap<usize, usize> = HashMap::new();
    let mut chain_colons: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut finished: Vec<(usize, Vec<usize>, bool)> = Vec::new();

    for ev in tree.into_iter().event() {
        match ev {
            NodeEvent::Enter(RefNode::ConditionalExpression(ce)) => {
                let q_offset = ce.nodes.1.nodes.0.offset;
                let colon_offset = ce.nodes.4.nodes.0.offset;
                let Some(&q_idx) = tok_idx.get(&q_offset) else {
                    continue;
                };
                let Some(&colon_idx) = tok_idx.get(&colon_offset) else {
                    continue;
                };
                let chain_id = if let Some(parent) = stack.last() {
                    parent.chain_id
                } else {
                    let id = next_chain_id;
                    next_chain_id += 1;
                    id
                };

                // Look at the bytes immediately after `:` to decide
                // whether this colon forces multi-line shape on its
                // chain.
                let colon_end = tokens[colon_idx].end();
                let trailing = source.get(colon_end..).unwrap_or("");
                let has_newline = trailing
                    .chars()
                    .take_while(|c| c.is_whitespace())
                    .any(|c| c == '\n');

                chain_colons.entry(chain_id).or_default().push(colon_idx);

                if let Some(parent) = stack.last_mut() {
                    parent.questions.push(q_idx);
                    if has_newline {
                        parent.multiline = true;
                    }
                    stack.push(Frame {
                        chain_id,
                        questions: Vec::new(),
                        multiline: false,
                    });
                } else {
                    stack.push(Frame {
                        chain_id,
                        questions: vec![q_idx],
                        multiline: has_newline,
                    });
                }
            }
            NodeEvent::Leave(RefNode::ConditionalExpression(_)) => {
                if let Some(child) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        if parent.chain_id == child.chain_id {
                            parent.questions.extend(child.questions);
                            if child.multiline {
                                parent.multiline = true;
                            }
                        } else {
                            finished.push((child.chain_id, child.questions, child.multiline));
                        }
                    } else {
                        finished.push((child.chain_id, child.questions, child.multiline));
                    }
                }
            }
            _ => {}
        }
    }
    while let Some(rem) = stack.pop() {
        finished.push((rem.chain_id, rem.questions, rem.multiline));
    }

    for (chain_id, mut questions, multiline) in finished {
        if !multiline {
            continue;
        }
        // Walk order pushed the parent CE's `?` first even though its
        // token offset is larger than nested CEs' `?`s (the parent
        // covers the inner CE in its `cond` slot). Re-sort by token
        // index so position 0 is the leftmost `?` in source — that's
        // the one the formatter anchors the chain on.
        questions.sort_unstable();
        for (pos, q_idx) in questions.into_iter().enumerate() {
            by_q_tok.insert(q_idx, (chain_id, pos));
        }
        if let Some(colons) = chain_colons.remove(&chain_id) {
            for colon_idx in colons {
                by_colon_tok.insert(colon_idx, chain_id);
            }
        }
    }

    TernaryChainInfo {
        by_q_tok,
        by_colon_tok,
    }
}
