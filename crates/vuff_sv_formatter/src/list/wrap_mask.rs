//! Pairs the delimiters of every group that the source spread over
//! several lines. The emitter gives such a group the hanging shape:
//! opener, contents one level deeper, closer on its own line.

use vuff_sv_ast::Token;

use crate::extent::{spans_lines, TokenExtent};
use crate::trivia::TriviaMap;

#[derive(Debug)]
pub(crate) struct WrapMasks {
    pub(crate) open: Vec<bool>,
    pub(crate) close: Vec<bool>,
}

pub(crate) fn wrap_delimiter_masks(
    tokens: &[Token<'_>],
    original: &str,
    extents: &[TokenExtent],
    trivia: &TriviaMap,
    row_list_open: &[bool],
) -> WrapMasks {
    let mut masks = WrapMasks {
        open: vec![false; tokens.len()],
        close: vec![false; tokens.len()],
    };
    let mut open_groups: Vec<(usize, &str)> = Vec::new();

    for (close, token) in tokens.iter().enumerate() {
        match token.text {
            "(" | "{" | "'{" | "[" => open_groups.push((close, token.text)),
            ")" | "}" | "]" => {
                let Some((open, opener)) = open_groups.pop() else {
                    continue;
                };
                if matches_close(opener, token.text)
                    && spans_lines(original, extents, open, close)
                    && !is_empty_row_list(tokens, trivia, row_list_open, open, close)
                {
                    masks.open[open] = true;
                    masks.close[close] = true;
                }
            }
            _ => {}
        }
    }
    masks
}
pub(crate) fn is_empty_row_list(
    tokens: &[Token<'_>],
    trivia: &TriviaMap,
    row_list_open: &[bool],
    open: usize,
    close: usize,
) -> bool {
    row_list_open[open]
        && close == open + 1
        && matches_close(tokens[open].text, tokens[close].text)
        && !trivia.slices[close].has_visible_segment()
}

fn matches_close(open: &str, close: &str) -> bool {
    matches!((open, close), ("(", ")") | ("{" | "'{", "}") | ("[", "]"))
}
