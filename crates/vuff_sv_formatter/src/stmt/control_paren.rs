//! The `(` after `if`, `case`, `wait` and the loop keywords.

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::F_CONTROL_PAREN;

#[derive(Default)]
pub(crate) struct ControlParens {
    pending: u32,
}

impl Rule for ControlParens {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        match node {
            RefNode::CaseStatementNormal(_)
            | RefNode::CaseStatementMatches(_)
            | RefNode::CaseStatementInside(_)
            | RefNode::LoopStatementWhile(_)
            | RefNode::LoopStatementFor(_)
            | RefNode::LoopStatementDoWhile(_)
            | RefNode::LoopStatementRepeat(_)
            | RefNode::LoopStatementForeach(_)
            | RefNode::WaitStatementWait(_)
            | RefNode::WaitStatementOrder(_) => self.pending += 1,
            RefNode::CondPredicate(_) => {
                if let Some(&paren) = w.open_parens.last() {
                    if paren > 0 && w.tokens[paren - 1].text == "if" {
                        w.flags[paren] |= F_CONTROL_PAREN;
                    }
                }
            }
            _ => {}
        }
        Leave::Skip
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        if self.pending > 0 && w.tokens[index].text == "(" {
            w.flags[index] |= F_CONTROL_PAREN;
            self.pending -= 1;
        }
    }
}
