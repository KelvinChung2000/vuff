//! Operators that stay tight to their operand: unary, polarity, `@(*)` and
//! the sign of an exponent.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::F_PREFIX_OP;

#[derive(Default)]
pub(crate) struct PrefixOperators {
    depth: u32,
}

impl Rule for PrefixOperators {
    fn enter(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        let is_tracked = is_prefix(node);
        self.depth += u32::from(is_tracked);
        Leave::when(is_tracked)
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        if self.depth > 0 && !matches!(w.tokens[index].text, "@" | "(" | ")") {
            w.flags[index] |= F_PREFIX_OP;
        }
    }

    fn leave(&mut self, _: &mut Walk<'_>, _: &RefNode<'_>, _: Range<usize>) {
        self.depth -= 1;
    }
}

fn is_prefix(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::UnaryOperator(_)
            | RefNode::PolarityOperator(_)
            | RefNode::EventControlParenAsterisk(_)
            | RefNode::RealNumberFloating(_)
    )
}
