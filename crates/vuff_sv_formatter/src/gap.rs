//! Horizontal spacing between adjacent tokens on a line.

use vuff_sv_ast::Token;

use crate::analyze::Analysis;
use crate::flags::{
    F_APOSTROPHE_BRACE, F_CALL_PAREN, F_CONCAT_BEFORE_OPEN, F_CONCAT_CLOSE, F_CONCAT_OPEN,
    F_CONTROL_PAREN, F_DIR_CONTAINS, F_INSTANCE_PAREN, F_IN_STREAMING, F_PARAM_LIST_PAREN,
    F_PARAM_POUND, F_PORT_PAREN, F_PREFIX_OP, F_SELECT_BRACKET,
};
use crate::punctuation::{punctuation_gap, Role};
use crate::trivia::PrepData;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gap {
    None,
    Space,
}

impl Gap {
    pub(crate) const fn spaced(is_spaced: bool) -> Self {
        if is_spaced {
            Self::Space
        } else {
            Self::None
        }
    }
}

pub(crate) fn is_opener(t: &str) -> bool {
    matches!(t, "(" | "[" | "{" | "'{" | "(*")
}

pub(crate) fn is_closer(t: &str) -> bool {
    matches!(t, ")" | "]" | "}" | "*)")
}

pub(crate) fn token_text<'a>(tokens: &[Token<'a>], prep: &PrepData<'a>, i: usize) -> &'a str {
    prep.macro_calls
        .run_at_start
        .get(&i)
        .map_or(tokens[i].text, |run| run.call_text)
}

const BINARY_OPS: &[&str] = &[
    "+", "-", "*", "/", "%", "==", "!=", "===", "!==", "<=", ">=", "<", ">", "&&", "||", "<<",
    ">>", "<<<", ">>>", "**",
];
pub(crate) fn gap_between(
    tokens: &[Token<'_>],
    prep: &PrepData<'_>,
    a: &Analysis,
    previous: usize,
    current: usize,
) -> Gap {
    let (pf, cf) = (a.flags[previous], a.flags[current]);
    let prev_macro = prep.macro_calls.run_at_start.contains_key(&previous);
    let curr_macro = prep.macro_calls.run_at_start.contains_key(&current);
    let (before, after) = (
        token_text(tokens, prep, previous),
        token_text(tokens, prep, current),
    );
    let touches = prep.extents[previous].pp.end == prep.extents[current].pp.start;

    if (pf & cf & F_DIR_CONTAINS) != 0 {
        return Gap::spaced(!touches);
    }
    if before.starts_with('\\') {
        return Gap::Space;
    }
    let beside_stream = (cf & F_IN_STREAMING) != 0
        && (matches!(tokens[current].text, "<<" | ">>") || matches!(before, "<<" | ">>"));
    let is_tight = beside_stream
        || a.roles[current] == Role::ScopePound
        || (cf
            & (F_CALL_PAREN
                | F_SELECT_BRACKET
                | F_PARAM_LIST_PAREN
                | F_CONCAT_CLOSE
                | F_CONCAT_BEFORE_OPEN))
            != 0
        || (!prev_macro && (pf & (F_CONCAT_OPEN | F_APOSTROPHE_BRACE | F_PARAM_POUND)) != 0);
    if is_tight {
        return Gap::None;
    }
    let is_spaced = (cf & (F_PARAM_POUND | F_PORT_PAREN | F_INSTANCE_PAREN | F_CONTROL_PAREN)) != 0
        || a.roles[current] == Role::ConditionalOperator
        || (!prev_macro && a.roles[previous] == Role::ConditionalOperator);
    if is_spaced {
        return Gap::Space;
    }
    if let Some(gap) = punctuation_gap(
        tokens, a, previous, current, before, after, prev_macro, curr_macro,
    ) {
        return gap;
    }
    let prev_prefix = (pf & F_PREFIX_OP) != 0 || a.roles[previous] == Role::RepetitionOperator;
    let curr_prefix = (cf & F_PREFIX_OP) != 0 || a.roles[current] == Role::RepetitionOperator;
    let force = matches!(before, "(*" | "*)")
        || after == "*)"
        || (!matches!(after, ";" | "," | ")" | "]" | "}")
            && before != "::"
            && (before == ","
                || (before == ")" && after == "(")
                || before == "="
                || after == "="
                || (!prev_prefix && BINARY_OPS.contains(&before))
                || (!curr_prefix && BINARY_OPS.contains(&after))));
    let forbid = matches!(before, "(" | "[" | "." | "::" | "@")
        || matches!(after, ";" | "," | ")" | "]" | "." | "::" | "++" | "--");
    Gap::spaced(force || (!forbid && !touches))
}
