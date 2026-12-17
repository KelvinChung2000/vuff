//! The `'{` that opens an assignment pattern.

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::F_APOSTROPHE_BRACE;

#[derive(Default)]
pub(crate) struct AssignmentPatternBraces {
    pending: u32,
}

impl Rule for AssignmentPatternBraces {
    fn enter(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        self.pending += u32::from(matches!(
            node,
            RefNode::AssignmentPatternList(_)
                | RefNode::AssignmentPatternStructure(_)
                | RefNode::AssignmentPatternArray(_)
                | RefNode::AssignmentPatternRepeat(_)
                | RefNode::AssignmentPatternNetLvalue(_)
                | RefNode::AssignmentPatternVariableLvalue(_)
                | RefNode::PatternList(_)
                | RefNode::PatternIdentifierList(_)
        ));
        Leave::Skip
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        if self.pending > 0 && w.tokens[index].text == "'{" {
            w.flags[index] |= F_APOSTROPHE_BRACE;
            self.pending -= 1;
        }
    }
}
