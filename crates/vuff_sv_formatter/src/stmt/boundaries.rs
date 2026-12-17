//! The first token of each statement, which ends a continuation indent.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::F_STMT_BOUNDARY;
use crate::trivia::{first_offset, header_imports};

#[derive(Default)]
pub(crate) struct StatementBoundaries;

impl Rule for StatementBoundaries {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        match node {
            RefNode::CaseItemNondefault(item) => {
                for e in item.nodes.0.contents() {
                    w.set_flag(first_offset(e), F_STMT_BOUNDARY);
                }
            }
            RefNode::CaseInsideItemNondefault(item) => {
                for e in item.nodes.0.nodes.0.contents() {
                    w.set_flag(first_offset(e), F_STMT_BOUNDARY);
                }
            }
            RefNode::CaseGenerateItemNondefault(item) => {
                for e in item.nodes.0.contents() {
                    w.set_flag(first_offset(e), F_STMT_BOUNDARY);
                }
            }
            _ => {
                for import in header_imports(node) {
                    w.set_flag(first_offset(import), F_STMT_BOUNDARY);
                }
            }
        }
        Leave::when(starts_statement(node))
    }

    fn leave(&mut self, w: &mut Walk<'_>, _: &RefNode<'_>, span: Range<usize>) {
        if !span.is_empty() {
            w.flags[span.start] |= F_STMT_BOUNDARY;
        }
    }
}

fn starts_statement(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::HierarchicalInstance(_)
            | RefNode::Statement(_)
            | RefNode::StatementOrNull(_)
            | RefNode::GenerateItem(_)
            | RefNode::CaseItemNondefault(_)
            | RefNode::CaseInsideItemNondefault(_)
            | RefNode::CaseItemDefault(_)
            | RefNode::CasePatternItemNondefault(_)
            | RefNode::RandcaseItem(_)
            | RefNode::ClassItem(_)
            | RefNode::CoverageSpecOrOption(_)
            | RefNode::ClockingItem(_)
            | RefNode::BinsOrOptions(_)
            | RefNode::CrossBodyItem(_)
            | RefNode::ConstraintBlockItem(_)
    )
}
