//! Where each token sits in the preprocessed text and in the original
//! source. The tokens of a macro expansion sit at their call site.

use vuff_sv_ast::{Parsed, Token};

use crate::expr::MacroCallInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) begin: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TokenExtent {
    pub(crate) preprocessed: Span,
    pub(crate) original: Span,
}

pub(crate) fn spans_lines(
    original: &str,
    extents: &[TokenExtent],
    open: usize,
    close: usize,
) -> bool {
    original[extents[open].original.end..extents[close].original.begin].contains('\n')
}

pub(crate) fn token_extents(
    parsed: &Parsed,
    tokens: &[Token<'_>],
    macro_calls: &MacroCallInfo,
) -> Vec<TokenExtent> {
    let mut extents: Vec<TokenExtent> = Vec::with_capacity(tokens.len());
    for (i, token) in tokens.iter().enumerate() {
        let extent = match (extents.last(), macro_calls.run_at_start.get(&i)) {
            (Some(previous), _) if macro_calls.skip_tok.contains(&i) => TokenExtent {
                preprocessed: empty_at(previous.preprocessed.end),
                original: empty_at(previous.original.end),
            },
            (_, Some(run)) => TokenExtent {
                preprocessed: Span {
                    begin: run.expansion.begin,
                    end: run.expansion.end,
                },
                original: Span {
                    begin: run.call_site.begin,
                    end: run.call_site.end,
                },
            },
            (previous, None) => {
                let floor = previous.map_or(0, |e| e.original.end);
                TokenExtent {
                    preprocessed: Span {
                        begin: token.offset,
                        end: token.end(),
                    },
                    original: original_span(parsed, token, floor),
                }
            }
        };
        extents.push(extent);
    }
    extents
}

const fn empty_at(position: usize) -> Span {
    Span {
        begin: position,
        end: position,
    }
}

fn original_span(parsed: &Parsed, token: &Token<'_>, floor: usize) -> Span {
    let begin = parsed
        .origin_in_original(token.offset)
        .unwrap_or(floor)
        .max(floor);
    let end = parsed
        .origin_in_original(token.end() - 1)
        .map_or(begin + token.len, |last_byte| last_byte + 1)
        .max(begin + 1);
    Span { begin, end }
}
