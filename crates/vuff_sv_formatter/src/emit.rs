//! Zero-copy chunk emitter: writes tokens, trivia, indents, and alignment
//! cells in one pass, then renders directly into a pre-sized String.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use vuff_config::{BeginStyle, FormatOptions, IndentStyle};
use vuff_sv_ast::{Parsed, Token};

use crate::align::{Column, Rows, SourcePlace};
use crate::analyze::Analysis;
use crate::flags::{
    F_CLOSES_BODY, F_DIR_RESUME, F_DIR_START, F_INSTANCE_PARAM_POUND, F_INSTANCE_PAREN, F_IN_ROW,
    F_PARAM_LIST_PAREN, F_PORT_PAREN, F_STMT_BOUNDARY, F_STMT_RESET, F_WRAP_CLOSE, F_WRAP_OPEN,
};
use crate::gap::{gap_between, is_closer, is_opener, Gap};
use crate::list::line_breaks::LineBreak;
use crate::trivia::{ChainPosition, PrepData, SegKind, TriviaSlice};

pub(crate) enum Chunk<'a> {
    Str(&'a str),
    Owned(String),
    Indent(u32),
    Pad(usize),
    Newline,
    Insertion(&'static str),
}

impl Chunk<'_> {
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) | Self::Insertion(s) => Some(s),
            Self::Owned(s) => Some(s),
            _ => None,
        }
    }
}

struct Emitter<'a> {
    indent_unit: String,
    indent_width: u8,
    depth: u32,
    in_statement: bool,
    out: Vec<Chunk<'a>>,
    open_chains: Vec<u32>,
    has_insertions: bool,
    rows: Rows,
    line_nesting: i32,
    col: u32,
}

impl<'a> Emitter<'a> {
    fn new(opts: &FormatOptions, capacity: usize) -> Self {
        let indent_unit = match opts.indent_style {
            IndentStyle::Tabs => "\t".to_owned(),
            IndentStyle::Spaces => " ".repeat(usize::from(opts.indent_width)),
        };
        Self {
            indent_unit,
            indent_width: opts.indent_width,
            depth: 0,
            in_statement: false,
            out: Vec::with_capacity(capacity),
            open_chains: Vec::new(),
            has_insertions: false,
            rows: Rows::default(),
            line_nesting: 0,
            col: 0,
        }
    }

    fn push_str(&mut self, s: &'a str) {
        self.col += char_count(s);
        self.out.push(Chunk::Str(s));
    }

    fn push_owned(&mut self, s: String) {
        self.col += char_count(&s);
        self.out.push(Chunk::Owned(s));
    }

    fn push_pad(&mut self, width: usize) {
        if width > 0 {
            self.col += width as u32;
            self.out.push(Chunk::Pad(width));
        }
    }

    fn push_insertion(&mut self, s: &'static str) {
        self.has_insertions = true;
        self.col += s.len() as u32;
        self.out.push(Chunk::Insertion(s));
    }

    fn push_hardline(&mut self) {
        self.col = 0;
        self.out.push(Chunk::Newline);
        self.rows.start_line(self.out.len());
        self.line_nesting = 0;
    }

    fn push_indent_levels(&mut self, levels: u32) {
        if levels > 0 {
            self.col += levels * self.indent_unit.len() as u32;
            self.out.push(Chunk::Indent(levels));
        }
    }

    fn push_indent_for_new_line(&mut self) {
        self.push_indent_levels(self.depth + u32::from(self.in_statement));
    }

    fn ensure_fresh_line(&mut self) {
        if self.col != 0 {
            self.push_hardline();
        }
    }

    fn push_cell(&mut self, column: Column, source: SourcePlace) {
        if self.line_nesting == 0
            && !self
                .rows
                .is_at_line_start(&self.out, self.indent_unit.len())
            && self
                .rows
                .add_cell(column, self.out.len(), self.col as usize, source)
        {
            self.out.push(Chunk::Pad(0));
        }
    }

    fn push_multiline(&mut self, text: Cow<'a, str>) {
        let mut first = true;
        match text {
            Cow::Borrowed(s) => {
                for line in s.split('\n') {
                    if !first {
                        self.push_hardline();
                    }
                    first = false;
                    if !line.is_empty() {
                        self.push_str(line);
                    }
                }
            }
            Cow::Owned(s) => {
                for line in s.split('\n') {
                    if !first {
                        self.push_hardline();
                    }
                    first = false;
                    if !line.is_empty() {
                        self.push_owned(line.to_owned());
                    }
                }
            }
        }
    }

    fn render(&self, include_insertions: bool) -> String {
        let cap: usize = self
            .out
            .iter()
            .map(|c| match c {
                Chunk::Str(s) => s.len(),
                Chunk::Owned(s) => s.len(),
                Chunk::Indent(n) => *n as usize * self.indent_unit.len(),
                Chunk::Pad(n) => *n,
                Chunk::Newline => 1,
                Chunk::Insertion(s) => usize::from(include_insertions) * s.len(),
            })
            .sum();
        let mut s = String::with_capacity(cap);
        for c in &self.out {
            match c {
                Chunk::Str(t) => s.push_str(t),
                Chunk::Owned(t) => s.push_str(t),
                Chunk::Indent(n) => {
                    for _ in 0..*n {
                        s.push_str(&self.indent_unit);
                    }
                }
                Chunk::Pad(mut n) => {
                    const SPACES: &str =
                        "                                                                ";
                    while n > 0 {
                        let take = n.min(SPACES.len());
                        s.push_str(&SPACES[..take]);
                        n -= take;
                    }
                }
                Chunk::Newline => s.push('\n'),
                Chunk::Insertion(t) if include_insertions => s.push_str(t),
                Chunk::Insertion(_) => {}
            }
        }
        s
    }
}

fn char_count(s: &str) -> u32 {
    if s.is_ascii() {
        s.len() as u32
    } else {
        s.chars().count() as u32
    }
}

const ASSIGN_OPS: &[&str] = &[
    "=", "<=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "<<<=", ">>>=",
];

pub(crate) fn format_file<'a>(
    opts: &FormatOptions,
    parsed: &'a Parsed,
    tokens: &[Token<'a>],
    prep: &PrepData<'a>,
    a: &Analysis,
) -> (Option<String>, String) {
    let mut e = Emitter::new(opts, tokens.len() * 2 + 4);
    let n = tokens.len();

    if n == 0 {
        emit_trivia(&mut e, &prep.slices[0], 0, true, 0, Tail::Space, false);
    } else {
        let (mut cursor_tok, mut cursor_byte) = (0usize, 0usize);
        for &(start, end) in &a.module_spans {
            if start > cursor_tok {
                emit_range(
                    opts,
                    parsed,
                    tokens,
                    prep,
                    a,
                    &mut e,
                    cursor_tok..start,
                    cursor_byte,
                );
            }
            e.in_statement = false;
            let first_off = tokens[start].offset;
            let gap = &prep.slices[start];
            if gap.is_inline_blank() {
                e.ensure_fresh_line();
            } else if cursor_byte < first_off {
                let leading = e.out.is_empty();
                emit_trivia(&mut e, gap, 0, leading, 0, Tail::Space, false);
            }
            emit_module(opts, parsed, tokens, prep, a, &mut e, start, end, first_off);
            cursor_tok = end + 1;
            cursor_byte = tokens[end].end();
        }
        if cursor_tok < n {
            emit_range(
                opts,
                parsed,
                tokens,
                prep,
                a,
                &mut e,
                cursor_tok..n,
                cursor_byte,
            );
        }
        emit_trivia(&mut e, &prep.slices[n], 0, false, 0, Tail::Space, false);
    }

    while let Some(last) = e.out.last() {
        let blank = matches!(last, Chunk::Newline | Chunk::Indent(_) | Chunk::Pad(_))
            || last
                .as_str()
                .is_some_and(|s| s.bytes().all(|b| b == b' ' || b == b'\t'));
        if blank {
            e.out.pop();
        } else {
            break;
        }
    }
    e.out.push(Chunk::Newline);

    e.rows.align(&mut e.out, &e.indent_unit);
    let source_only = e.has_insertions.then(|| e.render(false));
    (source_only, e.render(true))
}

#[allow(clippy::too_many_arguments)]
fn emit_module<'a>(
    opts: &FormatOptions,
    parsed: &'a Parsed,
    tokens: &[Token<'a>],
    prep: &PrepData<'a>,
    a: &Analysis,
    e: &mut Emitter<'a>,
    start: usize,
    end: usize,
    leading_from: usize,
) {
    let is_dir = |s: &[Token<'_>], name: &str| {
        s.len() == 3 && s[0].text == "`" && s[1].text == "default_nettype" && s[2].text == name
    };
    e.in_statement = false;
    let prepend =
        opts.wrap_default_nettype && !(start >= 3 && is_dir(&tokens[start - 3..start], "none"));
    let append = opts.wrap_default_nettype && !(end >= 2 && is_dir(&tokens[end - 2..=end], "wire"));
    if prepend {
        e.push_insertion("`default_nettype none");
        e.push_hardline();
        e.push_indent_for_new_line();
    }
    emit_range(
        opts,
        parsed,
        tokens,
        prep,
        a,
        e,
        start..end + 1,
        leading_from,
    );
    if append {
        e.push_hardline();
        e.push_indent_for_new_line();
        e.push_insertion("`default_nettype wire");
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn emit_range<'a>(
    opts: &FormatOptions,
    parsed: &'a Parsed,
    tokens: &[Token<'a>],
    prep: &PrepData<'a>,
    a: &Analysis,
    e: &mut Emitter<'a>,
    range: Range<usize>,
    leading_from: usize,
) {
    let toks = &tokens[range.clone()];
    if toks.is_empty() {
        return;
    }
    let mut cursor = leading_from;
    let mut previous: Option<usize> = None;
    let (mut wrap_depth, mut bracket_depth, mut token_depth) = (0u32, 0u32, 0u32);
    let (mut prev_scope_depth, mut label_pending) = (0u32, 0u8);
    let (mut in_stmt_around_dir, mut assign_just_seen) = (false, false);
    let mut stmt_stack: Vec<bool> = Vec::new();
    let mut ternary_anchor: HashMap<usize, (u32, usize)> = HashMap::new();
    let (mut pending_chain, mut last_assign) = (None, None);

    for (local_i, t) in toks.iter().enumerate() {
        let gi = range.start + local_i;
        if prep.macro_calls.skip_tok.contains(&gi) {
            continue;
        }
        let f = a.flags[gi];
        let tok_begin = prep.extents[gi].pp.start;
        let between = &parsed.text[cursor..tok_begin];

        if is_closer(t.text) && (f & F_WRAP_CLOSE) == 0 {
            token_depth = token_depth.saturating_sub(1);
        }
        if (f & F_WRAP_CLOSE) != 0 {
            wrap_depth = wrap_depth.saturating_sub(1);
        }

        let curr_depth = a.cst_depth[gi] + token_depth + wrap_depth + prep.chain_depth[gi];
        e.depth = curr_depth;
        let scope_depth = curr_depth - prep.chain_depth[gi];
        let comment_depth = if (f & F_CLOSES_BODY) != 0 || is_closer(t.text) {
            scope_depth + 1
        } else if t.text == "else" {
            prev_scope_depth.clamp(scope_depth, scope_depth + 1)
        } else {
            scope_depth
        };

        if (f & F_DIR_RESUME) != 0 {
            e.in_statement = in_stmt_around_dir;
        }
        if (f & F_DIR_START) != 0 {
            in_stmt_around_dir = e.in_statement;
            e.in_statement = false;
        }

        let lb = a.line_breaks[gi];
        if (f & (F_STMT_RESET | F_STMT_BOUNDARY)) != 0 || lb.is_required() {
            e.in_statement = false;
        }

        let slice = &prep.slices[gi];
        let opens_file = gi == 0 && e.out.is_empty();
        let gap_has_bytes =
            cursor < tok_begin || opens_file || (previous.is_some() && slice.has_visible_segment());
        let drops_blank = lb == LineBreak::GroupEdge && !slice.has_visible_segment();
        let follows_source = gap_has_bytes && !slice.is_inline_blank() && !drops_blank;
        let col_gap = a.column_gaps[gi];
        let saved_stmt = e.in_statement;
        let opens_list = |i: usize| {
            (a.flags[i] & (F_WRAP_OPEN | F_INSTANCE_PAREN | F_PORT_PAREN | F_PARAM_LIST_PAREN)) != 0
        };
        if opens_list(gi)
            || (f & F_INSTANCE_PARAM_POUND) != 0
            || (t.text == "#" && gi + 1 < tokens.len() && opens_list(gi + 1))
        {
            e.in_statement = false;
        }

        if lb.is_required() && !follows_source {
            e.ensure_fresh_line();
            e.push_indent_for_new_line();
        } else if follows_source && lb != LineBreak::Forbidden {
            let tail = match t.text {
                _ if lb == LineBreak::ItemStart && slice.starts_line() => Tail::Space,
                _ if lb.is_required() => Tail::Break,
                ";" | "," | ")" => Tail::Attach,
                _ => Tail::Space,
            };
            let head_att = previous.is_some_and(|p| is_opener(tokens[p].text));
            emit_trivia(
                e,
                slice,
                comment_depth,
                opens_file,
                curr_depth,
                tail,
                head_att,
            );
        } else if col_gap.is_none() {
            let gap = match previous {
                Some(p) => gap_between(tokens, prep, a, p, gi),
                None => Gap::spaced(!between.is_empty()),
            };
            if gap == Gap::Space {
                e.push_str(" ");
            }
        }
        if let Some(w) = col_gap {
            e.push_pad(w);
        }
        e.in_statement = saved_stmt;

        if matches!(opts.begin_style, BeginStyle::Allman)
            && t.text == "begin"
            && !between.contains('\n')
            && previous.is_some()
        {
            if let Some(Chunk::Str(" ")) = e.out.last() {
                e.out.pop();
                e.col = e.col.saturating_sub(1);
            }
            e.push_hardline();
            e.push_indent_levels(e.depth);
        }

        if let Some(col) = a.columns[gi] {
            e.push_cell(
                col,
                SourcePlace::of(&parsed.original, prep.extents[gi].orig.start),
            );
        }
        if assign_just_seen {
            last_assign = (!between.contains('\n')).then_some((e.col, e.rows.current_line()));
            assign_just_seen = false;
        }
        if t.text == "?" {
            if let Some(&(cid, 0)) = a.ternary.questions.get(&gi) {
                if let Some(anc) = last_assign {
                    ternary_anchor.insert(cid, anc);
                }
            }
        }
        if let Some(cid) = pending_chain.take() {
            if let Some(&(col, line)) = ternary_anchor.get(&cid) {
                if col > e.col {
                    e.push_pad((col - e.col) as usize);
                    e.rows.follow(e.out.len(), line);
                    e.out.push(Chunk::Pad(0));
                }
            }
        }

        let in_row = (f & F_IN_ROW) != 0;
        if let Some(run) = prep.macro_calls.run_at_start.get(&gi) {
            e.push_str(run.call_text);
            cursor = run.expansion.end;
            previous = Some(gi);
            prev_scope_depth = scope_depth;
            e.in_statement = if bracket_depth > 0 {
                in_row
            } else {
                (a.flags[run.last_token] & F_STMT_RESET) == 0
            };
            continue;
        }

        e.push_str(t.text);

        if t.text == ":" {
            if let Some(&cid) = a.ternary.colons.get(&gi) {
                pending_chain = Some(cid);
            }
        }
        if bracket_depth == 0 && ASSIGN_OPS.contains(&t.text) {
            assign_just_seen = true;
        }
        if t.text == ";" {
            last_assign = None;
            assign_just_seen = false;
        }
        if is_opener(t.text) && (f & F_WRAP_OPEN) == 0 {
            token_depth += 1;
        }
        cursor = t.end();
        previous = Some(gi);
        prev_scope_depth = scope_depth;
        if (f & F_WRAP_OPEN) != 0 {
            wrap_depth += 1;
        }

        if is_opener(t.text) {
            e.line_nesting += 1;
            stmt_stack.push(e.in_statement || (in_row && t.text != "(*"));
            bracket_depth += 1;
            e.in_statement = false;
            label_pending = 0;
        } else if is_closer(t.text) {
            e.line_nesting -= 1;
            bracket_depth = bracket_depth.saturating_sub(1);
            if let Some(saved) = stmt_stack.pop() {
                e.in_statement = saved;
            }
            label_pending = 0;
        } else if bracket_depth > 0 {
            e.in_statement = in_row;
            label_pending = 0;
        } else {
            let suppress = match (label_pending, t.text) {
                (2, ":") => {
                    label_pending = 1;
                    true
                }
                (1, _) => {
                    label_pending = 0;
                    true
                }
                _ => {
                    label_pending = 0;
                    false
                }
            };
            let resets = (f & F_STMT_RESET) != 0;
            e.in_statement = !(suppress || resets);
            if resets && t.text != ";" {
                label_pending = 2;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tail {
    Break,
    Space,
    Attach,
}

#[allow(clippy::too_many_lines)]
fn emit_trivia<'a>(
    e: &mut Emitter<'a>,
    slice: &TriviaSlice<'a>,
    body_depth: u32,
    is_leading: bool,
    tail_depth: u32,
    tail: Tail,
    head_attaches: bool,
) {
    if slice.segments.is_empty() {
        if slice.pp_newline_count == 0 {
            if !is_leading && e.col != 0 {
                e.push_str(" ");
            }
        } else {
            for _ in 0..slice.pp_newline_count.min(2) {
                e.push_hardline();
            }
            let saved = e.depth;
            e.depth = tail_depth;
            e.push_indent_for_new_line();
            e.depth = saved;
        }
        return;
    }

    let saved = (e.depth, e.in_statement);
    e.in_statement = false;
    let mut last_inline = false;

    for (idx, seg) in slice.segments.iter().enumerate() {
        let is_first = idx == 0;
        let place_fresh = |e: &mut Emitter<'a>, depth: u32| {
            if !(is_first && is_leading && e.out.is_empty()) {
                e.ensure_fresh_line();
            }
            if depth > 0 {
                e.depth = depth;
                e.push_indent_for_new_line();
            }
        };
        match seg.kind {
            SegKind::Blank => {
                e.ensure_fresh_line();
                e.push_hardline();
                last_inline = false;
            }
            SegKind::IfdefKeyword(pos) => {
                let base = body_depth + seg.chain_extra;
                let d = match pos {
                    ChainPosition::Opens => {
                        e.open_chains.push(base);
                        base
                    }
                    ChainPosition::Continues => e.open_chains.last().copied().unwrap_or(base),
                    ChainPosition::Closes => e.open_chains.pop().unwrap_or(base),
                };
                if seg.nl_before {
                    place_fresh(e, d);
                } else if !(is_first && head_attaches) {
                    e.push_str(" ");
                }
                e.push_multiline(seg.text.clone());
                last_inline = !seg.nl_after;
            }
            SegKind::SkippedBody if seg.nl_before => {
                let d = e
                    .open_chains
                    .last()
                    .map_or(body_depth + seg.chain_extra, |kw| kw + 1);
                place_fresh(e, 0);
                if let Cow::Borrowed(text) = seg.text {
                    push_skipped_body(e, text, d);
                }
                last_inline = false;
            }
            SegKind::SkippedBody => {
                e.push_str(" ");
                e.push_multiline(seg.text.clone());
                last_inline = !seg.nl_after;
            }
            SegKind::DirectiveLine => {
                place_fresh(e, body_depth + seg.chain_extra);
                e.push_multiline(seg.text.clone());
                last_inline = false;
            }
            SegKind::LineComment(source) => {
                if seg.nl_before {
                    place_fresh(e, body_depth + seg.chain_extra);
                } else {
                    if !is_leading || e.col != 0 {
                        e.push_str(" ");
                    }
                    e.push_cell(Column::Comment, source);
                }
                e.push_multiline(seg.text.clone());
                last_inline = !seg.nl_after;
            }
            SegKind::BlockComment | SegKind::EmptyMacroCall => {
                if seg.nl_before {
                    place_fresh(e, body_depth + seg.chain_extra);
                } else if !is_leading || e.col != 0 {
                    e.push_str(" ");
                }
                e.push_multiline(seg.text.clone());
                last_inline = !seg.nl_after;
            }
        }
    }

    (e.depth, e.in_statement) = saved;
    if last_inline && tail != Tail::Break {
        if !(slice.ends_complete() && tail == Tail::Attach) {
            e.push_str(" ");
        }
    } else {
        e.ensure_fresh_line();
        e.depth = tail_depth;
        e.push_indent_for_new_line();
        e.depth = saved.0;
    }
}

fn push_skipped_body<'a>(e: &mut Emitter<'a>, text: &'a str, base_depth: u32) {
    let tab_w = usize::from(e.indent_width.max(1));
    let lead_cols = |line: &str| {
        line.bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .fold(0, |c, b| c + if b == b'\t' { tab_w } else { 1 })
    };
    let common = text
        .split('\n')
        .filter(|l| !l.is_empty() && !l.bytes().all(|b| b == b' ' || b == b'\t'))
        .map(lead_cols)
        .min()
        .unwrap_or(0);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            e.push_hardline();
        }
        if line.is_empty() {
            continue;
        }
        let lead = line
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .count();
        let rel = lead_cols(line).saturating_sub(common);
        e.push_indent_levels(base_depth + (rel / tab_w) as u32);
        e.push_pad(rel % tab_w);
        e.push_str(&line[lead..]);
    }
}
