//! Where the layout, rather than the source, decides whether a token
//! starts a line. Covers statements and body items, wrapped groups,
//! multi-line attributes and the one-row-per-line lists (instance ports,
//! parameters, ANSI ports).

use vuff_sv_ast::Token;

use crate::attribute::spans::AttributeSpan;
use crate::expr::MacroCallInfo;
use crate::list::wrap_mask::{is_empty_row_list, WrapMasks};
use crate::tokens::delimiters::{is_closer, is_opener};
use crate::trivia::TriviaMap;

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

#[derive(Debug)]
pub(crate) struct ListLayout {
    pub(crate) line_breaks: Vec<LineBreak>,
    pub(crate) in_row: Vec<bool>,
}

pub(crate) fn list_layout(
    tokens: &[Token<'_>],
    trivia: &TriviaMap,
    macro_calls: &MacroCallInfo,
    attributes: &[AttributeSpan],
    row_list_open: &[bool],
    starts_item: &[bool],
    wrap: &WrapMasks,
) -> ListLayout {
    let mut breaks = vec![LineBreak::AsInSource; tokens.len()];

    for attribute in attributes.iter().filter(|a| a.is_multiline) {
        breaks[(attribute.start + 1).min(attribute.end)] = LineBreak::GroupEdge;
        breaks[attribute.end] = LineBreak::GroupEdge;
    }
    for i in 0..tokens.len() {
        if wrap.close[i] || (i > 0 && wrap.open[i - 1]) {
            breaks[i] = LineBreak::GroupEdge;
        }
        if i > 0 && is_empty_row_list(tokens, trivia, row_list_open, i - 1, i) {
            breaks[i] = LineBreak::Forbidden;
        }
    }

    let mut in_row = vec![false; tokens.len()];
    let mut separates_rows: Vec<bool> = Vec::new();
    let mut is_wrapped: Vec<bool> = Vec::new();
    let mut starts_row = false;
    for (i, token) in tokens.iter().enumerate() {
        if macro_calls.skip_tok.contains(&i) {
            continue;
        }
        if std::mem::take(&mut starts_row)
            && breaks[i] == LineBreak::AsInSource
            && !trivia.in_inline_chain[i]
        {
            breaks[i] = LineBreak::RowStart;
        }
        if i > 0
            && starts_item[i]
            && is_wrapped.last() != Some(&false)
            && breaks[i] == LineBreak::AsInSource
            && !trivia.in_inline_chain[i]
        {
            breaks[i] = LineBreak::ItemStart;
        }
        let is_macro = macro_calls.run_at_start.contains_key(&i);
        let separates = token.text == "," && !is_macro;
        in_row[i] = separates_rows.last() == Some(&true) && !separates;
        if is_macro {
            continue;
        }
        if is_opener(token.text) {
            separates_rows.push(row_list_open[i] && wrap.open[i]);
            is_wrapped.push(wrap.open[i]);
        } else if is_closer(token.text) {
            separates_rows.pop();
            is_wrapped.pop();
        } else if separates && separates_rows.last() == Some(&true) {
            let before_comma = &trivia.slices[i];
            if before_comma.has_visible_segment() {
                starts_row = !before_comma.ends_line();
                if !starts_row {
                    breaks[i] = LineBreak::RowStart;
                }
            } else {
                breaks[i] = LineBreak::Forbidden;
                starts_row = true;
            }
        }
    }
    ListLayout {
        line_breaks: breaks,
        in_row,
    }
}
