//! Column alignment across rows. The author asks for it the way a
//! newline asks for a wrapped group: where two rows of a group put the
//! same column at the same place with different padding, the whole group
//! is aligned. Other runs keep single spaces.

use std::collections::HashMap;
use std::ops::Range;

use vuff_formatter::FormatElement;
use vuff_sv_ast::{NodeEvent, RefNode, SyntaxTree, Token};

use crate::extent::first_offset;
use crate::punctuation::{Punctuation, Role};
use crate::unformatted::is_switch;

const TAB_STOP: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Column {
    PackedRange,
    Name,
    Connection,
    AfterLabel,
    Assignment,
    Comment,
}

/// In the order in which they follow each other on a line.
const COLUMNS: [Column; 6] = [
    Column::PackedRange,
    Column::Name,
    Column::Connection,
    Column::AfterLabel,
    Column::Assignment,
    Column::Comment,
];

/// Where the author put a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourcePlace {
    column: usize,
    padding: usize,
}

impl SourcePlace {
    pub(crate) fn of(source: &str, offset: usize) -> Self {
        let line = source[..offset]
            .rfind('\n')
            .map_or(0, |newline| newline + 1);
        let before = &source[line..offset];
        let column = display_width(before);
        let padding = column - display_width(before.trim_end_matches([' ', '\t']));
        Self { column, padding }
    }
}

fn display_width(text: &str) -> usize {
    text.chars().fold(0, |width, c| {
        if c == '\t' {
            (width / TAB_STOP + 1) * TAB_STOP
        } else {
            width + 1
        }
    })
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    column: Column,
    element: usize,
    at: usize,
    source: SourcePlace,
}

#[derive(Debug, Default)]
struct Line {
    start: usize,
    cells: Vec<Cell>,
}

/// The lines of the output and the cells that can be padded.
#[derive(Debug)]
pub(crate) struct Rows {
    lines: Vec<Line>,
    followers: Vec<Follower>,
}

/// An element of padding that repeats the column of an earlier line.
#[derive(Debug, Clone, Copy)]
struct Follower {
    element: usize,
    line: usize,
}

impl Default for Rows {
    fn default() -> Self {
        Self {
            lines: vec![Line::default()],
            followers: Vec::new(),
        }
    }
}

impl Rows {
    pub(crate) fn start_line(&mut self, start: usize) {
        self.lines.push(Line {
            start,
            cells: Vec::new(),
        });
    }

    pub(crate) fn is_at_line_start(&self, out: &[FormatElement]) -> bool {
        let start = self.lines.last().map_or(0, |line| line.start);
        Shape::of(&out[start..]) == Shape::Blank
    }

    pub(crate) fn current_line(&self) -> usize {
        self.lines.len() - 1
    }

    pub(crate) fn add_cell(
        &mut self,
        column: Column,
        element: usize,
        at: usize,
        source: SourcePlace,
    ) -> bool {
        let Some(line) = self.lines.last_mut() else {
            return false;
        };
        if line.cells.iter().any(|cell| cell.column == column) {
            return false;
        }
        line.cells.push(Cell {
            column,
            element,
            at,
            source,
        });
        true
    }

    pub(crate) fn follow(&mut self, element: usize, line: usize) {
        self.followers.push(Follower { element, line });
    }

    pub(crate) fn align(&self, out: &mut [FormatElement]) {
        let line_count = self.lines.partition_point(|line| line.start <= out.len());
        let shapes: Vec<Shape> = (0..line_count)
            .map(|line| Shape::of(&out[self.elements(line, out.len())]))
            .collect();
        let mut pads: Vec<Vec<usize>> = self.lines.iter().map(|l| vec![0; l.cells.len()]).collect();

        for column in COLUMNS {
            for run in self.runs(column, &shapes) {
                let place = |row: &Row| {
                    let shift: usize = pads[row.line][..row.cell].iter().sum();
                    self.lines[row.line].cells[row.cell].at + shift
                };
                let touches = |row: &Row| {
                    let cell = self.lines[row.line].cells[row.cell];
                    !ends_with_space(&out[..cell.element])
                };
                let keeps_touching = run
                    .iter()
                    .any(|row| touches(row) && self.source(*row).padding == 0);
                let target = run
                    .iter()
                    .map(|row| place(row) + usize::from(touches(row) && !keeps_touching))
                    .max()
                    .unwrap_or(0);
                let widths: Vec<usize> = run.iter().map(|row| target - place(row)).collect();
                for (row, width) in run.iter().zip(widths) {
                    pads[row.line][row.cell] = width;
                }
            }
        }

        for (line, pads) in self.lines.iter().zip(&pads) {
            for (cell, &width) in line.cells.iter().zip(pads) {
                out[cell.element] = spaces(width);
            }
        }
        for follower in &self.followers {
            let shift: usize = self.lines[follower.line]
                .cells
                .iter()
                .zip(&pads[follower.line])
                .filter(|(cell, _)| cell.column != Column::Comment)
                .map(|(_, width)| width)
                .sum();
            out[follower.element] = spaces(shift);
        }
    }

    fn elements(&self, line: usize, end: usize) -> Range<usize> {
        let next = self.lines.get(line + 1).map_or(end, |next| next.start - 1);
        self.lines[line].start..next.max(self.lines[line].start)
    }

    /// The runs of rows that the author aligned in `column`.
    fn runs(&self, column: Column, shapes: &[Shape]) -> Vec<Vec<Row>> {
        let mut runs = Vec::new();
        let mut open: Vec<Block> = Vec::new();
        for (line, shape) in shapes.iter().enumerate() {
            let (indent, is_row) = match *shape {
                Shape::Comment => continue,
                Shape::Barrier => {
                    runs.extend(
                        open.drain(..)
                            .flat_map(|block| self.aligned_runs(&block.groups)),
                    );
                    continue;
                }
                Shape::Blank => {
                    for block in &mut open {
                        block.ends_group = true;
                    }
                    continue;
                }
                Shape::Closer { indent } => (indent, false),
                Shape::Row { indent } => (indent, true),
            };
            let crosses_indents = column != Column::Comment;
            while open.last().is_some_and(|block| {
                block.indent > indent || (block.indent < indent && !crosses_indents)
            }) {
                runs.extend(
                    open.pop()
                        .map(|block| self.aligned_runs(&block.groups))
                        .into_iter()
                        .flatten(),
                );
            }
            let cell = self.lines[line]
                .cells
                .iter()
                .position(|cell| cell.column == column);
            let is_open = open.last().is_some_and(|block| block.indent == indent);
            match cell {
                Some(cell) => {
                    if !is_open {
                        open.push(Block::new(indent));
                    }
                    if let Some(block) = open.last_mut() {
                        block.push(Row { line, cell });
                    }
                }
                None if is_row && is_open && column != Column::Comment => {
                    runs.extend(
                        open.pop()
                            .map(|block| self.aligned_runs(&block.groups))
                            .into_iter()
                            .flatten(),
                    );
                }
                None => {}
            }
        }
        runs.extend(
            open.iter()
                .flat_map(|block| self.aligned_runs(&block.groups)),
        );
        runs
    }

    /// Joins groups that blank lines separate but that share a column.
    fn aligned_runs(&self, groups: &[Vec<Row>]) -> Vec<Vec<Row>> {
        let mut runs: Vec<(usize, bool, Vec<Row>)> = Vec::new();
        let mut follows_run = false;
        for group in groups {
            let aligned = self.aligned_column(group);
            let shared = aligned.or_else(|| self.shared_column(group));
            match (shared, runs.last_mut()) {
                (Some(column), Some((run_column, is_aligned, rows)))
                    if follows_run && *run_column == column =>
                {
                    *is_aligned |= aligned.is_some();
                    rows.extend(group);
                }
                (Some(column), _) => runs.push((column, aligned.is_some(), group.clone())),
                (None, _) => {}
            }
            follows_run = shared.is_some();
        }
        runs.into_iter()
            .filter(|(_, is_aligned, _)| *is_aligned)
            .map(|(_, _, rows)| rows)
            .collect()
    }

    fn aligned_column(&self, group: &[Row]) -> Option<usize> {
        let mut paddings: HashMap<usize, usize> = HashMap::new();
        group.iter().map(|row| self.source(*row)).find_map(|place| {
            let first = *paddings.entry(place.column).or_insert(place.padding);
            (first != place.padding && first.max(place.padding) > 1).then_some(place.column)
        })
    }

    fn shared_column(&self, group: &[Row]) -> Option<usize> {
        let column = self.source(*group.first()?).column;
        group
            .iter()
            .map(|row| self.source(*row))
            .all(|place| place.column == column && place.padding > 0)
            .then_some(column)
    }

    fn source(&self, row: Row) -> SourcePlace {
        self.lines[row.line].cells[row.cell].source
    }
}

#[derive(Debug, Clone, Copy)]
struct Row {
    line: usize,
    cell: usize,
}

/// Rows at one indent, in groups that blank lines separate.
#[derive(Debug)]
struct Block {
    indent: usize,
    groups: Vec<Vec<Row>>,
    ends_group: bool,
}

impl Block {
    const fn new(indent: usize) -> Self {
        Self {
            indent,
            groups: Vec::new(),
            ends_group: true,
        }
    }

    fn push(&mut self, row: Row) {
        if std::mem::take(&mut self.ends_group) {
            self.groups.push(Vec::new());
        }
        if let Some(group) = self.groups.last_mut() {
            group.push(row);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Blank,
    Barrier,
    Comment,
    Closer { indent: usize },
    Row { indent: usize },
}

impl Shape {
    fn of(elements: &[FormatElement]) -> Self {
        let mut indent = 0;
        for element in elements {
            let text = element_text(element);
            let visible = text.trim_start_matches([' ', '\t']);
            indent += text.len() - visible.len();
            if visible.is_empty() {
                continue;
            }
            return if is_switch(visible) {
                Self::Barrier
            } else if visible.starts_with("//") || visible.starts_with("/*") {
                Self::Comment
            } else if visible.starts_with([')', ']', '}']) {
                Self::Closer { indent }
            } else {
                Self::Row { indent }
            };
        }
        Self::Blank
    }
}

fn element_text(element: &FormatElement) -> &str {
    match element {
        FormatElement::Text(text) => text,
        FormatElement::StaticText(text) => text,
        _ => "",
    }
}

fn ends_with_space(elements: &[FormatElement]) -> bool {
    elements
        .iter()
        .rev()
        .map(element_text)
        .find(|text| !text.is_empty())
        .is_some_and(|text| text.ends_with(' '))
}

fn spaces(width: usize) -> FormatElement {
    FormatElement::Text(" ".repeat(width).into())
}

/// The column that each token opens when it stands outside brackets.
/// `list::port_columns` aligns the header of an ANSI port.
pub(crate) fn column_cells(
    tree: &SyntaxTree,
    tokens: &[Token<'_>],
    punctuation: &Punctuation,
) -> Vec<Option<Column>> {
    let mut cells = vec![None; tokens.len()];
    for (i, token) in tokens.iter().enumerate() {
        let previous = |back: usize| i.checked_sub(back).map(|p| tokens[p].text);
        cells[i] = match token.text {
            "=" | "<=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
            | "<<<=" | ">>>=" => Some(Column::Assignment),
            "(" if previous(2) == Some(".") => Some(Column::Connection),
            "[" if punctuation.roles[i] == Role::PackedBracket && previous(1) != Some("]") => {
                Some(Column::PackedRange)
            }
            _ if previous(1) == Some(":")
                && punctuation.roles[i - 1] == Role::Other
                && !previous(2).is_some_and(|text| matches!(text, "begin" | "fork" | "end")) =>
            {
                Some(Column::AfterLabel)
            }
            _ => None,
        };
    }
    let mut port_list_depth: u32 = 0;
    for event in tree.into_iter().event() {
        let node = match event {
            NodeEvent::Enter(RefNode::ListOfPortDeclarations(_)) => {
                port_list_depth += 1;
                continue;
            }
            NodeEvent::Leave(RefNode::ListOfPortDeclarations(_)) => {
                port_list_depth -= 1;
                continue;
            }
            NodeEvent::Enter(node) => node,
            NodeEvent::Leave(_) => continue,
        };
        if let (RefNode::PackedDimension(dimension), 1..) = (&node, port_list_depth) {
            let bracket = first_offset(*dimension)
                .and_then(|offset| tokens.binary_search_by_key(&offset, |t| t.offset).ok());
            if let Some(bracket) = bracket {
                cells[bracket] = None;
            }
        }
        let name = declared_name(&node)
            .and_then(|offset| tokens.binary_search_by_key(&offset, |t| t.offset).ok());
        if let Some(name) = name {
            cells[name] = Some(Column::Name);
        }
    }
    cells
}

fn declared_name(node: &RefNode<'_>) -> Option<usize> {
    match node {
        RefNode::ListOfVariableDeclAssignments(list) => first_offset(*list),
        RefNode::ListOfNetDeclAssignments(list) => first_offset(*list),
        RefNode::ListOfParamAssignments(list) => first_offset(*list),
        RefNode::ListOfPortIdentifiers(list) => first_offset(*list),
        RefNode::ListOfVariableIdentifiers(list) => first_offset(*list),
        RefNode::ListOfVariablePortIdentifiers(list) => first_offset(*list),
        RefNode::ListOfTypeAssignments(list) => first_offset(*list),
        RefNode::ListOfTfVariableIdentifiers(list) => first_offset(*list),
        RefNode::TypeDeclarationDataType(declaration) => first_offset(&declaration.nodes.2),
        _ => None,
    }
}
