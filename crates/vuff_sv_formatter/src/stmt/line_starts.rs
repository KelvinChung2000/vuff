//! Items and statements that each start a line.

use std::ops::Range;

use vuff_sv_ast::{RefNode, Token};

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::{F_AFTER_ITEM, F_CLOSES_BODY, F_STARTS_ITEM};
use crate::parent::ParentKind;
use crate::trivia::header_imports;

#[derive(Default)]
pub(crate) struct LineStarts {
    package_item_attribute: Option<usize>,
}

impl Rule for LineStarts {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        match node {
            RefNode::PackageDeclaration(_) => self.package_item_attribute = None,
            RefNode::AttributeInstance(_) if w.parent() == Some(ParentKind::Package) => {
                self.package_item_attribute.get_or_insert(w.next_token());
            }
            RefNode::SequentialBody(body) => {
                let table_keyword = w.tokens_of(&body.nodes.1);
                mark_item(w, &table_keyword);
            }
            RefNode::ClassConstructorDeclaration(c) => {
                if let Some((super_keyword, ..)) = &c.nodes.6 {
                    let span = w.tokens_of(super_keyword);
                    mark_item(w, &span);
                }
            }
            _ => {
                for import in header_imports(node).iter().skip(1) {
                    let span = w.tokens_of(import);
                    mark_item(w, &span);
                }
            }
        }
        Leave::when(is_item(node, w.parent()))
    }

    fn leave(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>, span: Range<usize>) {
        let attribute = match node {
            RefNode::PackageItem(_) => self.package_item_attribute.take(),
            _ => None,
        };
        mark_item(w, &(attribute.unwrap_or(span.start)..span.end));
    }
}

fn mark_item(w: &mut Walk<'_>, span: &Range<usize>) {
    if span.is_empty() {
        return;
    }
    let is_semicolon = |t: &Token<'_>| t.text == ";";
    if !is_semicolon(&w.tokens[span.start]) {
        w.flags[span.start] |= F_STARTS_ITEM;
    }
    let after = span.end + usize::from(w.tokens.get(span.end).is_some_and(is_semicolon));
    if let Some(flags) = w.flags.get_mut(after) {
        *flags |= F_AFTER_ITEM;
    }
}

pub(crate) fn mark_closing_lines(tokens: &[Token<'_>], flags: &mut [u32]) {
    const CLOSES_AFTER_ITEM: u32 = F_AFTER_ITEM | F_CLOSES_BODY;
    for i in 0..tokens.len() {
        if (flags[i] & CLOSES_AFTER_ITEM) == CLOSES_AFTER_ITEM
            || (i > 0 && tokens[i].text == "else" && tokens[i - 1].text == ";")
        {
            flags[i] |= F_STARTS_ITEM;
        }
    }
}

fn is_item(node: &RefNode<'_>, parent: Option<ParentKind>) -> bool {
    match node {
        RefNode::PackageItem(_) => parent == Some(ParentKind::Package),
        RefNode::StatementOrNull(_) | RefNode::BlockItemDeclaration(_) => {
            matches!(parent, Some(ParentKind::Block | ParentKind::Subroutine(_)))
        }
        RefNode::FunctionStatementOrNull(_) | RefNode::TfItemDeclaration(_) => {
            matches!(parent, Some(ParentKind::Subroutine(_)))
        }
        RefNode::GenerateItem(_) => matches!(
            parent,
            Some(ParentKind::GenerateBlockMultiple | ParentKind::GenerateRegion)
        ),
        RefNode::AssertionVariableDeclaration(_)
        | RefNode::PropertySpec(_)
        | RefNode::SequenceExpr(_) => parent == Some(ParentKind::Assertion),
        RefNode::Description(_)
        | RefNode::TimeunitsDeclaration(_)
        | RefNode::ModuleItem(_)
        | RefNode::NonPortModuleItem(_)
        | RefNode::InterfaceItem(_)
        | RefNode::NonPortInterfaceItem(_)
        | RefNode::ProgramItem(_)
        | RefNode::NonPortProgramItem(_)
        | RefNode::InterfaceClassItem(_)
        | RefNode::ClassItem(_)
        | RefNode::StructUnionMember(_)
        | RefNode::ConstraintBlockItem(_)
        | RefNode::CoverageSpecOrOption(_)
        | RefNode::BinsOrOptions(_)
        | RefNode::CrossBodyItem(_)
        | RefNode::ClockingItem(_)
        | RefNode::SpecifyItem(_)
        | RefNode::Production(_)
        | RefNode::CaseItemNondefault(_)
        | RefNode::CaseInsideItemNondefault(_)
        | RefNode::CaseItemDefault(_)
        | RefNode::CasePatternItemNondefault(_)
        | RefNode::RandcaseItem(_)
        | RefNode::CaseGenerateItemNondefault(_)
        | RefNode::CaseGenerateItemDefault(_)
        | RefNode::UdpPortDeclaration(_)
        | RefNode::UdpBody(_)
        | RefNode::CombinationalEntry(_)
        | RefNode::SequentialEntry(_)
        | RefNode::DesignStatement(_)
        | RefNode::ConfigRuleStatement(_) => true,
        _ => false,
    }
}
