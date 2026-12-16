//! Column alignment of a wrapped ANSI port list: direction, type, packed
//! dimension, name. A row takes part when its header sits on one line of
//! its own without comments. Other rows keep their normal spacing.

use vuff_sv_ast::{NodeEvent, RefNode, SyntaxTree, Token};

use crate::context::FormatCtx;
use crate::tokens::delimiters::{is_closer, is_opener};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PortColumn {
    Direction,
    Type,
    Packed,
    Name,
}
type PortHeader = Vec<(usize, Option<PortColumn>)>;

#[derive(Debug, Clone, Copy)]
struct Cell {
    column: PortColumn,
    first: usize,
    last: usize,
}

#[derive(Debug, Clone, Copy)]
struct PackedRange {
    open: usize,
    colon: usize,
    close: usize,
}

#[derive(Debug, Default)]
struct Widths {
    direction: usize,
    ty: usize,
    high_bound: usize,
    packed: usize,
}
pub(crate) fn port_column_gaps(ctx: &FormatCtx<'_>) -> Vec<Option<usize>> {
    let mut gaps = vec![None; ctx.tokens.len()];
    for list in port_headers(ctx.tree, ctx.tokens) {
        let rows: Vec<Vec<Cell>> = list
            .iter()
            .filter_map(|header| aligned_cells(ctx, header))
            .collect();
        let widths = Widths::of(ctx, &rows);
        for row in &rows {
            place_row(ctx, row, &widths, &mut gaps);
        }
    }
    gaps
}

fn port_headers(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<Vec<PortHeader>> {
    let mut lists: Vec<Vec<PortHeader>> = Vec::new();
    let mut in_header = false;
    let mut column: Option<PortColumn> = None;

    for event in tree.into_iter().event() {
        match event {
            NodeEvent::Enter(RefNode::ListOfPortDeclarations(_)) => lists.push(Vec::new()),
            NodeEvent::Enter(RefNode::AnsiPortDeclaration(_)) => {
                if let Some(list) = lists.last_mut() {
                    list.push(PortHeader::new());
                }
                in_header = true;
                column = None;
            }
            NodeEvent::Leave(RefNode::AnsiPortDeclaration(_)) => in_header = false,
            NodeEvent::Enter(RefNode::PortDirection(_)) => column = Some(PortColumn::Direction),
            NodeEvent::Enter(
                RefNode::NetPortType(_)
                | RefNode::VariablePortType(_)
                | RefNode::InterfacePortHeader(_),
            )
            | NodeEvent::Leave(RefNode::PackedDimension(_)) => column = Some(PortColumn::Type),
            NodeEvent::Enter(RefNode::PackedDimension(_)) => column = Some(PortColumn::Packed),
            NodeEvent::Enter(RefNode::PortIdentifier(_)) => column = Some(PortColumn::Name),
            NodeEvent::Leave(
                RefNode::PortDirection(_)
                | RefNode::NetPortType(_)
                | RefNode::VariablePortType(_)
                | RefNode::InterfacePortHeader(_),
            ) => column = None,
            NodeEvent::Enter(RefNode::Locate(loc)) if in_header => {
                let token = tokens.binary_search_by_key(&loc.offset, |t| t.offset);
                let header = lists.last_mut().and_then(|list| list.last_mut());
                if let (Ok(i), Some(header)) = (token, header) {
                    header.push((i, column));
                    in_header = column != Some(PortColumn::Name);
                }
            }
            _ => {}
        }
    }
    lists
}

fn aligned_cells(ctx: &FormatCtx<'_>, header: &PortHeader) -> Option<Vec<Cell>> {
    let mut cells: Vec<Cell> = Vec::new();
    let emitted = header
        .iter()
        .filter(|(i, _)| !ctx.masks.macro_calls.skip_tok.contains(i))
        .skip_while(|(_, column)| column.is_none());
    for &(i, column) in emitted {
        let column = column?;
        match cells.last_mut() {
            None if !starts_line(ctx, i) => return None,
            Some(_) if !ctx.trivia.slices[i].is_inline_blank() => return None,
            Some(cell) if cell.column > column => return None,
            Some(cell) if cell.column == column => cell.last = i,
            _ => cells.push(Cell {
                column,
                first: i,
                last: i,
            }),
        }
    }
    (cells.last()?.column == PortColumn::Name).then_some(cells)
}

fn starts_line(ctx: &FormatCtx<'_>, i: usize) -> bool {
    ctx.masks.list_layout.line_breaks[i].is_required() || ctx.trivia.slices[i].ends_line()
}

impl Widths {
    fn of(ctx: &FormatCtx<'_>, rows: &[Vec<Cell>]) -> Self {
        let mut widths = Self::default();
        let mut low_bound = 0;
        for cell in rows.iter().flatten() {
            let width = ctx.inline_width(cell.first, cell.last);
            match cell.column {
                PortColumn::Direction => widths.direction = widths.direction.max(width),
                PortColumn::Type => widths.ty = widths.ty.max(width),
                PortColumn::Packed => match PackedRange::of(ctx, cell) {
                    Some(range) => {
                        widths.high_bound = widths.high_bound.max(range.high_bound_width(ctx));
                        low_bound = low_bound.max(range.low_bound_width(ctx));
                    }
                    None => widths.packed = widths.packed.max(width),
                },
                PortColumn::Name => {}
            }
        }
        if widths.high_bound > 0 {
            let range = "[:]".len() + widths.high_bound + low_bound;
            widths.packed = widths.packed.max(range);
        }
        widths
    }

    fn start_of(&self, column: PortColumn) -> usize {
        [
            (PortColumn::Direction, self.direction),
            (PortColumn::Type, self.ty),
            (PortColumn::Packed, self.packed),
        ]
        .into_iter()
        .filter(|&(left, width)| left < column && width > 0)
        .map(|(_, width)| width + " ".len())
        .sum()
    }
}

impl PackedRange {
    fn of(ctx: &FormatCtx<'_>, cell: &Cell) -> Option<Self> {
        let is_plain = |i: &usize| !ctx.masks.macro_calls.run_at_start.contains_key(i);
        let mut depth = 0;
        let mut colon = None;
        for i in ctx.emitted_tokens(cell.first, cell.last).filter(is_plain) {
            if depth == 0 && i != cell.first {
                return None;
            }
            match ctx.tokens[i].text {
                text if is_opener(text) => depth += 1,
                text if is_closer(text) => depth -= 1,
                ":" if depth == 1 && colon.is_none() => colon = Some(i),
                _ => {}
            }
        }
        let has_brackets = [(cell.first, "["), (cell.last, "]")]
            .iter()
            .all(|(i, bracket)| is_plain(i) && ctx.tokens[*i].text == *bracket);
        Some(Self {
            open: cell.first,
            colon: colon.filter(|_| has_brackets)?,
            close: cell.last,
        })
    }

    fn high_bound_width(&self, ctx: &FormatCtx<'_>) -> usize {
        ctx.inline_width(self.open + 1, self.colon - 1)
    }

    fn low_bound_width(&self, ctx: &FormatCtx<'_>) -> usize {
        ctx.inline_width(self.colon + 1, self.close - 1)
    }
}

fn place_row(ctx: &FormatCtx<'_>, row: &[Cell], widths: &Widths, gaps: &mut [Option<usize>]) {
    let mut filled = 0;
    for cell in row {
        let start = widths.start_of(cell.column);
        gaps[cell.first] = Some(start - filled);
        let mut width = ctx.inline_width(cell.first, cell.last);
        if cell.column == PortColumn::Packed {
            if let Some(range) = PackedRange::of(ctx, cell) {
                let (high, low) = (range.high_bound_width(ctx), range.low_bound_width(ctx));
                gaps[range.open + 1] = Some(widths.high_bound - high);
                gaps[range.colon] = Some(0);
                gaps[range.colon + 1] = Some(0);
                width = "[:]".len() + widths.high_bound + low;
                gaps[range.close] = Some(0);
            }
        }
        filled = start + width;
    }
}
