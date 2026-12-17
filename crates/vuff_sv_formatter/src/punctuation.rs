//! What each operator, colon, bracket and parenthesis means in the CST, and
//! the space that follows from it.

use std::ops::Range;

use vuff_sv_ast::{Paren, RefNode, Token};

use crate::analyze::{Analysis, Leave, Rule, Walk};
use crate::flags::{F_CLOSES_BODY, F_HOLDS_ITEMS, F_IN_STREAMING};
use crate::gap::{is_closer, is_opener, Gap};
use crate::trivia::first_offset;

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

const SPACED_SYMBOLS: &[&str] = &[
    "+:", "-:", ":=", ":/", "=>", "*>", "|->", "|=>", "#-#", "#=#", "->", "->>", "&&&", "|",
];
const SPACED_PAREN_KWS: &[&str] = &[
    "always",
    "and",
    "assert",
    "assign",
    "assume",
    "begin",
    "cover",
    "dist",
    "do",
    "else",
    "expect",
    "final",
    "foreach",
    "if",
    "iff",
    "implies",
    "initial",
    "inside",
    "intersect",
    "matches",
    "not",
    "or",
    "property",
    "restrict",
    "return",
    "sequence",
    "solve",
    "throughout",
    "unique",
    "until",
    "until_with",
    "s_until",
    "s_until_with",
    "with",
    "within",
];

#[derive(Default)]
pub(crate) struct PunctuationRoles {
    truth_table_depth: u32,
}

impl Rule for PunctuationRoles {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        use Role::{
            BinaryOperator, ConditionalOperator, PackedBracket, PolarityOperator,
            RepetitionBracket, RepetitionOperator, UnaryOperator,
        };
        match node {
            RefNode::UdpBody(_) => {
                self.truth_table_depth += 1;
                return Leave::Call;
            }
            RefNode::UnaryOperator(o) => w.set_role(first_offset(*o), UnaryOperator),
            RefNode::PolarityOperator(o) => w.set_role(first_offset(*o), PolarityOperator),
            RefNode::BinaryOperator(o) => w.set_role(first_offset(*o), BinaryOperator),
            RefNode::BinaryModulePathOperator(o) => w.set_role(first_offset(*o), BinaryOperator),
            RefNode::AssignmentOperator(o) => w.set_role(first_offset(*o), BinaryOperator),
            RefNode::ConditionalExpression(e) => {
                w.set_role(first_offset(&e.nodes.1), ConditionalOperator);
                w.set_role(first_offset(&e.nodes.4), ConditionalOperator);
            }
            RefNode::ConstantExpressionTernary(e) => {
                w.set_role(first_offset(&e.nodes.1), ConditionalOperator);
                w.set_role(first_offset(&e.nodes.4), ConditionalOperator);
            }
            RefNode::PackedDimension(d) => w.set_role(first_offset(*d), PackedBracket),
            RefNode::ConsecutiveRepetitionExpression(r) => {
                w.set_role(first_offset(&r.nodes.0.nodes.0), RepetitionBracket);
                w.set_role(first_offset(&r.nodes.0.nodes.1 .0), RepetitionOperator);
            }
            RefNode::ConsecutiveRepetitionAsterisk(r) => {
                w.set_role(first_offset(&r.nodes.0.nodes.0), RepetitionBracket);
                w.set_role(first_offset(&r.nodes.0.nodes.1), RepetitionOperator);
            }
            RefNode::ConsecutiveRepetitionPlus(r) => {
                w.set_role(first_offset(&r.nodes.0.nodes.0), RepetitionBracket);
                w.set_role(first_offset(&r.nodes.0.nodes.1), RepetitionOperator);
            }
            RefNode::NonConsecutiveRepetition(r) => {
                w.set_role(first_offset(&r.nodes.0.nodes.0), RepetitionBracket);
                w.set_role(first_offset(&r.nodes.0.nodes.1 .0), RepetitionOperator);
            }
            RefNode::GotoRepetition(r) => {
                w.set_role(first_offset(&r.nodes.0.nodes.0), RepetitionBracket);
                w.set_role(first_offset(&r.nodes.0.nodes.1 .0), RepetitionOperator);
            }
            RefNode::CycleDelayRangeAsterisk(r) => {
                w.set_role(first_offset(&r.nodes.1.nodes.1), RepetitionOperator);
            }
            RefNode::CycleDelayRangePlus(r) => {
                w.set_role(first_offset(&r.nodes.1.nodes.1), RepetitionOperator);
            }
            _ => w.set_role(subroutine_paren(node), Role::SubroutineParen),
        }
        Leave::Skip
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        if self.truth_table_depth > 0 {
            w.roles[index] = Role::TruthTable;
        }
    }

    fn leave(&mut self, _: &mut Walk<'_>, _: &RefNode<'_>, _: Range<usize>) {
        self.truth_table_depth -= 1;
    }
}

fn subroutine_paren(node: &RefNode<'_>) -> Option<usize> {
    match node {
        RefNode::FunctionBodyDeclarationWithPort(b) => paren_offset(&b.nodes.3),
        RefNode::TaskBodyDeclarationWithPort(b) => paren_offset(&b.nodes.2),
        RefNode::ClassConstructorDeclaration(c) => c.nodes.3.as_ref().and_then(paren_offset),
        RefNode::FunctionPrototype(p) => p.nodes.3.as_ref().and_then(paren_offset),
        RefNode::TaskPrototype(p) => p.nodes.2.as_ref().and_then(paren_offset),
        RefNode::ClassConstructorPrototype(c) => c.nodes.2.as_ref().and_then(paren_offset),
        _ => None,
    }
}

fn paren_offset<T>(paren: &Paren<T>) -> Option<usize> {
    first_offset(&paren.nodes.0)
}

pub(crate) fn enclosing_openers(
    tokens: &[Token<'_>],
    flags: &mut [u32],
    roles: &mut [Role],
) -> Vec<Option<usize>> {
    let mut openers = vec![None; tokens.len()];
    let mut open = Vec::new();
    for (i, tok) in tokens.iter().enumerate() {
        openers[i] = open.last().copied();
        if is_opener(tok.text) {
            open.push(i);
        } else if is_closer(tok.text) {
            let scope = tokens.get(i + 1).is_some_and(|n| n.text == "::");
            if let Some(p) = open.pop().and_then(|o| o.checked_sub(1)) {
                if scope && tokens[p].text == "#" {
                    roles[p] = Role::ScopePound;
                }
            }
        } else if let (";", Some(&opener)) = (tok.text, open.last()) {
            flags[opener] |= F_HOLDS_ITEMS;
        }
    }
    openers
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn punctuation_gap(
    tokens: &[Token<'_>],
    a: &Analysis,
    previous: usize,
    current: usize,
    before: &str,
    after: &str,
    prev_macro: bool,
    curr_macro: bool,
) -> Option<Gap> {
    let br = if prev_macro {
        Role::Other
    } else {
        a.roles[previous]
    };
    let ar = if curr_macro {
        Role::Other
    } else {
        a.roles[current]
    };
    let opener = a.openers[current].map(|i| tokens[i].text);

    if br == Role::TruthTable || ar == Role::TruthTable {
        return (before == ":" || after == ":").then_some(Gap::Space);
    }
    if br == Role::PolarityOperator {
        return None;
    }
    if after == ":" && !curr_macro && ar != Role::ConditionalOperator {
        let label = matches!(tokens[previous].text, "begin" | "fork")
            || (a.flags[previous] & F_CLOSES_BODY) != 0;
        return Some(Gap::spaced(label));
    }
    if before == ":" && !prev_macro && br != Role::ConditionalOperator {
        let has_pol = previous > 0 && a.roles[previous - 1] == Role::PolarityOperator;
        return Some(Gap::spaced(has_pol || !matches!(opener, Some("[" | "("))));
    }
    let is_op = |r: Role, t: &str| {
        r == Role::BinaryOperator || (r == Role::Other && SPACED_SYMBOLS.contains(&t))
    };
    if is_op(br, before) || is_op(ar, after) {
        return Some(Gap::Space);
    }
    if prev_macro || curr_macro {
        return None;
    }
    match (br, ar) {
        (Role::RepetitionOperator, _) | (_, Role::RepetitionOperator | Role::SubroutineParen) => {
            return Some(Gap::None);
        }
        (_, Role::RepetitionBracket) => return Some(Gap::Space),
        (_, Role::PackedBracket) => return Some(Gap::spaced(before != "]")),
        (Role::UnaryOperator, _) if starts_word(after) || matches!(after, "(" | "{") => {
            return Some(Gap::None);
        }
        _ => {}
    }
    match (before, after) {
        ("(" | "[" | "." | "::", _) | (_, ";" | "," | ")" | "]") | ("{", "}") => Some(Gap::None),
        ("{", _) => Some(Gap::spaced((a.flags[previous] & F_HOLDS_ITEMS) != 0)),
        (_, "}") => Some(Gap::spaced(
            a.openers[current].is_some_and(|o| (a.flags[o] & F_HOLDS_ITEMS) != 0),
        )),
        (_, "'") | ("'" | "#" | "##", _) | ("]", "[") => Some(Gap::None),
        (_, "#" | "##" | "@") | (";", _) => Some(Gap::Space),
        (_, "(") => {
            let member = previous > 0 && tokens[previous - 1].text == ".";
            let spaced = before.as_bytes().first().is_some_and(u8::is_ascii_digit)
                || (SPACED_PAREN_KWS.contains(&before) && !member);
            spaced.then_some(Gap::Space)
        }
        (_, "{") if (a.flags[current] & F_IN_STREAMING) == 0 => {
            (before.ends_with(is_word_char) || is_closer(before)).then_some(Gap::Space)
        }
        _ if is_closer(before) && starts_word(after) => Some(Gap::Space),
        _ => None,
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

fn starts_word(t: &str) -> bool {
    t.starts_with(|c| is_word_char(c) || matches!(c, '\\' | '"'))
}
