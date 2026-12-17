//! The opening and closing keyword of each body, which end a statement.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::{F_CLOSES_BODY, F_STMT_RESET};

#[derive(Default)]
pub(crate) struct BodyResets {
    keyword_depth: u32,
    last_keywords: Vec<Option<usize>>,
}

impl Rule for BodyResets {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        if let RefNode::Keyword(keyword) = node {
            if self.keyword_depth == 0 {
                if let Some(last) = self.last_keywords.last_mut() {
                    *last = w.token_at(keyword.nodes.0.offset);
                }
            }
            self.keyword_depth += 1;
            return Leave::Call;
        }
        let is_body = has_closing_keyword(node);
        if is_body {
            self.last_keywords.push(None);
        }
        Leave::when(is_body)
    }

    fn leave(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>, span: Range<usize>) {
        if matches!(node, RefNode::Keyword(_)) {
            self.keyword_depth -= 1;
            return;
        }
        if !span.is_empty() {
            w.flags[span.start] |= F_STMT_RESET;
        }
        if let Some(Some(last)) = self.last_keywords.pop() {
            w.flags[last] |= F_STMT_RESET | F_CLOSES_BODY;
        }
    }
}

fn has_closing_keyword(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::ModuleDeclarationAnsi(_)
            | RefNode::ModuleDeclarationNonansi(_)
            | RefNode::SeqBlock(_)
            | RefNode::ParBlock(_)
            | RefNode::GenerateBlockMultiple(_)
            | RefNode::GenerateRegion(_)
            | RefNode::PackageDeclaration(_)
            | RefNode::InterfaceDeclaration(_)
            | RefNode::ProgramDeclaration(_)
            | RefNode::FunctionDeclaration(_)
            | RefNode::TaskDeclaration(_)
            | RefNode::ClassDeclaration(_)
            | RefNode::ClassConstructorDeclaration(_)
            | RefNode::InterfaceClassDeclaration(_)
            | RefNode::ClockingDeclarationLocal(_)
            | RefNode::SpecifyBlock(_)
            | RefNode::CheckerDeclaration(_)
            | RefNode::CovergroupDeclaration(_)
            | RefNode::UdpDeclaration(_)
            | RefNode::ConfigDeclaration(_)
            | RefNode::CaseGenerateConstruct(_)
            | RefNode::CaseStatementNormal(_)
            | RefNode::CaseStatementMatches(_)
            | RefNode::CaseStatementInside(_)
            | RefNode::RandcaseStatement(_)
            | RefNode::RandsequenceStatement(_)
            | RefNode::CombinationalBody(_)
            | RefNode::SequentialBody(_)
            | RefNode::PropertyDeclaration(_)
            | RefNode::SequenceDeclaration(_)
    )
}
