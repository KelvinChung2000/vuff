//! Indent depth of each token, from the CST nodes that enclose it.

use std::ops::Range;

use vuff_sv_ast::{
    ConstraintExpression, ConstraintSet, FunctionStatementOrNull, GenerateBlock, GenerateItem,
    IfGenerateConstruct, ModuleItem, RefNode, StatementItem, StatementOrNull,
};

use crate::analyze::{Leave, Rule, Walk};
use crate::parent::{ParentKind, SubroutineBody};

#[derive(Default)]
pub(crate) struct IndentMap {
    depth: u32,
    added: Vec<u32>,
    package_depth: u32,
    bodies: Vec<Option<SubroutineBody>>,
    super_call: Range<usize>,
    else_if: Option<*const GenerateItem>,
}

impl Rule for IndentMap {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        let added = self.added_depth(w, node);
        let kind = ParentKind::of(node);
        match kind {
            ParentKind::Package => self.package_depth += 1,
            ParentKind::Block => self.bodies.push(None),
            ParentKind::Subroutine(body) => self.bodies.push(Some(body)),
            _ => {}
        }
        match node {
            RefNode::IfGenerateConstruct(construct) => self.else_if = else_if_item(construct),
            RefNode::ClassConstructorDeclaration(c) => {
                self.super_call = c.nodes.6.as_ref().map_or(0..0, |(keyword, _, _, _, semi)| {
                    keyword.nodes.0.offset..semi.nodes.0.offset + 1
                });
            }
            _ => {}
        }
        self.depth += added;
        let needs_leave = added > 0 || kind.opens_indent_scope();
        if needs_leave {
            self.added.push(added);
        }
        Leave::when(needs_leave)
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        let in_super_call = self.super_call.contains(&w.tokens[index].offset);
        w.cst_depth[index] = self.depth + u32::from(in_super_call);
    }

    fn leave(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>, _: Range<usize>) {
        self.depth -= self.added.pop().unwrap_or_default();
        match ParentKind::of(node) {
            ParentKind::Package => self.package_depth -= 1,
            ParentKind::Block | ParentKind::Subroutine(_) => {
                self.bodies.pop();
            }
            _ => {}
        }
    }
}

impl IndentMap {
    fn added_depth(&self, w: &Walk<'_>, node: &RefNode<'_>) -> u32 {
        let parent = w.parent();
        match node {
            RefNode::AttributeInstance(_) => u32::from(parent == Some(ParentKind::Package)),
            RefNode::PackageItem(_) => u32::from(self.package_depth > 0),
            RefNode::PackageImportDeclaration(_) => {
                u32::from(parent == Some(ParentKind::DesignHeader))
            }
            RefNode::Statement(s) => u32::from(
                parent.is_some_and(ParentKind::has_implicit_block)
                    && w.starts_source_line()
                    && !is_block_or_timing(&s.nodes.2),
            ),
            RefNode::StatementOrNull(s) => self.statement_depth(w, s),
            RefNode::FunctionStatementOrNull(FunctionStatementOrNull::Statement(s)) => {
                self.subroutine_depth(&s.nodes.0.nodes.2)
            }
            RefNode::BlockItemDeclaration(_) => {
                u32::from(parent == Some(ParentKind::Block) || self.subroutine().is_some())
            }
            RefNode::TfItemDeclaration(_) => u32::from(self.subroutine().is_some()),
            RefNode::GenerateItem(item) => {
                let continues_else = self.else_if.is_some_and(|p| std::ptr::eq(*item, p));
                let follows_header =
                    parent == Some(ParentKind::GenerateBlock) && !w.starts_source_line();
                u32::from(!continues_else && !follows_header)
            }
            RefNode::AssertionVariableDeclaration(_)
            | RefNode::PropertySpec(_)
            | RefNode::SequenceExpr(_) => u32::from(parent == Some(ParentKind::Assertion)),
            RefNode::ConstraintSet(ConstraintSet::ConstraintExpression(expression)) => {
                u32::from(!matches!(**expression, ConstraintExpression::If(_)))
            }
            RefNode::CaseItemNondefault(_)
            | RefNode::CaseInsideItemNondefault(_)
            | RefNode::CaseItemDefault(_)
            | RefNode::CasePatternItemNondefault(_)
            | RefNode::RandcaseItem(_)
            | RefNode::CaseGenerateItemNondefault(_)
            | RefNode::CaseGenerateItemDefault(_)
            | RefNode::ClassItem(_)
            | RefNode::CoverageSpecOrOption(_)
            | RefNode::ClockingItem(_)
            | RefNode::UdpBody(_)
            | RefNode::NonPortModuleItem(_)
            | RefNode::ModuleItem(ModuleItem::PortDeclaration(_))
            | RefNode::NonPortInterfaceItem(_)
            | RefNode::NonPortProgramItem(_)
            | RefNode::InterfaceClassItem(_)
            | RefNode::SpecifyItem(_)
            | RefNode::Production(_)
            | RefNode::UdpPortDeclaration(_)
            | RefNode::CombinationalEntry(_)
            | RefNode::SequentialEntry(_)
            | RefNode::DesignStatement(_)
            | RefNode::ConfigRuleStatement(_)
            | RefNode::CheckerOrGenerateItem(_) => 1,
            _ => 0,
        }
    }

    fn statement_depth(&self, w: &Walk<'_>, statement: &StatementOrNull) -> u32 {
        let parent = w.parent();
        let in_body = parent.is_some_and(|p| p.has_implicit_block() || p == ParentKind::CaseItem);
        if in_body && !w.starts_source_line() {
            return 0;
        }
        match statement {
            StatementOrNull::Attribute(_) => {
                u32::from(parent != Some(ParentKind::Other) || self.subroutine().is_some())
            }
            StatementOrNull::Statement(_) if parent == Some(ParentKind::Block) => 1,
            StatementOrNull::Statement(s) if in_body => u32::from(!is_block_or_timing(&s.nodes.2)),
            StatementOrNull::Statement(s) => self.subroutine_depth(&s.nodes.2),
        }
    }

    fn subroutine(&self) -> Option<SubroutineBody> {
        self.bodies.last().copied().flatten()
    }

    fn subroutine_depth(&self, item: &StatementItem) -> u32 {
        u32::from(match self.subroutine() {
            None => false,
            Some(SubroutineBody::SingleStatement) => !matches!(item, StatementItem::SeqBlock(_)),
            Some(SubroutineBody::Other) => true,
        })
    }
}

fn is_block_or_timing(item: &StatementItem) -> bool {
    matches!(
        item,
        StatementItem::SeqBlock(_)
            | StatementItem::ParBlock(_)
            | StatementItem::ProceduralTimingControlStatement(_)
    )
}

fn else_if_item(construct: &IfGenerateConstruct) -> Option<*const GenerateItem> {
    let (_, GenerateBlock::GenerateItem(item)) = construct.nodes.3.as_ref()? else {
        return None;
    };
    item.as_ref()
        .into_iter()
        .find(|n| {
            matches!(
                n,
                RefNode::IfGenerateConstruct(_) | RefNode::Keyword(_) | RefNode::Locate(_)
            )
        })
        .is_some_and(|n| matches!(n, RefNode::IfGenerateConstruct(_)))
        .then_some(std::ptr::from_ref(item.as_ref()))
}
