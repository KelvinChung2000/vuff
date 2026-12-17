//! Edits that resolve a finding, taken from the node that caused it.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use sv_parser::{
    unwrap_node, AlwaysConstruct, DirectiveKind, Expression, ExpressionBinary, Locate, NodeEvent,
    RefNode, SyntaxTree,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applicability {
    /// The edit cannot change what the code means.
    Safe,
    /// The edit changes simulation behaviour, so a person must choose it.
    Unsafe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// Byte range in the linted text.
    pub range: Range<usize>,
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub title: &'static str,
    pub applicability: Applicability,
    pub edits: Vec<Edit>,
}

/// Maps nodes back to the linted text.
pub(crate) struct Origins<'a> {
    pub(crate) src: &'a str,
    pub(crate) path: &'a Path,
    pub(crate) tree: &'a SyntaxTree,
}

impl Origins<'_> {
    /// The text between the first and the last token of a node. `None` when
    /// a macro expansion or another file supplies a part of it.
    fn span(&self, first: &Locate, last: &Locate) -> Option<Range<usize>> {
        let (first_path, begin) = self.tree.get_origin(first)?;
        let (last_path, last_begin) = self.tree.get_origin(last)?;
        let is_written_here = first_path == self.path
            && last_path == self.path
            && last_begin.checked_sub(begin) == last.offset.checked_sub(first.offset)
            && !self.is_in_macro_body(begin);
        let range = begin..last_begin + last.len;
        (is_written_here && self.src.get(range.clone()).is_some()).then_some(range)
    }

    /// Every call of a macro shares its body, so no single call may edit it.
    fn is_in_macro_body(&self, offset: usize) -> bool {
        self.tree.directives().iter().any(|directive| {
            matches!(directive.kind, DirectiveKind::Define)
                && directive.original_path == self.path
                && (directive.original_range.begin..directive.original_range.end).contains(&offset)
        })
    }

    fn node_span<'b>(&self, node: impl Into<RefNode<'b>>) -> Option<Range<usize>> {
        let tokens = tokens(node.into());
        self.span(tokens.first()?, tokens.last()?)
    }

    pub(crate) fn node_start(&self, node: RefNode<'_>) -> Option<usize> {
        let first = *tokens(node).first()?;
        self.span(&first, &first).map(|range| range.start)
    }

    fn replace(&self, locate: &Locate, replacement: &str) -> Option<Edit> {
        Some(Edit {
            range: self.span(locate, locate)?,
            replacement: replacement.to_owned(),
        })
    }
}

/// The tokens of `node` without white space and comments.
fn tokens(node: RefNode<'_>) -> Vec<Locate> {
    let mut trivia_depth = 0_usize;
    let mut tokens = Vec::new();
    for event in node.into_iter().event() {
        match event {
            NodeEvent::Enter(RefNode::WhiteSpace(_)) => trivia_depth += 1,
            NodeEvent::Leave(RefNode::WhiteSpace(_)) => trivia_depth -= 1,
            NodeEvent::Enter(RefNode::Locate(locate)) if trivia_depth == 0 => tokens.push(*locate),
            _ => {}
        }
    }
    tokens
}

/// The fix for a failure of `rule` at `node`.
pub(crate) fn fix_for(rule: &str, node: &RefNode<'_>, origins: &Origins<'_>) -> Option<Fix> {
    match (rule, node) {
        ("eventlist_or", RefNode::EventExpressionOr(list)) => {
            let (before, keyword, _) = &list.nodes;
            let keyword = origins.span(&keyword.nodes.0, &keyword.nodes.0)?;
            let before = origins.node_span(before)?.end;
            let gap_is_blank = origins.src.get(before..keyword.start)?.trim().is_empty();
            let begin = if gap_is_blank { before } else { keyword.start };
            Some(Fix {
                title: "Replace `or` with a comma",
                applicability: Applicability::Safe,
                edits: vec![Edit {
                    range: begin..keyword.end,
                    replacement: ",".to_owned(),
                }],
            })
        }
        ("function_with_automatic", RefNode::FunctionDeclaration(function)) => {
            let (keyword, lifetime, _) = &function.nodes;
            let edit = if let Some(lifetime) = lifetime {
                Edit {
                    range: origins.node_span(lifetime)?,
                    replacement: "automatic".to_owned(),
                }
            } else {
                let end = origins.span(&keyword.nodes.0, &keyword.nodes.0)?.end;
                Edit {
                    range: end..end,
                    replacement: " automatic".to_owned(),
                }
            };
            Some(Fix {
                title: "Make the function `automatic`",
                applicability: Applicability::Unsafe,
                edits: vec![edit],
            })
        }
        ("general_always_level_sensitive", RefNode::AlwaysConstruct(always)) => {
            let Some(RefNode::EventControlEventExpression(control)) =
                unwrap_node!(*always, EventControlEventExpression)
            else {
                return None;
            };
            let (open, _, close) = &control.nodes.1.nodes;
            Some(Fix {
                title: "Replace the event list with `*`",
                applicability: Applicability::Unsafe,
                edits: vec![Edit {
                    range: origins.span(&open.nodes.0, &close.nodes.0)?,
                    replacement: "*".to_owned(),
                }],
            })
        }
        ("non_blocking_assignment_in_always_comb", RefNode::AlwaysConstruct(always)) => Some(Fix {
            title: "Replace each `<=` assignment with `=`",
            applicability: Applicability::Unsafe,
            edits: non_blocking_operators(always)
                .iter()
                .map(|operator| origins.replace(operator, "="))
                .collect::<Option<_>>()?,
        }),
        _ => None,
    }
}

fn non_blocking_operators(always: &AlwaysConstruct) -> Vec<Locate> {
    let mut operators: Vec<Locate> = Vec::new();
    for node in always {
        if let RefNode::NonblockingAssignment(assignment) = node {
            operators.push(assignment.nodes.1.nodes.0);
        }
    }
    operators
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Comparison,
    Bitwise,
    /// Binds tighter than a comparison.
    Arithmetic,
    /// Binds looser than a bitwise operator.
    Logical,
}

impl Operator {
    fn classify(text: &str) -> Self {
        match text {
            ">=" | ">" | "<" | "<=" | "==" | "!=" | "===" | "!==" | "==?" | "!=?" => {
                Self::Comparison
            }
            "&" | "|" | "^" | "^~" | "~^" => Self::Bitwise,
            "&&" | "||" | "->" | "<->" => Self::Logical,
            _ => Self::Arithmetic,
        }
    }
}

/// Finds comparisons that a bitwise operator takes as an operand without
/// brackets, as in `a == b & c`. The parser nests a chain of operators to the
/// right whatever their precedence, so a chain is judged as a flat list.
#[derive(Default)]
pub(crate) struct ConfusingPrecedence {
    inner_links: HashSet<*const ExpressionBinary>,
}

pub(crate) enum Precedence {
    Clear,
    Confusing(Option<Fix>),
}

impl ConfusingPrecedence {
    pub(crate) fn check(
        &mut self,
        outermost: &ExpressionBinary,
        origins: &Origins<'_>,
    ) -> Precedence {
        if self.inner_links.contains(&std::ptr::from_ref(outermost)) {
            return Precedence::Clear;
        }
        let mut operands: Vec<&Expression> = Vec::new();
        let mut operators: Vec<Operator> = Vec::new();
        self.flatten(outermost, origins.tree, &mut operands, &mut operators);

        let is_grouping =
            |operator: &Operator| matches!(operator, Operator::Bitwise | Operator::Logical);
        let mut comparisons: Vec<(&Expression, &Expression)> = Vec::new();
        let mut begin = 0_usize;
        for end in 0..=operators.len() {
            if operators
                .get(end)
                .is_some_and(|operator| !is_grouping(operator))
            {
                continue;
            }
            let beside_bitwise = [begin.checked_sub(1), Some(end)]
                .into_iter()
                .flatten()
                .any(|index| operators.get(index) == Some(&Operator::Bitwise));
            if beside_bitwise && operators[begin..end].contains(&Operator::Comparison) {
                comparisons.push((operands[begin], operands[end]));
            }
            begin = end + 1;
        }
        if comparisons.is_empty() {
            return Precedence::Clear;
        }
        let edits: Option<Vec<[Edit; 2]>> = comparisons
            .into_iter()
            .map(|(first, last)| {
                let (first, last) = (tokens(first.into()), tokens(last.into()));
                let range = origins.span(first.first()?, last.last()?)?;
                Some(
                    [(range.start, "("), (range.end, ")")].map(|(offset, bracket)| Edit {
                        range: offset..offset,
                        replacement: bracket.to_owned(),
                    }),
                )
            })
            .collect();
        Precedence::Confusing(edits.map(|edits| Fix {
            title: "Put brackets around the comparison",
            applicability: Applicability::Safe,
            edits: edits.into_iter().flatten().collect(),
        }))
    }

    fn flatten<'a>(
        &mut self,
        binary: &'a ExpressionBinary,
        tree: &SyntaxTree,
        operands: &mut Vec<&'a Expression>,
        operators: &mut Vec<Operator>,
    ) {
        let (left, operator, _, right) = &binary.nodes;
        self.operand(left, tree, operands, operators);
        let text = tree.get_str(&operator.nodes.0.nodes.0);
        operators.push(Operator::classify(text.expect("an operator has text")));
        self.operand(right, tree, operands, operators);
    }

    fn operand<'a>(
        &mut self,
        operand: &'a Expression,
        tree: &SyntaxTree,
        operands: &mut Vec<&'a Expression>,
        operators: &mut Vec<Operator>,
    ) {
        match operand {
            Expression::Binary(inner) => {
                self.inner_links.insert(std::ptr::from_ref(&**inner));
                self.flatten(inner, tree, operands, operators);
            }
            _ => operands.push(operand),
        }
    }
}
