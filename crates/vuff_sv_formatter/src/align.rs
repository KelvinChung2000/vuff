//! Column alignment across rows. A group of rows is aligned only when
//! two rows share a source column with different padding.

use std::collections::HashMap;
use std::ops::Range;

use crate::emit::Chunk;
use crate::preservation::is_switch;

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

const COLUMNS: [Column; 6] = [
    Column::PackedRange,
    Column::Name,
    Column::Connection,
    Column::AfterLabel,
    Column::Assignment,
    Column::Comment,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourcePlace {
    column: usize,
    padding: usize,
}

impl SourcePlace {
    pub(crate) fn of(source: &str, offset: usize) -> Self {
        let line = source.as_bytes()[..offset]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |n| n + 1);
        let before = &source[line..offset];
        let column = display_width(before);
        let padding = column - display_width(before.trim_end_matches([' ', '\t']));
        Self { column, padding }
    }
}

fn display_width(text: &str) -> usize {
    let step = |w: usize, is_tab: bool| {
        if is_tab {
            (w / TAB_STOP + 1) * TAB_STOP
        } else {
            w + 1
        }
    };
    if text.is_ascii() {
        text.bytes().fold(0, |w, b| step(w, b == b'\t'))
    } else {
        text.chars().fold(0, |w, c| step(w, c == '\t'))
    }
}

type RowPos = (usize, usize);
type OpenBlock = (usize, Vec<Vec<RowPos>>, bool);

#[derive(Clone, Copy)]
struct Cell {
    column: Column,
    element: usize,
    at: usize,
    source: SourcePlace,
}

#[derive(Default)]
struct Line {
    start: usize,
    cells: Vec<Cell>,
}

pub(crate) struct Rows {
    lines: Vec<Line>,
    followers: Vec<(usize, usize)>,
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

    pub(crate) fn is_at_line_start(&self, out: &[Chunk<'_>], indent_len: usize) -> bool {
        let start = self.lines.last().map_or(0, |l| l.start);
        Shape::of(&out[start..], indent_len) == Shape::Blank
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
        if line.cells.iter().any(|c| c.column == column) {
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
        self.followers.push((element, line));
    }

    pub(crate) fn align(&self, out: &mut [Chunk<'_>], indent_unit: &str) {
        let line_count = self.lines.partition_point(|l| l.start <= out.len());
        let shapes: Vec<Shape> = (0..line_count)
            .map(|l| Shape::of(&out[self.elements(l, out.len())], indent_unit.len()))
            .collect();
        let mut pads: Vec<Vec<usize>> = self.lines.iter().map(|l| vec![0; l.cells.len()]).collect();

        for column in COLUMNS {
            for run in self.runs(column, &shapes) {
                let place = |(l, c): (usize, usize)| {
                    self.lines[l].cells[c].at + pads[l][..c].iter().sum::<usize>()
                };
                let touches = |(l, c): (usize, usize)| {
                    !ends_with_space(&out[..self.lines[l].cells[c].element], indent_unit)
                };
                let keeps_touching = run
                    .iter()
                    .any(|&r| touches(r) && self.source(r).padding == 0);
                let target = run
                    .iter()
                    .map(|&r| place(r) + usize::from(touches(r) && !keeps_touching))
                    .max()
                    .unwrap_or(0);
                let widths: Vec<usize> = run.iter().map(|&r| target - place(r)).collect();
                for (&(l, c), w) in run.iter().zip(widths) {
                    pads[l][c] = w;
                }
            }
        }

        for (line, lp) in self.lines.iter().zip(&pads) {
            for (cell, &w) in line.cells.iter().zip(lp) {
                out[cell.element] = Chunk::Pad(w);
            }
        }
        for &(element, line) in &self.followers {
            let shift: usize = self.lines[line]
                .cells
                .iter()
                .zip(&pads[line])
                .filter(|(c, _)| c.column != Column::Comment)
                .map(|(_, w)| w)
                .sum();
            out[element] = Chunk::Pad(shift);
        }
    }

    fn elements(&self, line: usize, end: usize) -> Range<usize> {
        let next = self.lines.get(line + 1).map_or(end, |n| n.start - 1);
        self.lines[line].start..next.max(self.lines[line].start)
    }

    fn runs(&self, column: Column, shapes: &[Shape]) -> Vec<Vec<RowPos>> {
        let mut runs = Vec::new();
        let mut open: Vec<OpenBlock> = Vec::new();
        for (line, &shape) in shapes.iter().enumerate() {
            let (indent, is_row) = match shape {
                Shape::Comment => continue,
                Shape::Barrier => {
                    for (_, g, _) in open.drain(..) {
                        runs.extend(self.aligned_runs(&g));
                    }
                    continue;
                }
                Shape::Blank => {
                    for b in &mut open {
                        b.2 = true;
                    }
                    continue;
                }
                Shape::Closer(i) => (i, false),
                Shape::Row(i) => (i, true),
            };
            while open
                .last()
                .is_some_and(|b| b.0 > indent || (b.0 < indent && column == Column::Comment))
            {
                if let Some((_, g, _)) = open.pop() {
                    runs.extend(self.aligned_runs(&g));
                }
            }
            let cell = self.lines[line]
                .cells
                .iter()
                .position(|c| c.column == column);
            let is_open = open.last().is_some_and(|b| b.0 == indent);
            match cell {
                Some(c) => {
                    if !is_open {
                        open.push((indent, Vec::new(), true));
                    }
                    if let Some((_, groups, ends)) = open.last_mut() {
                        if std::mem::take(ends) {
                            groups.push(Vec::new());
                        }
                        if let Some(g) = groups.last_mut() {
                            g.push((line, c));
                        }
                    }
                }
                None if is_row && is_open && column != Column::Comment => {
                    if let Some((_, g, _)) = open.pop() {
                        runs.extend(self.aligned_runs(&g));
                    }
                }
                None => {}
            }
        }
        for (_, g, _) in &open {
            runs.extend(self.aligned_runs(g));
        }
        runs
    }

    fn aligned_runs(&self, groups: &[Vec<RowPos>]) -> Vec<Vec<RowPos>> {
        let mut runs: Vec<(usize, bool, Vec<RowPos>)> = Vec::new();
        let mut follows = false;
        for group in groups {
            let aligned = self.aligned_column(group);
            let shared = aligned.or_else(|| {
                let col = self.source(*group.first()?).column;
                group
                    .iter()
                    .all(|&r| {
                        let p = self.source(r);
                        p.column == col && p.padding > 0
                    })
                    .then_some(col)
            });
            match (shared, runs.last_mut()) {
                (Some(col), Some((rc, is_al, rows))) if follows && *rc == col => {
                    *is_al |= aligned.is_some();
                    rows.extend(group);
                }
                (Some(col), _) => runs.push((col, aligned.is_some(), group.clone())),
                (None, _) => {}
            }
            follows = shared.is_some();
        }
        runs.into_iter()
            .filter_map(|(_, is_al, rows)| is_al.then_some(rows))
            .collect()
    }

    fn aligned_column(&self, group: &[(usize, usize)]) -> Option<usize> {
        let mut paddings: HashMap<usize, usize> = HashMap::new();
        group.iter().map(|&r| self.source(r)).find_map(|p| {
            let first = *paddings.entry(p.column).or_insert(p.padding);
            (first != p.padding && first.max(p.padding) > 1).then_some(p.column)
        })
    }

    fn source(&self, (line, cell): (usize, usize)) -> SourcePlace {
        self.lines[line].cells[cell].source
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Blank,
    Barrier,
    Comment,
    Closer(usize),
    Row(usize),
}

impl Shape {
    fn of(chunks: &[Chunk<'_>], indent_len: usize) -> Self {
        let mut indent = 0;
        for chunk in chunks {
            match chunk {
                Chunk::Newline => {}
                Chunk::Indent(n) => indent += *n as usize * indent_len,
                Chunk::Pad(n) => indent += *n,
                c => {
                    let s = c.as_str().unwrap_or("");
                    let visible = s.trim_start_matches([' ', '\t']);
                    indent += s.len() - visible.len();
                    if !visible.is_empty() {
                        return if is_switch(visible) {
                            Self::Barrier
                        } else if visible.starts_with("//") || visible.starts_with("/*") {
                            Self::Comment
                        } else if visible.starts_with([')', ']', '}']) {
                            Self::Closer(indent)
                        } else {
                            Self::Row(indent)
                        };
                    }
                }
            }
        }
        Self::Blank
    }
}

fn ends_with_space(chunks: &[Chunk<'_>], indent_unit: &str) -> bool {
    for chunk in chunks.iter().rev() {
        match chunk {
            Chunk::Newline | Chunk::Pad(0) | Chunk::Indent(0) => {}
            Chunk::Pad(_) => return true,
            Chunk::Indent(_) => return indent_unit.ends_with(' '),
            c => {
                if let Some(s) = c.as_str().filter(|s| !s.is_empty()) {
                    return s.ends_with(' ');
                }
            }
        }
    }
    false
}
