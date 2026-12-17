//! Two pieces of formatter state, kept deliberately separate:
//!
//! * [`FormatCtx`] — immutable bundle every rule reads: options, the
//!   preprocessed source bytes, the flat token list, and the CST. Shared
//!   by every node rule; never mutated during emission.
//! * [`Formatter`] — mutable buffer + indent state that a rule writes into.
//!   Owns the IR output and the depth / statement-continuation machine.
//!
//! This split mirrors ruff's `FormatContext` + `Formatter` separation.

use std::borrow::Cow;
use std::collections::HashMap;

use vuff_config::{FormatOptions, IndentStyle};
use vuff_formatter::{FormatElement, PrintOptions};
use vuff_sv_ast::{Parsed, SyntaxTree, Token};

use crate::align::{column_cells, Column, Rows, SourcePlace};
use crate::attribute::spans::find_attribute_spans;
use crate::expr::{
    apostrophe_brace_mask, build_ternary_chains, call_open_paren_mask, concat_brace_masks,
    prefix_operator_mask, select_open_bracket_mask, streaming_concat_mask, MacroCallInfo,
    TernaryChainInfo,
};
use crate::extent::TokenExtent;
use crate::indent_map::{chain_depth_map, cst_depth_map, place_directive_lines, DirectiveLines};
use crate::list::line_breaks::{list_layout, ListLayout};
use crate::list::openers::{
    ansi_port_list_paren_mask, instance_parameter_pound_mask, instance_paren_mask,
    parameter_port_list_paren_mask, parameter_value_pound_mask, port_list_paren_mask,
};
use crate::list::port_columns::port_column_gaps;
use crate::list::wrap_mask::{wrap_delimiter_masks, WrapMasks};
use crate::punctuation::{classify_punctuation, Punctuation};
use crate::stmt::{
    control_header_paren_mask, line_start_mask, statement_boundary_mask, statement_reset_masks,
};
use crate::trivia::{ChainPosition, TriviaMap};

/// Reverse index from a token's preprocessed-source byte offset to its
/// position in the flat token list. The CST visitor surfaces every
/// token as a `Locate` event keyed by offset, and several mask builders
/// previously did a linear `tokens.iter().position(...)` per event —
/// quadratic on real files. This map lets each lookup be O(1).
pub(crate) type TokenIndex = HashMap<usize, usize>;

#[must_use]
pub(crate) fn build_token_index(tokens: &[Token<'_>]) -> TokenIndex {
    tokens
        .iter()
        .enumerate()
        .map(|(i, t)| (t.offset, i))
        .collect()
}

/// Cached CST-driven masks. Each field used to be rebuilt on every
/// `format_token_range` call; we now compute them once per file and
/// share via [`FormatCtx`]. The verbatim engine is the only consumer.
pub(crate) struct FormatCtxMasks {
    pub(crate) port_paren: Vec<bool>,
    pub(crate) instance_paren: Vec<bool>,
    pub(crate) param_pound: Vec<bool>,
    pub(crate) instance_param_pound: Vec<bool>,
    pub(crate) parameter_list_paren: Vec<bool>,
    pub(crate) punctuation: Punctuation,
    pub(crate) concat_open: Vec<bool>,
    pub(crate) concat_close: Vec<bool>,
    pub(crate) concat_before_open: Vec<bool>,
    pub(crate) apostrophe_brace: Vec<bool>,
    pub(crate) control_paren: Vec<bool>,
    pub(crate) select_bracket: Vec<bool>,
    pub(crate) call_paren: Vec<bool>,
    pub(crate) prefix_operator: Vec<bool>,
    pub(crate) in_streaming: Vec<bool>,
    pub(crate) is_stmt_boundary: Vec<bool>,
    pub(crate) is_stmt_reset: Vec<bool>,
    pub(crate) closes_indented_body: Vec<bool>,
    pub(crate) cst_depth: Vec<u32>,
    /// Per-token count of `\`ifdef` branch bodies that enclose the
    /// token's original-source position. Bumps active code one level
    /// per enclosing chain so the keyword sits at the chain's outer
    /// scope.
    pub(crate) chain_depth: Vec<u32>,
    pub(crate) directive_lines: DirectiveLines,
    pub(crate) wrap: WrapMasks,
    pub(crate) list_layout: ListLayout,
    pub(crate) columns: Vec<Option<Column>>,
    pub(crate) ternary_chains: TernaryChainInfo,
    pub(crate) macro_calls: MacroCallInfo,
}

impl FormatCtxMasks {
    pub(crate) fn build(
        parsed: &Parsed,
        tokens: &[Token<'_>],
        extents: &[TokenExtent],
        trivia: &TriviaMap,
        macro_calls: MacroCallInfo,
    ) -> Self {
        let tree = &parsed.tree;
        let source = &parsed.text;
        let original = &parsed.original;
        let attr_spans = find_attribute_spans(tree, source, tokens);
        let port_paren = port_list_paren_mask(tree, tokens);
        let instance_paren = instance_paren_mask(tree, tokens);
        let param_pound = parameter_value_pound_mask(tree, tokens);
        let instance_param_pound = instance_parameter_pound_mask(tree, tokens);
        let parameter_list_paren = parameter_port_list_paren_mask(tree, tokens);
        let punctuation = classify_punctuation(tree, tokens);
        let columns = column_cells(tree, tokens, &punctuation);
        let (concat_open, concat_close, concat_before_open) = concat_brace_masks(tree, tokens);
        let apostrophe_brace = apostrophe_brace_mask(tree, tokens);
        let control_paren = control_header_paren_mask(tree, tokens);
        let select_bracket = select_open_bracket_mask(tree, tokens);
        let call_paren = call_open_paren_mask(tree, tokens);
        let prefix_operator = prefix_operator_mask(tree, tokens);
        let in_streaming = streaming_concat_mask(tree, tokens);
        let is_stmt_boundary = statement_boundary_mask(tree, tokens);
        let (is_stmt_reset, closes_indented_body) = statement_reset_masks(tree, tokens);
        let mut cst_depth = cst_depth_map(tree, tokens, trivia);
        let chain_depth = chain_depth_map(parsed, extents);
        let directive_lines =
            place_directive_lines(parsed, tokens, &closes_indented_body, &mut cst_depth);
        let row_list_open: Vec<bool> = ansi_port_list_paren_mask(tree, tokens)
            .into_iter()
            .zip(&instance_paren)
            .zip(&parameter_list_paren)
            .map(|((ports, connections), parameters)| ports || *connections || *parameters)
            .collect();
        let starts_item = line_start_mask(tree, tokens, &closes_indented_body);
        let wrap = wrap_delimiter_masks(tokens, original, extents, trivia, &row_list_open);
        let list_layout = list_layout(
            tokens,
            trivia,
            &macro_calls,
            &attr_spans,
            &row_list_open,
            &starts_item,
            &wrap,
        );
        let ternary_chains = build_ternary_chains(tree, tokens, source);
        Self {
            port_paren,
            instance_paren,
            param_pound,
            instance_param_pound,
            parameter_list_paren,
            punctuation,
            concat_open,
            concat_close,
            concat_before_open,
            apostrophe_brace,
            control_paren,
            select_bracket,
            call_paren,
            prefix_operator,
            in_streaming,
            is_stmt_boundary,
            is_stmt_reset,
            closes_indented_body,
            cst_depth,
            chain_depth,
            directive_lines,
            wrap,
            list_layout,
            columns,
            ternary_chains,
            macro_calls,
        }
    }
}

/// Read-only state shared by every formatter rule.
pub(crate) struct FormatCtx<'a> {
    pub(crate) opts: &'a FormatOptions,
    pub(crate) source: &'a str,
    pub(crate) original: &'a str,
    pub(crate) tokens: &'a [Token<'a>],
    pub(crate) extents: &'a [TokenExtent],
    pub(crate) tree: &'a SyntaxTree,
    pub(crate) trivia: &'a TriviaMap,
    pub(crate) masks: &'a FormatCtxMasks,
    pub(crate) column_gaps: Vec<Option<usize>>,
}

impl<'a> FormatCtx<'a> {
    pub(crate) fn new(
        opts: &'a FormatOptions,
        parsed: &'a Parsed,
        tokens: &'a [Token<'a>],
        extents: &'a [TokenExtent],
        trivia: &'a TriviaMap,
        masks: &'a FormatCtxMasks,
    ) -> Self {
        let mut ctx = Self {
            opts,
            source: &parsed.text,
            original: &parsed.original,
            tokens,
            extents,
            tree: &parsed.tree,
            trivia,
            masks,
            column_gaps: Vec::new(),
        };
        ctx.column_gaps = port_column_gaps(&ctx);
        ctx
    }
}

/// Mutable emission state. Rules call `push_*` to write into `out`.
pub(crate) struct Formatter {
    pub(crate) indent_text: String,
    /// `[option].indent_width`. Stored alongside `indent_text` so
    /// helpers that re-grid space-indented source (e.g. skipped
    /// `\`ifdef` bodies) can convert source columns to indent levels.
    pub(crate) indent_width: u8,
    pub(crate) depth: u32,
    /// True while inside an un-terminated statement — bumps continuation
    /// indentation by one level until the terminator (`;`, `begin`, …).
    pub(crate) in_statement: bool,
    pub(crate) out: Vec<FormatElement>,
    pub(crate) open_chains: Vec<u32>,
    insertions: Vec<usize>,
    rows: Rows,
    /// Bracket nesting since the start of the line.
    line_nesting: i32,
    /// Best-effort tracker of the current visual column. Used by rules
    /// that need to align tokens (e.g. multi-line ternary `?`). Updated
    /// alongside every `push_*`. The pretty-printer in `vuff_formatter`
    /// is the source of truth for actual output, but our IR only uses
    /// `Text` / `StaticText` / `HardLine` so the tracker stays accurate.
    pub(crate) col: u32,
}

impl Formatter {
    pub(crate) fn new(opts: &FormatOptions, expected_capacity: usize) -> Self {
        Self {
            indent_text: indent_unit(opts),
            indent_width: opts.indent_width,
            depth: 0,
            in_statement: false,
            out: Vec::with_capacity(expected_capacity),
            open_chains: Vec::new(),
            insertions: Vec::new(),
            rows: Rows::default(),
            line_nesting: 0,
            col: 0,
        }
    }

    pub(crate) fn push_text(&mut self, s: impl Into<String>) {
        let s = s.into();
        self.col += u32::try_from(s.chars().count()).unwrap_or(u32::MAX);
        self.out.push(FormatElement::Text(Cow::Owned(s)));
    }

    pub(crate) fn chain_keyword_depth(&mut self, position: ChainPosition, depth: u32) -> u32 {
        match position {
            ChainPosition::Opens => {
                self.open_chains.push(depth);
                depth
            }
            ChainPosition::Continues => self.open_chains.last().copied().unwrap_or(depth),
            ChainPosition::Closes => self.open_chains.pop().unwrap_or(depth),
        }
    }

    pub(crate) fn push_insertion(&mut self, s: &'static str) {
        self.insertions.push(self.out.len());
        self.push_static(s);
    }

    pub(crate) fn without_insertions(&self) -> Cow<'_, [FormatElement]> {
        if self.insertions.is_empty() {
            return Cow::Borrowed(&self.out);
        }
        self.out
            .iter()
            .enumerate()
            .filter(|(i, _)| !self.insertions.contains(i))
            .map(|(_, element)| element.clone())
            .collect()
    }

    pub(crate) fn push_static(&mut self, s: &'static str) {
        self.col += u32::try_from(s.chars().count()).unwrap_or(u32::MAX);
        self.out.push(FormatElement::StaticText(s));
    }

    pub(crate) fn push_hardline(&mut self) {
        self.col = 0;
        self.out.push(FormatElement::HardLine);
        self.rows.start_line(self.out.len());
        self.line_nesting = 0;
    }

    /// Opens a cell that [`Formatter::align_columns`] can pad.
    pub(crate) fn push_cell(&mut self, column: Column, source: SourcePlace) {
        let is_new = self.line_nesting == 0
            && !self.rows.is_at_line_start(&self.out)
            && self
                .rows
                .add_cell(column, self.out.len(), self.col as usize, source);
        if is_new {
            self.push_static("");
        }
    }

    pub(crate) fn current_line(&self) -> usize {
        self.rows.current_line()
    }

    /// Padding that grows with the cells of `line`.
    pub(crate) fn push_follower(&mut self, line: usize) {
        self.rows.follow(self.out.len(), line);
        self.push_static("");
    }

    pub(crate) fn nest(&mut self, change: i32) {
        self.line_nesting += change;
    }

    pub(crate) fn align_columns(&mut self) {
        self.rows.align(&mut self.out);
    }

    pub(crate) fn push_indent_for_new_line(&mut self) {
        let effective = self.depth + u32::from(self.in_statement);
        self.push_indent_levels(effective);
    }

    /// Indent at the structural depth only — used for tokens that start a
    /// block (Allman `begin`, block-close keywords) so continuation-indent
    /// does not push them a level too deep.
    pub(crate) fn push_indent_structural(&mut self) {
        let d = self.depth;
        self.push_indent_levels(d);
    }

    pub(crate) fn push_indent_levels(&mut self, levels: u32) {
        if levels > 0 {
            let mut buf = String::with_capacity(self.indent_text.len() * levels as usize);
            for _ in 0..levels {
                buf.push_str(&self.indent_text);
            }
            self.push_text(buf);
        }
    }
}

pub(crate) fn indent_unit(opts: &FormatOptions) -> String {
    match opts.indent_style {
        IndentStyle::Tabs => "\t".to_owned(),
        IndentStyle::Spaces => " ".repeat(usize::from(opts.indent_width)),
    }
}

pub(crate) fn print_options_from(opts: &FormatOptions) -> PrintOptions {
    PrintOptions {
        line_width: opts.line_width,
        indent_width: opts.indent_width,
        use_tabs: matches!(opts.indent_style, IndentStyle::Tabs),
    }
}
