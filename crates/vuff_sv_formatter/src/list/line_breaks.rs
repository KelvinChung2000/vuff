//! Line breaks between the rows of a wrapped list and between items.

use vuff_sv_ast::Token;

use crate::flags::{F_IN_ROW, F_ROW_LIST_OPEN, F_STARTS_ITEM, F_WRAP_CLOSE, F_WRAP_OPEN};
use crate::gap::{is_closer, is_opener};
use crate::list::wrap_mask::is_empty_row_list;
use crate::trivia::PrepData;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineBreak {
    AsInSource,
    RowStart,
    ItemStart,
    GroupEdge,
    Forbidden,
}

impl LineBreak {
    pub(crate) const fn is_required(self) -> bool {
        matches!(self, Self::RowStart | Self::ItemStart | Self::GroupEdge)
    }
}

pub(crate) fn break_lines(
    tokens: &[Token<'_>],
    prep: &PrepData<'_>,
    flags: &mut [u32],
    breaks: &mut [LineBreak],
) {
    for i in 0..tokens.len() {
        if (flags[i] & F_WRAP_CLOSE) != 0 || (i > 0 && (flags[i - 1] & F_WRAP_OPEN) != 0) {
            breaks[i] = LineBreak::GroupEdge;
        }
        if i > 0 && is_empty_row_list(tokens, prep, flags, i - 1, i) {
            breaks[i] = LineBreak::Forbidden;
        }
    }
    let (mut sep_rows, mut is_wrapped, mut starts_row) = (Vec::new(), Vec::new(), false);
    for (i, tok) in tokens.iter().enumerate() {
        if prep.macro_calls.skip_tok.contains(&i) {
            continue;
        }
        if std::mem::take(&mut starts_row)
            && breaks[i] == LineBreak::AsInSource
            && !prep.in_inline_chain[i]
        {
            breaks[i] = LineBreak::RowStart;
        }
        if i > 0
            && (flags[i] & F_STARTS_ITEM) != 0
            && is_wrapped.last() != Some(&false)
            && breaks[i] == LineBreak::AsInSource
            && !prep.in_inline_chain[i]
        {
            breaks[i] = LineBreak::ItemStart;
        }
        let is_macro = prep.macro_calls.run_at_start.contains_key(&i);
        let separates = tok.text == "," && !is_macro;
        if sep_rows.last() == Some(&true) && !separates {
            flags[i] |= F_IN_ROW;
        }
        if is_macro {
            continue;
        }
        if is_opener(tok.text) {
            let w = (flags[i] & F_WRAP_OPEN) != 0;
            sep_rows.push((flags[i] & F_ROW_LIST_OPEN) != 0 && w);
            is_wrapped.push(w);
        } else if is_closer(tok.text) {
            sep_rows.pop();
            is_wrapped.pop();
        } else if separates && sep_rows.last() == Some(&true) {
            let before = &prep.slices[i];
            if before.has_visible_segment() {
                starts_row = !before.ends_line();
                if !starts_row {
                    breaks[i] = LineBreak::RowStart;
                }
            } else {
                breaks[i] = LineBreak::Forbidden;
                starts_row = true;
            }
        }
    }
}
