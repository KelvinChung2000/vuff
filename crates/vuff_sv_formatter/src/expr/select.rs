//! The `[` of a bit-select or part-select.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::F_SELECT_BRACKET;

#[derive(Default)]
pub(crate) struct SelectBrackets {
    depth: u32,
}

impl Rule for SelectBrackets {
    fn enter(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        let is_tracked = is_select(node);
        self.depth += u32::from(is_tracked);
        Leave::when(is_tracked)
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        if self.depth > 0 && w.tokens[index].text == "[" {
            w.flags[index] |= F_SELECT_BRACKET;
        }
    }

    fn leave(&mut self, _: &mut Walk<'_>, _: &RefNode<'_>, _: Range<usize>) {
        self.depth -= 1;
    }
}

fn is_select(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::BitSelect(_)
            | RefNode::ConstantBitSelect(_)
            | RefNode::Select(_)
            | RefNode::ConstantSelect(_)
            | RefNode::NonrangeSelect(_)
    )
}
