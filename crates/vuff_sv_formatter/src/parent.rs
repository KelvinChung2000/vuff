//! The kind of CST node that encloses a statement or item.

use vuff_sv_ast::RefNode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubroutineBody {
    SingleStatement,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParentKind {
    Procedure,
    Conditional,
    Loop,
    TimingControl,
    Block,
    CaseItem,
    Subroutine(SubroutineBody),
    GenerateBlock,
    GenerateBlockMultiple,
    GenerateRegion,
    Package,
    DesignHeader,
    Assertion,
    Other,
}

impl ParentKind {
    pub(crate) fn of(node: &RefNode<'_>) -> Self {
        match node {
            RefNode::AlwaysConstruct(_)
            | RefNode::InitialConstruct(_)
            | RefNode::FinalConstruct(_) => Self::Procedure,
            RefNode::ConditionalStatement(_) => Self::Conditional,
            RefNode::LoopStatement(_)
            | RefNode::LoopStatementForever(_)
            | RefNode::LoopStatementWhile(_)
            | RefNode::LoopStatementFor(_)
            | RefNode::LoopStatementDoWhile(_)
            | RefNode::LoopStatementRepeat(_)
            | RefNode::LoopStatementForeach(_) => Self::Loop,
            RefNode::ProceduralTimingControlStatement(_) => Self::TimingControl,
            RefNode::SeqBlock(_) | RefNode::ParBlock(_) => Self::Block,
            RefNode::CaseItemNondefault(_)
            | RefNode::CaseInsideItemNondefault(_)
            | RefNode::CaseItemDefault(_)
            | RefNode::CasePatternItemNondefault(_)
            | RefNode::RandcaseItem(_) => Self::CaseItem,
            RefNode::FunctionBodyDeclarationWithoutPort(b) => Self::subroutine(&b.nodes.5),
            RefNode::FunctionBodyDeclarationWithPort(b) => Self::subroutine(&b.nodes.6),
            RefNode::TaskBodyDeclarationWithoutPort(b) => Self::subroutine(&b.nodes.4),
            RefNode::TaskBodyDeclarationWithPort(b) => Self::subroutine(&b.nodes.5),
            RefNode::ClassConstructorDeclaration(c) => Self::subroutine(&c.nodes.7),
            RefNode::GenerateBlock(_) => Self::GenerateBlock,
            RefNode::GenerateBlockMultiple(_) => Self::GenerateBlockMultiple,
            RefNode::GenerateRegion(_) => Self::GenerateRegion,
            RefNode::PackageDeclaration(_) => Self::Package,
            RefNode::ModuleAnsiHeader(_)
            | RefNode::ModuleNonansiHeader(_)
            | RefNode::InterfaceAnsiHeader(_)
            | RefNode::InterfaceNonansiHeader(_)
            | RefNode::ProgramAnsiHeader(_)
            | RefNode::ProgramNonansiHeader(_) => Self::DesignHeader,
            RefNode::PropertyDeclaration(_) | RefNode::SequenceDeclaration(_) => Self::Assertion,
            _ => Self::Other,
        }
    }

    const fn subroutine<T>(statements: &[T]) -> Self {
        Self::Subroutine(if statements.len() == 1 {
            SubroutineBody::SingleStatement
        } else {
            SubroutineBody::Other
        })
    }

    pub(crate) const fn opens_indent_scope(self) -> bool {
        matches!(self, Self::Package | Self::Block | Self::Subroutine(_))
    }

    pub(crate) const fn has_implicit_block(self) -> bool {
        matches!(
            self,
            Self::Procedure | Self::Conditional | Self::Loop | Self::TimingControl
        )
    }
}
