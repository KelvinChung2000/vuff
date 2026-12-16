//! Annex A.8.6 `unary_operator`, plus the `*` of an implicit event
//! list (`@(*)`, A.6.5), the exponent sign of a real number (`1e-9`,
//! A.8.7) and the polarity of a specify path (`-=>`, A.7.4). These share
//! their spelling with binary operators but must not attract the binary
//! operators' spaces.

use vuff_sv_ast::{NodeEvent, RefNode, SyntaxTree, Token};

pub(crate) fn prefix_operator_mask(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<bool> {
    let mut mask = vec![false; tokens.len()];
    let mut depth: u32 = 0;

    for event in tree.into_iter().event() {
        match event {
            NodeEvent::Enter(ref node) if is_prefix_operator(node) => depth += 1,
            NodeEvent::Leave(ref node) if is_prefix_operator(node) => depth -= 1,
            NodeEvent::Enter(RefNode::Locate(loc)) if depth > 0 => {
                if let Ok(idx) = tokens.binary_search_by_key(&loc.offset, |t| t.offset) {
                    mask[idx] = !matches!(tokens[idx].text, "@" | "(" | ")");
                }
            }
            _ => {}
        }
    }
    mask
}

fn is_prefix_operator(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::UnaryOperator(_)
            | RefNode::EventControlParenAsterisk(_)
            | RefNode::RealNumberFloating(_)
            | RefNode::PolarityOperator(_)
    )
}
