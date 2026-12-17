//! One CST walk that calls each rule on every node and token, then the token
//! passes that depend on the result.

use std::ops::Range;

use vuff_sv_ast::{NodeEvent, Parsed, RefNode, Token};

use crate::align::Column;
use crate::attribute::Attributes;
use crate::columns::{build_columns, DeclaredNames};
use crate::directive_lines::place_directive_lines;
use crate::expr::assignment_pattern::AssignmentPatternBraces;
use crate::expr::call_paren::CallParens;
use crate::expr::concat::ConcatBraces;
use crate::expr::prefix_operator::PrefixOperators;
use crate::expr::select::SelectBrackets;
use crate::expr::streaming::StreamingConcat;
use crate::expr::ternary_chain::{ChainMembers, TernaryChains};
use crate::flags::F_STMT_RESET;
use crate::indent_map::IndentMap;
use crate::list::line_breaks::{break_lines, LineBreak};
use crate::list::openers::ListOpeners;
use crate::list::port_columns::PortColumns;
use crate::list::wrap_mask::mark_wrapped_delimiters;
use crate::module_spans::ModuleSpans;
use crate::parent::ParentKind;
use crate::punctuation::{enclosing_openers, PunctuationRoles, Role};
use crate::stmt::boundaries::StatementBoundaries;
use crate::stmt::control_paren::ControlParens;
use crate::stmt::line_starts::{mark_closing_lines, LineStarts};
use crate::stmt::reset_mask::BodyResets;
use crate::trivia::{first_last_offset, PrepData, TriviaSlice};

pub(crate) struct Analysis {
    pub(crate) flags: Vec<u32>,
    pub(crate) roles: Vec<Role>,
    pub(crate) openers: Vec<Option<usize>>,
    pub(crate) columns: Vec<Option<Column>>,
    pub(crate) cst_depth: Vec<u32>,
    pub(crate) line_breaks: Vec<LineBreak>,
    pub(crate) column_gaps: Vec<Option<usize>>,
    pub(crate) module_spans: Vec<(usize, usize)>,
    pub(crate) ternary: ChainMembers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leave {
    Call,
    Skip,
}

impl Leave {
    pub(crate) const fn when(is_needed: bool) -> Self {
        if is_needed {
            Self::Call
        } else {
            Self::Skip
        }
    }
}

/// A formatting rule with its own state. `leave` runs only for a node whose
/// `enter` returned [`Leave::Call`]. It gets the token range of the node,
/// which is empty for a node without tokens.
pub(crate) trait Rule {
    fn enter(&mut self, walk: &mut Walk<'_>, node: &RefNode<'_>) -> Leave;
    fn token(&mut self, _walk: &mut Walk<'_>, _index: usize) {}
    fn leave(&mut self, _walk: &mut Walk<'_>, _node: &RefNode<'_>, _span: Range<usize>) {}
}

macro_rules! rules {
    ($($field:ident: $rule:ty,)*) => {
        #[derive(Default)]
        struct Rules {
            $($field: $rule,)*
        }

        impl Rules {
            fn enter(&mut self, walk: &mut Walk<'_>, node: &RefNode<'_>) -> u32 {
                let (mut needs_leave, mut rule_bit) = (0, 1);
                $(
                    if self.$field.enter(walk, node) == Leave::Call {
                        needs_leave |= rule_bit;
                    }
                    rule_bit <<= 1;
                )*
                debug_assert_ne!(rule_bit, 0);
                needs_leave
            }
            fn token(&mut self, walk: &mut Walk<'_>, index: usize) {
                $(self.$field.token(walk, index);)*
            }
            fn leave(
                &mut self,
                walk: &mut Walk<'_>,
                node: &RefNode<'_>,
                span: &Range<usize>,
                mut needs_leave: u32,
            ) {
                $(
                    if needs_leave & 1 != 0 {
                        self.$field.leave(walk, node, span.clone());
                    }
                    needs_leave >>= 1;
                )*
                debug_assert_eq!(needs_leave, 0);
            }
        }
    };
}

rules! {
    indent_map: IndentMap,
    line_starts: LineStarts,
    boundaries: StatementBoundaries,
    body_resets: BodyResets,
    control_parens: ControlParens,
    list_openers: ListOpeners,
    port_columns: PortColumns,
    module_spans: ModuleSpans,
    attributes: Attributes,
    declared_names: DeclaredNames,
    punctuation: PunctuationRoles,
    call_parens: CallParens,
    concat_braces: ConcatBraces,
    assignment_patterns: AssignmentPatternBraces,
    prefix_operators: PrefixOperators,
    select_brackets: SelectBrackets,
    streaming: StreamingConcat,
    ternary_chains: TernaryChains,
}

struct Ancestor {
    kind: ParentKind,
    first_token: usize,
    needs_leave: u32,
}

pub(crate) struct Walk<'a> {
    pub(crate) parsed: &'a Parsed,
    pub(crate) tokens: &'a [Token<'a>],
    prep: &'a PrepData<'a>,
    pub(crate) flags: Vec<u32>,
    pub(crate) roles: Vec<Role>,
    pub(crate) cst_depth: Vec<u32>,
    pub(crate) open_parens: Vec<usize>,
    ancestors: Vec<Ancestor>,
    next_token: usize,
}

impl<'a> Walk<'a> {
    fn new(parsed: &'a Parsed, tokens: &'a [Token<'a>], prep: &'a PrepData<'a>) -> Self {
        Self {
            parsed,
            tokens,
            prep,
            flags: vec![0; tokens.len()],
            roles: vec![Role::Other; tokens.len()],
            cst_depth: vec![0; tokens.len()],
            open_parens: Vec::new(),
            ancestors: Vec::new(),
            next_token: 0,
        }
    }

    fn run(&mut self, rules: &mut Rules) {
        for event in self.parsed.tree.into_iter().event() {
            match event {
                NodeEvent::Enter(RefNode::Locate(locate)) => {
                    if let Some(index) = self.token_at(locate.offset) {
                        self.visit_token(rules, index);
                    }
                }
                NodeEvent::Leave(RefNode::Locate(_)) => {}
                NodeEvent::Enter(node) => {
                    let needs_leave = rules.enter(self, &node);
                    self.ancestors.push(Ancestor {
                        kind: ParentKind::of(&node),
                        first_token: self.next_token,
                        needs_leave,
                    });
                }
                NodeEvent::Leave(node) => {
                    if let Some(left) = self.ancestors.pop().filter(|a| a.needs_leave != 0) {
                        let span = left.first_token..self.next_token;
                        rules.leave(self, &node, &span, left.needs_leave);
                    }
                }
            }
        }
    }

    fn visit_token(&mut self, rules: &mut Rules, index: usize) {
        self.next_token = index + 1;
        rules.token(self, index);
        match self.tokens[index].text {
            "(" => self.open_parens.push(index),
            ")" => {
                self.open_parens.pop();
            }
            _ => {}
        }
    }

    pub(crate) fn parent(&self) -> Option<ParentKind> {
        self.ancestors.last().map(|a| a.kind)
    }

    pub(crate) const fn next_token(&self) -> usize {
        self.next_token
    }

    pub(crate) fn token_at(&self, offset: usize) -> Option<usize> {
        match self.tokens.get(self.next_token) {
            Some(next) if next.offset == offset => Some(self.next_token),
            _ => self.tokens.binary_search_by_key(&offset, |t| t.offset).ok(),
        }
    }

    pub(crate) fn tokens_of<'n>(
        &self,
        node: impl IntoIterator<Item = RefNode<'n>>,
    ) -> Range<usize> {
        first_last_offset(node).map_or(0..0, |(first, last)| {
            self.tokens.partition_point(|t| t.offset < first)
                ..self.tokens.partition_point(|t| t.offset <= last)
        })
    }

    pub(crate) fn set_flag(&mut self, offset: Option<usize>, flag: u32) {
        if let Some(index) = offset.and_then(|o| self.token_at(o)) {
            self.flags[index] |= flag;
        }
    }

    pub(crate) fn set_role(&mut self, offset: Option<usize>, role: Role) {
        if let Some(index) = offset.and_then(|o| self.token_at(o)) {
            self.roles[index] = role;
        }
    }

    pub(crate) fn starts_source_line(&self) -> bool {
        self.prep
            .slices
            .get(self.next_token)
            .is_some_and(TriviaSlice::breaks_line)
    }

    pub(crate) fn source(&self, span: &Range<usize>) -> &'a str {
        if span.is_empty() {
            return "";
        }
        &self.parsed.text[self.tokens[span.start].offset..self.tokens[span.end - 1].end()]
    }
}

pub(crate) fn analyze(parsed: &Parsed, tokens: &[Token<'_>], prep: &PrepData<'_>) -> Analysis {
    let mut walk = Walk::new(parsed, tokens, prep);
    let mut rules = Rules::default();
    walk.run(&mut rules);
    let Walk {
        mut flags,
        mut roles,
        mut cst_depth,
        ..
    } = walk;

    for (flag, token) in flags.iter_mut().zip(tokens) {
        if token.text == ";" {
            *flag |= F_STMT_RESET;
        }
    }
    mark_closing_lines(tokens, &mut flags);
    place_directive_lines(parsed, tokens, &mut flags, &mut cst_depth);
    let openers = enclosing_openers(tokens, &mut flags, &mut roles);
    let columns = build_columns(tokens, &flags, &roles);
    mark_wrapped_delimiters(tokens, &parsed.original, prep, &mut flags);
    let mut line_breaks = rules.attributes.line_breaks(tokens.len());
    break_lines(tokens, prep, &mut flags, &mut line_breaks);

    let mut analysis = Analysis {
        flags,
        roles,
        openers,
        columns,
        cst_depth,
        line_breaks,
        column_gaps: Vec::new(),
        module_spans: rules.module_spans.spans,
        ternary: rules.ternary_chains.into_members(),
    };
    analysis.column_gaps = rules.port_columns.gaps(tokens, prep, &analysis);
    analysis
}
