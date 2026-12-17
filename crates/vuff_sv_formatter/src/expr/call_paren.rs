//! The `(` of a subroutine or system task call.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::F_CALL_PAREN;

#[derive(Default)]
pub(crate) struct CallParens {
    awaits_paren: Vec<bool>,
}

impl Rule for CallParens {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        if is_system_call(node) {
            self.awaits_paren.push(true);
            return Leave::Call;
        }
        if matches!(node, RefNode::ListOfArguments(_)) {
            if let Some(&paren) = w.open_parens.last() {
                w.flags[paren] |= F_CALL_PAREN;
            }
        }
        Leave::Skip
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        if let Some(awaits) = self.awaits_paren.last_mut() {
            if *awaits && w.tokens[index].text == "(" {
                w.flags[index] |= F_CALL_PAREN;
                *awaits = false;
            }
        }
    }

    fn leave(&mut self, _: &mut Walk<'_>, _: &RefNode<'_>, _: Range<usize>) {
        self.awaits_paren.pop();
    }
}

fn is_system_call(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::SystemTfCallArgOptional(_)
            | RefNode::SystemTfCallArgDataType(_)
            | RefNode::SystemTfCallArgExpression(_)
    )
}
