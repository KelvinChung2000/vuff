//! Per-token structural indent depth, computed once by walking the CST.
//! Combined with the token-level block depth tracked in `verbatim`
//! (brackets, `begin`/`end`, `case`/`endcase`, `fork`/`join*`) to form the
//! total depth used for re-indenting new lines.
//!
//! CST contributions here cover structure that has no literal open/close
//! tokens: module-body items and the implicit-begin body of
//! `if` / `for` / `while` / `always*` / `initial` / `final`.

use std::ops::Range;

use vuff_sv_ast::{
    ClassConstructorDeclaration, ConstraintExpression, ConstraintSet, DirectiveDetail,
    DirectiveKind, FunctionStatementOrNull, GenerateBlock, GenerateItem, IfGenerateConstruct,
    ModuleItem, NodeEvent, Parsed, PpRange, RefNode, Statement, StatementItem, StatementOrNull,
    SyntaxTree, Token,
};

use crate::expr::call_site;
use crate::extent::{first_offset, TokenExtent};
use crate::tokens::delimiters::is_closer;
use crate::trivia::TriviaMap;

#[derive(Debug, Default)]
pub(crate) struct DirectiveLines {
    pub(crate) starts: Vec<bool>,
    pub(crate) resumes: Vec<bool>,
    pub(crate) contains: Vec<bool>,
}

pub(crate) fn place_directive_lines(
    parsed: &Parsed,
    tokens: &[Token<'_>],
    closes_body: &[bool],
    cst_depth: &mut [u32],
) -> DirectiveLines {
    let mut lines = DirectiveLines {
        starts: vec![false; tokens.len()],
        resumes: vec![false; tokens.len()],
        contains: vec![false; tokens.len()],
    };
    let mut directives: Vec<Range<usize>> = parsed
        .tree
        .directives()
        .iter()
        .filter(|d| d.original_path == parsed.original_path && stays_in_token_stream(d.kind))
        .filter_map(|d| d.pp_range.as_ref())
        .map(|pp| {
            tokens.partition_point(|t| t.offset < pp.begin)
                ..tokens.partition_point(|t| t.offset < pp.end)
        })
        .filter(|range| !range.is_empty())
        .collect();
    directives.sort_by_key(|range| range.start);

    for range in directives.into_iter().rev() {
        let next = range.end;
        let depth = if next == tokens.len() {
            0
        } else {
            let leaves_body = closes_body[next] && !is_closer(tokens[next].text);
            cst_depth[next] + u32::from(leaves_body)
        };
        lines.starts[range.start] = true;
        if next < tokens.len() {
            lines.resumes[next] = true;
        }
        lines.contains[range.clone()].fill(true);
        cst_depth[range].fill(depth);
    }
    lines
}

fn stays_in_token_stream(kind: DirectiveKind) -> bool {
    !matches!(
        kind,
        DirectiveKind::IfdefChain | DirectiveKind::MacroUsage | DirectiveKind::PositionMacro
    )
}

/// Number of `\`ifdef`/`\`ifndef`/etc. branch bodies enclosing each token.
/// Used to indent active code one level deeper per enclosing chain so the
/// chain's keyword can sit one level outside its body. Tokens outside any
/// chain get `0`.
pub(crate) fn chain_depth_map(parsed: &Parsed, extents: &[TokenExtent]) -> Vec<u32> {
    let intervals = collect_body_intervals(parsed);
    extents
        .iter()
        .map(|e| chain_depth_at(&intervals, e.original.begin))
        .collect()
}

/// Byte ranges of the original source whose content sits one level deeper
/// than the macro-level construct around it: every `` `ifdef `` branch
/// body, and the code between a `` `*_begin `` and a `` `*_end `` call
/// that both expand to nothing.
pub(crate) fn collect_body_intervals(parsed: &Parsed) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut calls: Vec<PpRange> = Vec::new();
    for d in parsed.tree.directives() {
        if d.original_path != parsed.original_path {
            continue;
        }
        match &d.detail {
            DirectiveDetail::IfdefChain(chain) => out.extend(
                chain
                    .branches
                    .iter()
                    .filter_map(|b| b.body_original_range.as_ref())
                    .map(|body| (body.begin, body.end)),
            ),
            DirectiveDetail::MacroUsage(_) if d.pp_range.is_none() => {
                calls.extend(call_site(parsed, d));
            }
            _ => {}
        }
    }
    let blocks = macro_blocks(parsed, calls, &out);
    out.extend(blocks);
    out
}

fn macro_blocks(
    parsed: &Parsed,
    mut calls: Vec<PpRange>,
    branches: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    calls.sort_by_key(|call| call.begin);
    let mut blocks = Vec::new();
    let mut open: Vec<&PpRange> = Vec::new();
    for call in &calls {
        let text = &parsed.original[call.begin + "`".len()..call.end];
        let name_len = text
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(text.len());
        let name = text[..name_len].to_ascii_lowercase();
        if name.ends_with("_begin") {
            open.push(call);
        } else if name.ends_with("_end") {
            if let Some(opener) = open.pop() {
                if chain_depth_at(branches, opener.begin) == chain_depth_at(branches, call.begin) {
                    blocks.push((opener.end, call.begin));
                }
            }
        }
    }
    blocks
}

/// Count of body intervals containing `pos` (linear; the count is
/// always small in practice).
pub(crate) fn chain_depth_at(intervals: &[(usize, usize)], pos: usize) -> u32 {
    u32::try_from(
        intervals
            .iter()
            .filter(|&&(b, e)| b <= pos && pos < e)
            .count(),
    )
    .unwrap_or(0)
}

/// Per-frame record so Leave dedents the exact amount Enter bumped.
/// `kind` is `None` for `Locate` frames (they never bump).
struct Frame {
    delta: u32,
    kind: Option<ParentKind>,
}

pub(crate) fn cst_depth_map(
    tree: &SyntaxTree,
    tokens: &[Token<'_>],
    trivia: &TriviaMap,
) -> Vec<u32> {
    let starts_line = |node: RefNode<'_>| {
        first_offset(node)
            .and_then(|offset| tokens.binary_search_by_key(&offset, |t| t.offset).ok())
            .is_some_and(|first| trivia.slices[first].breaks_line())
    };
    let mut depths = vec![0u32; tokens.len()];
    let mut depth: u32 = 0;
    let mut stack: Vec<Frame> = Vec::new();
    let mut super_call = 0..0;
    let mut else_if: Option<&GenerateItem> = None;

    for ev in tree.into_iter().event() {
        match ev {
            NodeEvent::Enter(RefNode::Locate(loc)) => {
                if let Ok(idx) = tokens.binary_search_by_key(&loc.offset, |t| t.offset) {
                    depths[idx] = depth + u32::from(super_call.contains(&loc.offset));
                }
                stack.push(Frame {
                    delta: 0,
                    kind: None,
                });
            }
            NodeEvent::Enter(node) => {
                if let RefNode::ClassConstructorDeclaration(constructor) = node {
                    super_call = super_call_extent(constructor);
                }
                if let RefNode::IfGenerateConstruct(construct) = node {
                    else_if = else_if_item(construct);
                }
                let parent = stack.iter().rev().find_map(|f| f.kind.as_ref().copied());
                // True when the nearest enclosing fn-task-body or seq-block
                // is the fn-task-body — i.e. we're at the outer body level
                // of a function/task with no intervening begin/end. Used to
                // give that outer level its implicit body indent.
                let outer_fn_task = stack
                    .iter()
                    .rev()
                    .find_map(|f| match f.kind {
                        Some(ParentKind::SeqOrParBlock) => Some(None),
                        Some(ParentKind::FunctionTaskBody(body)) => Some(Some(body)),
                        _ => None,
                    })
                    .flatten();
                let in_package = stack
                    .iter()
                    .any(|f| matches!(f.kind, Some(ParentKind::PackageDecl)));
                let continues_else = matches!(
                    (&node, else_if),
                    (RefNode::GenerateItem(item), Some(else_if)) if std::ptr::eq(*item, else_if)
                );
                let follows_header = is_body_slot(&node, parent) && !starts_line(node.clone());
                let bump = if continues_else || follows_header {
                    0
                } else {
                    decide_bump(&node, parent, outer_fn_task, in_package)
                };
                depth += bump;
                stack.push(Frame {
                    delta: bump,
                    kind: Some(kind_of(&node)),
                });
            }
            NodeEvent::Leave(_) => {
                if let Some(f) = stack.pop() {
                    depth -= f.delta;
                }
            }
        }
    }
    depths
}

/// The body of a construct without `begin`.
fn is_body_slot(node: &RefNode<'_>, parent: Option<ParentKind>) -> bool {
    match node {
        RefNode::Statement(_) | RefNode::StatementOrNull(_) => matches!(
            parent,
            Some(
                ParentKind::AlwaysLike
                    | ParentKind::ConditionalStatement
                    | ParentKind::LoopStatement
                    | ParentKind::ProceduralTimingCtl
                    | ParentKind::CaseItem
            )
        ),
        RefNode::GenerateItem(_) => parent == Some(ParentKind::GenerateBody),
        _ => false,
    }
}

fn else_if_item(construct: &IfGenerateConstruct) -> Option<&GenerateItem> {
    let Some((_, GenerateBlock::GenerateItem(item))) = &construct.nodes.3 else {
        return None;
    };
    let starts_with_if = item
        .as_ref()
        .into_iter()
        .find(|node| {
            matches!(
                node,
                RefNode::IfGenerateConstruct(_) | RefNode::Keyword(_) | RefNode::Locate(_)
            )
        })
        .is_some_and(|node| matches!(node, RefNode::IfGenerateConstruct(_)));
    starts_with_if.then_some(item)
}

fn super_call_extent(constructor: &ClassConstructorDeclaration) -> Range<usize> {
    constructor
        .nodes
        .6
        .as_ref()
        .map_or(0..0, |(super_keyword, _, _, _, semicolon)| {
            super_keyword.nodes.0.offset..semicolon.nodes.0.offset + ";".len()
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubroutineBody {
    SingleStatement,
    Other,
}

impl SubroutineBody {
    fn of<T>(statements: &[T]) -> ParentKind {
        ParentKind::FunctionTaskBody(match statements {
            [_] => Self::SingleStatement,
            _ => Self::Other,
        })
    }

    fn statement_bump(self, item: &StatementItem) -> u32 {
        let is_whole_body_block =
            self == Self::SingleStatement && matches!(item, StatementItem::SeqBlock(_));
        u32::from(!is_whole_body_block)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParentKind {
    AlwaysLike,                       // AlwaysConstruct / InitialConstruct / FinalConstruct
    ConditionalStatement,             // if / else if / else
    LoopStatement,                    // for/while/forever/repeat/do-while/foreach
    ProceduralTimingCtl,              // @(...)
    SeqOrParBlock,                    // begin...end / fork...join
    CaseItem,                         // case arm
    FunctionTaskBody(SubroutineBody), // function...endfunction / task...endtask body
    GenerateBody,                     // if / for / case generate arm
    PackageDecl,                      // package...endpackage — distinguishes a real
    // package body from a top-level Description::PackageItem
    // (a stray declaration at file scope).
    DesignHeader,  // module / interface / program … ;
    AssertionDecl, // property...endproperty / sequence...endsequence
    // Other node kinds we don't care about, but they still shadow further
    // ancestors in the immediate-parent search so transitive structural
    // relationships don't accidentally double-bump indent.
    Other,
}

fn kind_of(node: &RefNode<'_>) -> ParentKind {
    match node {
        RefNode::AlwaysConstruct(_) | RefNode::InitialConstruct(_) | RefNode::FinalConstruct(_) => {
            ParentKind::AlwaysLike
        }
        RefNode::ConditionalStatement(_) => ParentKind::ConditionalStatement,
        RefNode::LoopStatement(_)
        | RefNode::LoopStatementForever(_)
        | RefNode::LoopStatementRepeat(_)
        | RefNode::LoopStatementWhile(_)
        | RefNode::LoopStatementFor(_)
        | RefNode::LoopStatementDoWhile(_)
        | RefNode::LoopStatementForeach(_) => ParentKind::LoopStatement,
        RefNode::ProceduralTimingControlStatement(_) => ParentKind::ProceduralTimingCtl,
        RefNode::SeqBlock(_) | RefNode::ParBlock(_) => ParentKind::SeqOrParBlock,
        RefNode::FunctionBodyDeclarationWithoutPort(body) => SubroutineBody::of(&body.nodes.5),
        RefNode::FunctionBodyDeclarationWithPort(body) => SubroutineBody::of(&body.nodes.6),
        RefNode::TaskBodyDeclarationWithoutPort(body) => SubroutineBody::of(&body.nodes.4),
        RefNode::TaskBodyDeclarationWithPort(body) => SubroutineBody::of(&body.nodes.5),
        RefNode::ClassConstructorDeclaration(body) => SubroutineBody::of(&body.nodes.7),
        RefNode::GenerateBlock(_) => ParentKind::GenerateBody,
        RefNode::PackageDeclaration(_) => ParentKind::PackageDecl,
        RefNode::ModuleAnsiHeader(_)
        | RefNode::ModuleNonansiHeader(_)
        | RefNode::InterfaceAnsiHeader(_)
        | RefNode::InterfaceNonansiHeader(_)
        | RefNode::ProgramAnsiHeader(_)
        | RefNode::ProgramNonansiHeader(_) => ParentKind::DesignHeader,
        RefNode::PropertyDeclaration(_) | RefNode::SequenceDeclaration(_) => {
            ParentKind::AssertionDecl
        }
        RefNode::CaseItemNondefault(_)
        | RefNode::CaseItemDefault(_)
        | RefNode::CasePatternItemNondefault(_)
        | RefNode::CaseInsideItemNondefault(_)
        | RefNode::RandcaseItem(_) => ParentKind::CaseItem,
        _ => ParentKind::Other,
    }
}

fn decide_bump(
    node: &RefNode<'_>,
    parent: Option<ParentKind>,
    outer_fn_task: Option<SubroutineBody>,
    in_package: bool,
) -> u32 {
    match node {
        // Module-body / case-arm / generate-body items. Each one sits
        // one level deeper than its surrounding container.
        RefNode::NonPortModuleItem(_)
        | RefNode::ModuleItem(ModuleItem::PortDeclaration(_))
        | RefNode::CaseItemNondefault(_)
        | RefNode::CaseItemDefault(_)
        | RefNode::CasePatternItemNondefault(_)
        | RefNode::CaseInsideItemNondefault(_)
        | RefNode::CaseGenerateItemNondefault(_)
        | RefNode::CaseGenerateItemDefault(_)
        | RefNode::GenerateItem(_)
        | RefNode::NonPortInterfaceItem(_)
        | RefNode::NonPortProgramItem(_)
        | RefNode::CheckerOrGenerateItem(_)
        | RefNode::ClassItem(_)
        | RefNode::InterfaceClassItem(_)
        | RefNode::CoverageSpecOrOption(_)
        | RefNode::ClockingItem(_)
        | RefNode::SpecifyItem(_)
        | RefNode::RandcaseItem(_)
        | RefNode::Production(_)
        | RefNode::UdpPortDeclaration(_)
        | RefNode::UdpBody(_)
        | RefNode::CombinationalEntry(_)
        | RefNode::SequentialEntry(_)
        | RefNode::DesignStatement(_)
        | RefNode::ConfigRuleStatement(_) => 1,
        RefNode::AssertionVariableDeclaration(_)
        | RefNode::PropertySpec(_)
        | RefNode::SequenceExpr(_)
            if parent == Some(ParentKind::AssertionDecl) =>
        {
            1
        }
        RefNode::AttributeInstance(_) if parent == Some(ParentKind::PackageDecl) => 1,
        RefNode::PackageImportDeclaration(_) if parent == Some(ParentKind::DesignHeader) => 1,
        // Package body items only bump when we're actually inside a
        // `package … endpackage`. At top level, sv-parser also wraps
        // stray declarations as `Description::PackageItem`, but those
        // sit at the source-text root with no enclosing indent.
        RefNode::PackageItem(_) if in_package => 1,
        // Block-item declarations sit inside begin/end and inside
        // function/task bodies. The immediate parent is typically a
        // transparent wrapper (FunctionBodyDeclaration, TfItemDeclaration),
        // so we accept either a direct SeqOrParBlock parent OR an outer
        // function/task body context.
        RefNode::BlockItemDeclaration(_) => {
            u32::from(matches!(parent, Some(ParentKind::SeqOrParBlock)) || outer_fn_task.is_some())
        }
        // Tf-item declarations (function/task body declarations and port
        // declarations on non-ANSI subroutines) wrap BlockItemDeclaration —
        // only bump on the outer one to avoid double counting.
        RefNode::TfItemDeclaration(_) if outer_fn_task.is_some() => 1,
        RefNode::Statement(s) => stmt_bump(parent, s),
        RefNode::StatementOrNull(s) => son_bump(parent, s, outer_fn_task),
        // Function-body statements wrap a Statement but appear under
        // FunctionStatementOrNull, not StatementOrNull. The inner Statement
        // sees parent=Other (transparent wrapper) and won't double-bump.
        RefNode::FunctionStatementOrNull(s) => fson_bump(s, outer_fn_task),
        RefNode::ConstraintSet(ConstraintSet::ConstraintExpression(expression)) => {
            u32::from(!matches!(**expression, ConstraintExpression::If(_)))
        }
        _ => 0,
    }
}

/// A `Statement` bumps depth when it's the body slot of a construct that
/// has no block of its own (if / for / while / always* / initial / final /
/// @(...)), UNLESS the body itself is a `begin…end` / `fork…join` block
/// (those handle their depth via their own keyword tokens) or a
/// `ProceduralTimingControlStatement` (which in turn may wrap a block —
/// the inner `StatementOrNull` will decide).
fn stmt_bump(parent: Option<ParentKind>, s: &Statement) -> u32 {
    if wraps_block(&s.nodes.2) || wraps_timing_ctl(&s.nodes.2) {
        return 0;
    }
    match parent {
        Some(
            ParentKind::AlwaysLike
            | ParentKind::ConditionalStatement
            | ParentKind::LoopStatement
            | ParentKind::ProceduralTimingCtl,
        ) => 1,
        _ => 0,
    }
}

fn fson_bump(s: &FunctionStatementOrNull, outer_fn_task: Option<SubroutineBody>) -> u32 {
    match (s, outer_fn_task) {
        (FunctionStatementOrNull::Statement(s), Some(body)) => {
            body.statement_bump(&s.nodes.0.nodes.2)
        }
        _ => 0,
    }
}

fn son_bump(
    parent: Option<ParentKind>,
    s: &StatementOrNull,
    outer_fn_task: Option<SubroutineBody>,
) -> u32 {
    let StatementOrNull::Statement(inner) = s else {
        return u32::from(parent != Some(ParentKind::Other) || outer_fn_task.is_some());
    };
    let item = &inner.nodes.2;
    match parent {
        // Inside a SeqBlock / ParBlock, every body-StatementOrNull is a
        // proper child and therefore bumps — the surrounding begin/end
        // (or fork/join) sit at the block's *parent* depth because they
        // are siblings of these children, not children of them. The
        // content-is-block exclusion does not apply here because nested
        // blocks genuinely sit one level deeper than their enclosing
        // block.
        Some(ParentKind::SeqOrParBlock) => 1,
        // For body slots of control-flow constructs (if / for / while /
        // always / initial / final / @(...)) we want an *implicit* +1
        // only when there's no explicit block — i.e., when the body
        // isn't itself a SeqBlock / ParBlock / ProceduralTimingControl.
        Some(
            ParentKind::AlwaysLike
            | ParentKind::ConditionalStatement
            | ParentKind::LoopStatement
            | ParentKind::ProceduralTimingCtl
            | ParentKind::CaseItem,
        ) => u32::from(!wraps_block(item) && !wraps_timing_ctl(item)),
        // Task bodies use plain StatementOrNull (not FunctionStatementOrNull)
        // and reach this fn through a transparent wrapper.
        _ => outer_fn_task.map_or(0, |body| body.statement_bump(item)),
    }
}

fn wraps_block(item: &StatementItem) -> bool {
    matches!(
        item,
        StatementItem::SeqBlock(_) | StatementItem::ParBlock(_)
    )
}

fn wraps_timing_ctl(item: &StatementItem) -> bool {
    matches!(item, StatementItem::ProceduralTimingControlStatement(_))
}
