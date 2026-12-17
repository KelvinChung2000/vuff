//! Horizontal space beside punctuation whose meaning needs the CST or the
//! enclosing bracket: colons, operators, repetitions, braces, delays.

use vuff_sv_ast::{NodeEvent, Paren, RefNode, SyntaxTree, Token};

use crate::context::FormatCtx;
use crate::extent::first_offset;
use crate::gap::Gap;
use crate::tokens::delimiters::{is_closer, is_opener};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Other,
    BinaryOperator,
    ConditionalOperator,
    UnaryOperator,
    PolarityOperator,
    RepetitionBracket,
    RepetitionOperator,
    PackedBracket,
    SubroutineParen,
    ScopePound,
    TruthTable,
}

#[derive(Debug)]
pub(crate) struct Punctuation {
    pub(crate) roles: Vec<Role>,
    openers: Vec<Option<usize>>,
    holds_items: Vec<bool>,
}

pub(crate) fn classify_punctuation(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Punctuation {
    let (openers, holds_items) = enclosing_openers(tokens);
    Punctuation {
        roles: roles(tree, tokens),
        openers,
        holds_items,
    }
}

fn enclosing_openers(tokens: &[Token<'_>]) -> (Vec<Option<usize>>, Vec<bool>) {
    let mut openers = vec![None; tokens.len()];
    let mut holds_items = vec![false; tokens.len()];
    let mut open: Vec<usize> = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        openers[i] = open.last().copied();
        if is_opener(token.text) {
            open.push(i);
        } else if is_closer(token.text) {
            open.pop();
        } else if let (";", Some(&opener)) = (token.text, open.last()) {
            holds_items[opener] = true;
        }
    }
    (openers, holds_items)
}

fn roles(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<Role> {
    let mut roles = vec![Role::Other; tokens.len()];
    let mut truth_table_depth: u32 = 0;
    for event in tree.into_iter().event() {
        let mut mark = |offset: Option<usize>, role: Role| {
            let index = offset.and_then(|at| tokens.binary_search_by_key(&at, |t| t.offset).ok());
            if let Some(index) = index {
                roles[index] = role;
            }
        };
        match event {
            NodeEvent::Enter(RefNode::UdpBody(_)) => truth_table_depth += 1,
            NodeEvent::Leave(RefNode::UdpBody(_)) => truth_table_depth -= 1,
            NodeEvent::Enter(RefNode::Locate(at)) if truth_table_depth > 0 => {
                mark(Some(at.offset), Role::TruthTable);
            }
            NodeEvent::Enter(node) => {
                for (offset, role) in marked_symbols(&node) {
                    mark(offset, role);
                }
            }
            NodeEvent::Leave(_) => {}
        }
    }
    mark_scope_parameters(tokens, &mut roles);
    roles
}

fn paren_offset<T>(paren: &Paren<T>) -> Option<usize> {
    first_offset(&paren.nodes.0)
}

/// The `#` of `class_name#(...)::member`.
fn mark_scope_parameters(tokens: &[Token<'_>], roles: &mut [Role]) {
    let mut open: Vec<usize> = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        if is_opener(token.text) {
            open.push(i);
        } else if is_closer(token.text) {
            let is_scope = tokens.get(i + 1).is_some_and(|next| next.text == "::");
            let pound = open.pop().and_then(|opener| opener.checked_sub(1));
            if let Some(pound) = pound.filter(|&p| is_scope && tokens[p].text == "#") {
                roles[pound] = Role::ScopePound;
            }
        }
    }
}

fn marked_symbols(node: &RefNode<'_>) -> Vec<(Option<usize>, Role)> {
    let conditional = |question, colon| {
        vec![
            (question, Role::ConditionalOperator),
            (colon, Role::ConditionalOperator),
        ]
    };
    let repetition = |bracket, operator| {
        vec![
            (bracket, Role::RepetitionBracket),
            (operator, Role::RepetitionOperator),
        ]
    };
    match node {
        RefNode::BinaryOperator(operator) => {
            vec![(first_offset(*operator), Role::BinaryOperator)]
        }
        RefNode::BinaryModulePathOperator(operator) => {
            vec![(first_offset(*operator), Role::BinaryOperator)]
        }
        RefNode::AssignmentOperator(operator) => {
            vec![(first_offset(*operator), Role::BinaryOperator)]
        }
        RefNode::UnaryOperator(operator) => {
            vec![(first_offset(*operator), Role::UnaryOperator)]
        }
        RefNode::PolarityOperator(operator) => {
            vec![(first_offset(*operator), Role::PolarityOperator)]
        }
        RefNode::ConditionalExpression(e) => {
            conditional(first_offset(&e.nodes.1), first_offset(&e.nodes.4))
        }
        RefNode::ConstantExpressionTernary(e) => {
            conditional(first_offset(&e.nodes.1), first_offset(&e.nodes.4))
        }
        RefNode::ConsecutiveRepetitionExpression(r) => {
            let (open, (operator, _), _) = &r.nodes.0.nodes;
            repetition(first_offset(open), first_offset(operator))
        }
        RefNode::ConsecutiveRepetitionAsterisk(r) => {
            let (open, operator, _) = &r.nodes.0.nodes;
            repetition(first_offset(open), first_offset(operator))
        }
        RefNode::ConsecutiveRepetitionPlus(r) => {
            let (open, operator, _) = &r.nodes.0.nodes;
            repetition(first_offset(open), first_offset(operator))
        }
        RefNode::NonConsecutiveRepetition(r) => {
            let (open, (operator, _), _) = &r.nodes.0.nodes;
            repetition(first_offset(open), first_offset(operator))
        }
        RefNode::GotoRepetition(r) => {
            let (open, (operator, _), _) = &r.nodes.0.nodes;
            repetition(first_offset(open), first_offset(operator))
        }
        RefNode::CycleDelayRangeAsterisk(r) => {
            vec![(first_offset(&r.nodes.1.nodes.1), Role::RepetitionOperator)]
        }
        RefNode::CycleDelayRangePlus(r) => {
            vec![(first_offset(&r.nodes.1.nodes.1), Role::RepetitionOperator)]
        }
        RefNode::PackedDimension(dimension) => {
            vec![(first_offset(*dimension), Role::PackedBracket)]
        }
        RefNode::FunctionBodyDeclarationWithPort(body) => {
            vec![(paren_offset(&body.nodes.3), Role::SubroutineParen)]
        }
        RefNode::TaskBodyDeclarationWithPort(body) => {
            vec![(paren_offset(&body.nodes.2), Role::SubroutineParen)]
        }
        RefNode::FunctionPrototype(p) => {
            vec![(
                p.nodes.3.as_ref().and_then(paren_offset),
                Role::SubroutineParen,
            )]
        }
        RefNode::TaskPrototype(p) => {
            vec![(
                p.nodes.2.as_ref().and_then(paren_offset),
                Role::SubroutineParen,
            )]
        }
        RefNode::ClassConstructorDeclaration(c) => {
            vec![(
                c.nodes.3.as_ref().and_then(paren_offset),
                Role::SubroutineParen,
            )]
        }
        RefNode::ClassConstructorPrototype(c) => {
            vec![(
                c.nodes.2.as_ref().and_then(paren_offset),
                Role::SubroutineParen,
            )]
        }
        _ => Vec::new(),
    }
}

impl FormatCtx<'_> {
    /// `None` when the pair has no rule here.
    pub(crate) fn punctuation_gap(&self, previous: usize, current: usize) -> Option<Gap> {
        let Punctuation {
            roles,
            openers,
            holds_items,
        } = &self.masks.punctuation;
        let (before, after) = (self.text(previous), self.text(current));
        let is_macro = |i: usize| self.masks.macro_calls.run_at_start.contains_key(&i);
        let role = |i: usize| if is_macro(i) { Role::Other } else { roles[i] };
        let (before_role, after_role) = (role(previous), role(current));
        let opener = openers[current].map(|i| self.tokens[i].text);

        if before_role == Role::TruthTable || after_role == Role::TruthTable {
            return (before == ":" || after == ":").then_some(Gap::Space);
        }
        if before_role == Role::PolarityOperator {
            return None;
        }
        if after == ":" && !is_macro(current) && after_role != Role::ConditionalOperator {
            return Some(Gap::spaced(self.takes_label(previous)));
        }
        if before == ":" && !is_macro(previous) && before_role != Role::ConditionalOperator {
            let has_polarity = previous > 0 && roles[previous - 1] == Role::PolarityOperator;
            return Some(Gap::spaced(
                has_polarity || !matches!(opener, Some("[" | "(")),
            ));
        }
        let is_operator = |role: Role, text: &str| {
            role == Role::BinaryOperator || (role == Role::Other && is_spaced_symbol(text))
        };
        if is_operator(before_role, before) || is_operator(after_role, after) {
            return Some(Gap::Space);
        }
        if is_macro(previous) || is_macro(current) {
            return None;
        }

        match (before_role, after_role) {
            (Role::RepetitionOperator, _)
            | (_, Role::RepetitionOperator | Role::SubroutineParen) => return Some(Gap::None),
            (_, Role::RepetitionBracket) => return Some(Gap::Space),
            (_, Role::PackedBracket) => return Some(Gap::spaced(before != "]")),
            (Role::UnaryOperator, _) if starts_operand(after) => return Some(Gap::None),
            _ => {}
        }

        match (before, after) {
            ("(" | "[" | "." | "::", _) | (_, ";" | "," | ")" | "]") | ("{", "}") => {
                Some(Gap::None)
            }
            ("{", _) => Some(Gap::spaced(holds_items[previous])),
            (_, "}") => Some(Gap::spaced(
                openers[current].is_some_and(|opener| holds_items[opener]),
            )),
            (_, "'") | ("'" | "#" | "##", _) | ("]", "[") => Some(Gap::None),
            (_, "#" | "##" | "@") | (";", _) => Some(Gap::Space),
            (_, "(") => {
                let is_member = previous > 0 && self.tokens[previous - 1].text == ".";
                let is_spaced =
                    starts_with_digit(before) || (takes_spaced_paren(before) && !is_member);
                is_spaced.then_some(Gap::Space)
            }
            (_, "{") if !self.masks.in_streaming[current] => {
                (ends_word(before) || is_closer(before)).then_some(Gap::Space)
            }
            _ if is_closer(before) && starts_word(after) => Some(Gap::Space),
            _ => None,
        }
    }

    /// `begin : name`, `end : name`.
    fn takes_label(&self, keyword: usize) -> bool {
        matches!(self.tokens[keyword].text, "begin" | "fork")
            || self.masks.closes_indented_body[keyword]
    }
}

fn is_spaced_symbol(text: &str) -> bool {
    matches!(
        text,
        "+:" | "-:"
            | ":="
            | ":/"
            | "=>"
            | "*>"
            | "|->"
            | "|=>"
            | "#-#"
            | "#=#"
            | "->"
            | "->>"
            | "&&&"
            | "|"
    )
}

fn takes_spaced_paren(keyword: &str) -> bool {
    matches!(
        keyword,
        "always"
            | "and"
            | "assert"
            | "assign"
            | "assume"
            | "begin"
            | "cover"
            | "dist"
            | "do"
            | "else"
            | "expect"
            | "final"
            | "foreach"
            | "if"
            | "iff"
            | "implies"
            | "initial"
            | "inside"
            | "intersect"
            | "matches"
            | "not"
            | "or"
            | "property"
            | "restrict"
            | "return"
            | "sequence"
            | "solve"
            | "throughout"
            | "unique"
            | "until"
            | "until_with"
            | "s_until"
            | "s_until_with"
            | "with"
            | "within"
    )
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn ends_word(text: &str) -> bool {
    text.ends_with(is_word_char)
}

fn starts_word(text: &str) -> bool {
    text.starts_with(|c| is_word_char(c) || matches!(c, '\\' | '"'))
}

fn starts_with_digit(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit())
}

fn starts_operand(text: &str) -> bool {
    starts_word(text) || matches!(text, "(" | "{")
}
