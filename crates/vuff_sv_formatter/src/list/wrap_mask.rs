//! Delimited groups that the author wrapped with a newline.

use vuff_sv_ast::Token;

use crate::flags::{F_ROW_LIST_OPEN, F_WRAP_CLOSE, F_WRAP_OPEN};
use crate::trivia::PrepData;

fn matches_close(open: &str, close: &str) -> bool {
    matches!((open, close), ("(", ")") | ("{" | "'{", "}") | ("[", "]"))
}

pub(crate) fn is_empty_row_list(
    tokens: &[Token<'_>],
    prep: &PrepData<'_>,
    flags: &[u32],
    open: usize,
    close: usize,
) -> bool {
    (flags[open] & F_ROW_LIST_OPEN) != 0
        && close == open + 1
        && matches_close(tokens[open].text, tokens[close].text)
        && !prep.slices[close].has_visible_segment()
}

pub(crate) fn mark_wrapped_delimiters(
    tokens: &[Token<'_>],
    original: &str,
    prep: &PrepData<'_>,
    flags: &mut [u32],
) {
    let mut open_groups = Vec::new();
    for (close, tok) in tokens.iter().enumerate() {
        match tok.text {
            "(" | "{" | "'{" | "[" => open_groups.push((close, tok.text)),
            ")" | "}" | "]" => {
                if let Some((open, opener)) = open_groups.pop() {
                    if matches_close(opener, tok.text)
                        && original[prep.extents[open].orig.end..prep.extents[close].orig.start]
                            .contains('\n')
                        && !is_empty_row_list(tokens, prep, flags, open, close)
                    {
                        flags[open] |= F_WRAP_OPEN;
                        flags[close] |= F_WRAP_CLOSE;
                    }
                }
            }
            _ => {}
        }
    }
}
