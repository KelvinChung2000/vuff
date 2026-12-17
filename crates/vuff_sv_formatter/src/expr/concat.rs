//! Braces of concatenations, replications and assignment patterns.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::{F_CONCAT_BEFORE_OPEN, F_CONCAT_CLOSE, F_CONCAT_OPEN};

#[derive(Default)]
pub(crate) struct ConcatBraces {
    depth: u32,
    replication_opens: Vec<u32>,
}

impl Rule for ConcatBraces {
    fn enter(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        let is_replication = is_replication(node);
        if is_replication {
            self.replication_opens.push(0);
        }
        let is_tracked = is_replication || is_concat(node);
        self.depth += u32::from(is_tracked);
        Leave::when(is_tracked)
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        if self.depth == 0 {
            return;
        }
        match w.tokens[index].text {
            "{" => {
                w.flags[index] |= F_CONCAT_OPEN;
                if let Some(opens) = self.replication_opens.last_mut() {
                    *opens += 1;
                    if *opens == 2 {
                        w.flags[index] |= F_CONCAT_BEFORE_OPEN;
                    }
                }
            }
            "}" => w.flags[index] |= F_CONCAT_CLOSE,
            _ => {}
        }
    }

    fn leave(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>, _: Range<usize>) {
        if is_replication(node) {
            self.replication_opens.pop();
        }
        self.depth -= 1;
    }
}

fn is_replication(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::MultipleConcatenation(_)
            | RefNode::ConstantMultipleConcatenation(_)
            | RefNode::ModulePathMultipleConcatenation(_)
    )
}

fn is_concat(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::Concatenation(_)
            | RefNode::ConstantConcatenation(_)
            | RefNode::ModulePathConcatenation(_)
            | RefNode::StreamConcatenation(_)
            | RefNode::StreamingConcatenation(_)
            | RefNode::EmptyUnpackedArrayConcatenation(_)
            | RefNode::AssignmentPatternExpression(_)
            | RefNode::AssignmentPattern(_)
    )
}
