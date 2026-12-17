//! Column widths of direction, type and packed range in ANSI port lists.

use std::ops::Range;

use vuff_sv_ast::{RefNode, Token};

use crate::analyze::{Analysis, Leave, Rule, Walk};
use crate::flags::F_PORT_PACKED;
use crate::gap::{gap_between, is_closer, is_opener, token_text, Gap};
use crate::trivia::{first_offset, PrepData};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PortColumn {
    Direction,
    Type,
    Packed,
    Name,
}

type PortHeader = Vec<(usize, Option<PortColumn>)>;

#[derive(Default)]
pub(crate) struct PortColumns {
    list_depth: u32,
    lists: Vec<Vec<PortHeader>>,
    in_header: bool,
    column: Option<PortColumn>,
}

impl Rule for PortColumns {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        match node {
            RefNode::ListOfPortDeclarations(_) => {
                self.list_depth += 1;
                self.lists.push(Vec::new());
            }
            RefNode::AnsiPortDeclaration(_) => {
                if let Some(list) = self.lists.last_mut() {
                    list.push(PortHeader::new());
                }
                self.in_header = true;
                self.column = None;
            }
            RefNode::PortDirection(_) => self.column = Some(PortColumn::Direction),
            RefNode::NetPortType(_)
            | RefNode::VariablePortType(_)
            | RefNode::InterfacePortHeader(_) => self.column = Some(PortColumn::Type),
            RefNode::PackedDimension(d) => {
                self.column = Some(PortColumn::Packed);
                if self.list_depth > 0 {
                    w.set_flag(first_offset(*d), F_PORT_PACKED);
                }
            }
            RefNode::PortIdentifier(_) => {
                self.column = Some(PortColumn::Name);
                return Leave::Skip;
            }
            _ => return Leave::Skip,
        }
        Leave::Call
    }

    fn token(&mut self, _: &mut Walk<'_>, index: usize) {
        if !self.in_header {
            return;
        }
        if let Some(header) = self.lists.last_mut().and_then(|list| list.last_mut()) {
            header.push((index, self.column));
            self.in_header = self.column != Some(PortColumn::Name);
        }
    }

    fn leave(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>, _: Range<usize>) {
        match node {
            RefNode::ListOfPortDeclarations(_) => self.list_depth -= 1,
            RefNode::AnsiPortDeclaration(_) => self.in_header = false,
            RefNode::PackedDimension(_) => self.column = Some(PortColumn::Type),
            RefNode::PortDirection(_)
            | RefNode::NetPortType(_)
            | RefNode::VariablePortType(_)
            | RefNode::InterfacePortHeader(_) => self.column = None,
            _ => {}
        }
    }
}

impl PortColumns {
    pub(crate) fn gaps(
        &self,
        tokens: &[Token<'_>],
        prep: &PrepData<'_>,
        a: &Analysis,
    ) -> Vec<Option<usize>> {
        let mut gaps = vec![None; tokens.len()];
        for list in &self.lists {
            let rows: Vec<Vec<(PortColumn, usize, usize)>> = list
                .iter()
                .filter_map(|h| aligned_cells(prep, a, h))
                .collect();
            if rows.is_empty() {
                continue;
            }
            let (mut dir_w, mut ty_w, mut hi_w, mut lo_w, mut pk_w) = (0, 0, 0, 0, 0);
            for &(col, first, last) in rows.iter().flatten() {
                let w = inline_width(tokens, prep, a, first, last);
                match col {
                    PortColumn::Direction => dir_w = dir_w.max(w),
                    PortColumn::Type => ty_w = ty_w.max(w),
                    PortColumn::Packed => match packed_colon(tokens, prep, first, last) {
                        Some(c) => {
                            hi_w = hi_w.max(inline_width(tokens, prep, a, first + 1, c - 1));
                            lo_w = lo_w.max(inline_width(tokens, prep, a, c + 1, last - 1));
                        }
                        None => pk_w = pk_w.max(w),
                    },
                    PortColumn::Name => {}
                }
            }
            if hi_w > 0 {
                pk_w = pk_w.max(3 + hi_w + lo_w);
            }
            let cols = [
                (PortColumn::Direction, dir_w),
                (PortColumn::Type, ty_w),
                (PortColumn::Packed, pk_w),
            ];
            for row in &rows {
                let mut filled = 0;
                for &(col, first, last) in row {
                    let start: usize = cols
                        .iter()
                        .filter(|&&(left, w)| left < col && w > 0)
                        .map(|&(_, w)| w + 1)
                        .sum();
                    gaps[first] = Some(start - filled);
                    let mut w = inline_width(tokens, prep, a, first, last);
                    if col == PortColumn::Packed {
                        if let Some(c) = packed_colon(tokens, prep, first, last) {
                            gaps[first + 1] =
                                Some(hi_w - inline_width(tokens, prep, a, first + 1, c - 1));
                            gaps[c] = Some(0);
                            gaps[c + 1] = Some(0);
                            gaps[last] = Some(0);
                            w = 3 + hi_w + inline_width(tokens, prep, a, c + 1, last - 1);
                        }
                    }
                    filled = start + w;
                }
            }
        }
        gaps
    }
}

fn inline_width(
    tokens: &[Token<'_>],
    prep: &PrepData<'_>,
    a: &Analysis,
    first: usize,
    last: usize,
) -> usize {
    let (mut width, mut last_emitted) = (0, None);
    for i in (first..=last).filter(|i| !prep.macro_calls.skip_tok.contains(i)) {
        if let Some(p) = last_emitted {
            width += usize::from(gap_between(tokens, prep, a, p, i) == Gap::Space);
        }
        width += token_text(tokens, prep, i).chars().count();
        last_emitted = Some(i);
    }
    width
}

fn aligned_cells(
    prep: &PrepData<'_>,
    a: &Analysis,
    header: &PortHeader,
) -> Option<Vec<(PortColumn, usize, usize)>> {
    let mut cells: Vec<(PortColumn, usize, usize)> = Vec::new();
    for &(i, col) in header
        .iter()
        .filter(|(i, _)| !prep.macro_calls.skip_tok.contains(i))
        .skip_while(|(_, col)| col.is_none())
    {
        let col = col?;
        match cells.last_mut() {
            None if !(a.line_breaks[i].is_required() || prep.slices[i].ends_line()) => return None,
            Some(_) if !prep.slices[i].is_inline_blank() => return None,
            Some(c) if c.0 > col => return None,
            Some(c) if c.0 == col => c.2 = i,
            _ => cells.push((col, i, i)),
        }
    }
    (cells.last()?.0 == PortColumn::Name).then_some(cells)
}

fn packed_colon(
    tokens: &[Token<'_>],
    prep: &PrepData<'_>,
    first: usize,
    last: usize,
) -> Option<usize> {
    let is_plain = |i: usize| !prep.macro_calls.run_at_start.contains_key(&i);
    if !is_plain(first) || tokens[first].text != "[" || !is_plain(last) || tokens[last].text != "]"
    {
        return None;
    }
    let (mut depth, mut colon) = (0, None);
    for i in (first..=last).filter(|&i| !prep.macro_calls.skip_tok.contains(&i) && is_plain(i)) {
        if depth == 0 && i != first {
            return None;
        }
        match tokens[i].text {
            t if is_opener(t) => depth += 1,
            t if is_closer(t) => depth -= 1,
            ":" if depth == 1 && colon.is_none() => colon = Some(i),
            _ => {}
        }
    }
    colon
}
