//! Edits that resolve a finding, taken from the node that caused it.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use sv_parser::{
    unwrap_node, DirectiveKind, Expression, ExpressionBinary, Locate, NodeEvent, RefNode,
    SyntaxTree,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applicability {
    Safe,
    Unsafe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub title: &'static str,
    pub applicability: Applicability,
    pub edits: Vec<Edit>,
}

pub(crate) struct Origins<'a> {
    pub(crate) src: &'a str,
    pub(crate) path: &'a Path,
    pub(crate) tree: &'a SyntaxTree,
    define_ranges: Vec<Range<usize>>,
}

impl<'a> Origins<'a> {
    pub(crate) fn new(src: &'a str, path: &'a Path, tree: &'a SyntaxTree) -> Self {
        let define_ranges = tree
            .directives()
            .iter()
            .filter(|d| matches!(d.kind, DirectiveKind::Define) && d.original_path == path)
            .map(|d| d.original_range.begin..d.original_range.end)
            .collect();
        Self {
            src,
            path,
            tree,
            define_ranges,
        }
    }

    fn span(&self, first: &Locate, last: &Locate) -> Option<Range<usize>> {
        let (first_path, begin) = self.tree.get_origin(first)?;
        let (last_path, last_begin) = self.tree.get_origin(last)?;
        let range = begin..last_begin + last.len;
        let here = first_path == self.path
            && last_path == self.path
            && last_begin.checked_sub(begin) == last.offset.checked_sub(first.offset)
            && !self.define_ranges.iter().any(|r| r.contains(&begin))
            && self.src.get(range.clone()).is_some();
        here.then_some(range)
    }

    fn node_span<'b>(&self, node: impl Into<RefNode<'b>>) -> Option<Range<usize>> {
        let (first, last) = first_last_locate(node.into())?;
        self.span(&first, &last)
    }

    pub(crate) fn node_start(&self, node: RefNode<'_>) -> Option<usize> {
        let (first, _) = first_last_locate(node)?;
        self.span(&first, &first).map(|r| r.start)
    }

    fn replace(&self, loc: &Locate, replacement: &str) -> Option<Edit> {
        Some(Edit {
            range: self.span(loc, loc)?,
            replacement: replacement.to_owned(),
        })
    }
}

fn first_last_locate(node: RefNode<'_>) -> Option<(Locate, Locate)> {
    let mut trivia_depth = 0usize;
    let mut first = None;
    let mut last = None;
    for ev in node.into_iter().event() {
        match ev {
            NodeEvent::Enter(RefNode::WhiteSpace(_)) => trivia_depth += 1,
            NodeEvent::Leave(RefNode::WhiteSpace(_)) => trivia_depth -= 1,
            NodeEvent::Enter(RefNode::Locate(loc)) if trivia_depth == 0 => {
                first.get_or_insert(*loc);
                last = Some(*loc);
            }
            _ => {}
        }
    }
    first.zip(last)
}

pub(crate) fn fix_for(rule: &str, node: &RefNode<'_>, origins: &Origins<'_>) -> Option<Fix> {
    match (rule, node) {
        ("eventlist_or", RefNode::EventExpressionOr(list)) => {
            let (before, kw, _) = &list.nodes;
            let kw = origins.span(&kw.nodes.0, &kw.nodes.0)?;
            let before = origins.node_span(before)?.end;
            let begin = if origins.src.get(before..kw.start)?.trim().is_empty() {
                before
            } else {
                kw.start
            };
            Some(Fix {
                title: "Replace `or` with a comma",
                applicability: Applicability::Safe,
                edits: vec![Edit {
                    range: begin..kw.end,
                    replacement: ",".to_owned(),
                }],
            })
        }
        ("function_with_automatic", RefNode::FunctionDeclaration(f)) => {
            let (kw, lifetime, _) = &f.nodes;
            let edit = if let Some(lt) = lifetime {
                Edit {
                    range: origins.node_span(lt)?,
                    replacement: "automatic".to_owned(),
                }
            } else {
                let end = origins.span(&kw.nodes.0, &kw.nodes.0)?.end;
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
            let Some(RefNode::EventControlEventExpression(ctl)) =
                unwrap_node!(*always, EventControlEventExpression)
            else {
                return None;
            };
            let (open, _, close) = &ctl.nodes.1.nodes;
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
            edits: always
                .into_iter()
                .filter_map(|n| match n {
                    RefNode::NonblockingAssignment(a) => {
                        Some(origins.replace(&a.nodes.1.nodes.0, "="))
                    }
                    _ => None,
                })
                .collect::<Option<_>>()?,
        }),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Comparison,
    Bitwise,
    Arithmetic,
    Logical,
}

impl Op {
    fn classify(t: &str) -> Self {
        match t {
            ">=" | ">" | "<" | "<=" | "==" | "!=" | "===" | "!==" | "==?" | "!=?" => {
                Self::Comparison
            }
            "&" | "|" | "^" | "^~" | "~^" => Self::Bitwise,
            "&&" | "||" | "->" | "<->" => Self::Logical,
            _ => Self::Arithmetic,
        }
    }
}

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
        let (mut operands, mut ops) = (Vec::new(), Vec::new());
        self.flatten(outermost, origins.tree, &mut operands, &mut ops);

        let mut comps = Vec::new();
        let mut begin = 0usize;
        for end in 0..=ops.len() {
            if ops
                .get(end)
                .is_some_and(|o| !matches!(o, Op::Bitwise | Op::Logical))
            {
                continue;
            }
            let beside_bw = [begin.checked_sub(1), Some(end)]
                .into_iter()
                .flatten()
                .any(|i| ops.get(i) == Some(&Op::Bitwise));
            if beside_bw && ops[begin..end].contains(&Op::Comparison) {
                comps.push((operands[begin], operands[end]));
            }
            begin = end + 1;
        }
        if comps.is_empty() {
            return Precedence::Clear;
        }
        let edits: Option<Vec<[Edit; 2]>> = comps
            .into_iter()
            .map(|(first, last)| {
                let (f, _) = first_last_locate(first.into())?;
                let (_, l) = first_last_locate(last.into())?;
                let range = origins.span(&f, &l)?;
                Some([(range.start, "("), (range.end, ")")].map(|(o, b)| Edit {
                    range: o..o,
                    replacement: b.to_owned(),
                }))
            })
            .collect();
        Precedence::Confusing(edits.map(|e| Fix {
            title: "Put brackets around the comparison",
            applicability: Applicability::Safe,
            edits: e.into_iter().flatten().collect(),
        }))
    }

    fn flatten<'a>(
        &mut self,
        bin: &'a ExpressionBinary,
        tree: &SyntaxTree,
        operands: &mut Vec<&'a Expression>,
        ops: &mut Vec<Op>,
    ) {
        let (left, op, _, right) = &bin.nodes;
        self.operand(left, tree, operands, ops);
        ops.push(Op::classify(
            tree.get_str(&op.nodes.0.nodes.0).expect("operator text"),
        ));
        self.operand(right, tree, operands, ops);
    }

    fn operand<'a>(
        &mut self,
        op: &'a Expression,
        tree: &SyntaxTree,
        operands: &mut Vec<&'a Expression>,
        ops: &mut Vec<Op>,
    ) {
        if let Expression::Binary(inner) = op {
            self.inner_links.insert(std::ptr::from_ref(&**inner));
            self.flatten(inner, tree, operands, ops);
        } else {
            operands.push(op);
        }
    }
}
