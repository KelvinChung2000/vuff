//! Tokens inside a streaming concatenation.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::F_IN_STREAMING;

#[derive(Default)]
pub(crate) struct StreamingConcat {
    depth: u32,
}

impl Rule for StreamingConcat {
    fn enter(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        let is_tracked = is_streaming(node);
        self.depth += u32::from(is_tracked);
        Leave::when(is_tracked)
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        if self.depth > 0 {
            w.flags[index] |= F_IN_STREAMING;
        }
    }

    fn leave(&mut self, _: &mut Walk<'_>, _: &RefNode<'_>, _: Range<usize>) {
        self.depth -= 1;
    }
}

fn is_streaming(node: &RefNode<'_>) -> bool {
    matches!(node, RefNode::StreamingConcatenation(_))
}
