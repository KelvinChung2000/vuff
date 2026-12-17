//! Annex A.6.4 — mark every token that begins a new statement. Consulted
//! by verbatim to clear `in_statement` before emitting such a token, so
//! the trivia that precedes it indents at structural depth and not one
//! level deeper.
//!
//! Replaces the old keyword-text heuristic. Uses the CST as authority:
//! `Statement`, `StatementOrNull`, and the `CaseItem*` variants each
//! carry a first `Locate` whose offset is a statement boundary, and so
//! does each label of a case item.

use vuff_sv_ast::{NodeEvent, RefNode, SyntaxTree, Token};

use crate::extent::{first_offset, header_imports};

pub(crate) fn statement_boundary_mask(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<bool> {
    let mut mask = vec![false; tokens.len()];
    // Each entry is `true` iff we're still waiting for the first `Locate`
    // inside a boundary node opened at that stack position.
    let mut pending: Vec<bool> = Vec::new();

    for ev in tree.into_iter().event() {
        if let NodeEvent::Enter(node) = &ev {
            for offset in listed_starts(node) {
                if let Ok(idx) = tokens.binary_search_by_key(&offset, |t| t.offset) {
                    mask[idx] = true;
                }
            }
        }
        match ev {
            NodeEvent::Enter(n) if is_boundary_node(&n) => pending.push(true),
            NodeEvent::Leave(n) if is_boundary_node(&n) => {
                pending.pop();
            }
            NodeEvent::Enter(RefNode::Locate(loc)) => {
                let mut marked = false;
                for entry in &mut pending {
                    if *entry {
                        *entry = false;
                        marked = true;
                    }
                }
                if marked {
                    if let Ok(idx) = tokens.binary_search_by_key(&loc.offset, |t| t.offset) {
                        mask[idx] = true;
                    }
                }
            }
            _ => {}
        }
    }
    mask
}

/// Case labels and header imports.
fn listed_starts(node: &RefNode<'_>) -> Vec<usize> {
    match node {
        RefNode::CaseItemNondefault(item) => item
            .nodes
            .0
            .contents()
            .into_iter()
            .filter_map(first_offset)
            .collect(),
        RefNode::CaseInsideItemNondefault(item) => item
            .nodes
            .0
            .nodes
            .0
            .contents()
            .into_iter()
            .filter_map(first_offset)
            .collect(),
        RefNode::CaseGenerateItemNondefault(item) => item
            .nodes
            .0
            .contents()
            .into_iter()
            .filter_map(first_offset)
            .collect(),
        _ => header_imports(node)
            .iter()
            .filter_map(first_offset)
            .collect(),
    }
}

fn is_boundary_node(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::Statement(_)
            | RefNode::StatementOrNull(_)
            | RefNode::CaseItemNondefault(_)
            | RefNode::CaseItemDefault(_)
            | RefNode::CasePatternItemNondefault(_)
            | RefNode::CaseInsideItemNondefault(_)
            | RefNode::RandcaseItem(_)
            | RefNode::HierarchicalInstance(_)
            | RefNode::GenerateItem(_)
            | RefNode::ClassItem(_)
            | RefNode::CoverageSpecOrOption(_)
            | RefNode::BinsOrOptions(_)
            | RefNode::CrossBodyItem(_)
            | RefNode::ConstraintBlockItem(_)
            | RefNode::ClockingItem(_)
    )
}
