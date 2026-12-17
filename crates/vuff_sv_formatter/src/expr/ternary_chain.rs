//! Nested conditional expressions that the author spread over several lines.

use std::collections::HashMap;
use std::ops::Range;

use vuff_sv_ast::{ConditionalExpression, RefNode};

use crate::analyze::{Leave, Rule, Walk};

#[derive(Default)]
struct Chain {
    questions: Vec<usize>,
    colons: Vec<usize>,
    is_multiline: bool,
}

#[derive(Default)]
pub(crate) struct TernaryChains {
    depth: u32,
    chains: Vec<Chain>,
}

#[derive(Default)]
pub(crate) struct ChainMembers {
    pub(crate) questions: HashMap<usize, (usize, usize)>,
    pub(crate) colons: HashMap<usize, usize>,
}

impl Rule for TernaryChains {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        let RefNode::ConditionalExpression(expression) = node else {
            return Leave::Skip;
        };
        if self.depth == 0 {
            self.chains.push(Chain::default());
        }
        self.depth += 1;
        self.add_link(w, expression);
        Leave::Call
    }

    fn leave(&mut self, _: &mut Walk<'_>, _: &RefNode<'_>, _: Range<usize>) {
        self.depth -= 1;
    }
}

impl TernaryChains {
    fn add_link(&mut self, w: &Walk<'_>, expression: &ConditionalExpression) {
        let question = w.token_at(expression.nodes.1.nodes.0.offset);
        let colon = w.token_at(expression.nodes.4.nodes.0.offset);
        if let (Some(chain), Some(question), Some(colon)) =
            (self.chains.last_mut(), question, colon)
        {
            chain.questions.push(question);
            chain.colons.push(colon);
            chain.is_multiline |= w.parsed.text[w.tokens[colon].end()..]
                .chars()
                .take_while(|c| c.is_whitespace())
                .any(|c| c == '\n');
        }
    }

    pub(crate) fn into_members(self) -> ChainMembers {
        let mut members = ChainMembers::default();
        let multiline = self.chains.into_iter().filter(|c| c.is_multiline);
        for (id, mut chain) in multiline.enumerate() {
            chain.questions.sort_unstable();
            for (position, question) in chain.questions.into_iter().enumerate() {
                members.questions.insert(question, (id, position));
            }
            members
                .colons
                .extend(chain.colons.into_iter().map(|colon| (colon, id)));
        }
        members
    }
}
