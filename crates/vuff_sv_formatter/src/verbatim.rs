//! The emitter. Writes a range of tokens in source order and places the
//! whitespace, comments and directives between them from the masks in
//! [`FormatCtx`]. `leading_from` is the byte in `ctx.source` at which the
//! gap before the first token starts.

use std::collections::HashMap;
use std::ops::Range;

use vuff_formatter::FormatElement;

use crate::align::SourcePlace;
use crate::context::{FormatCtx, Formatter};
use crate::gap::Gap;
use crate::list::line_breaks::LineBreak;
use crate::stmt::seq_block::wants_allman_break;
use crate::tokens::delimiters::{is_closer, is_opener};
use crate::tokens::trivia::{emit_trivia_slice, ensure_fresh_line, SliceLayout, Tail};

/// Where the right-hand side of an assignment starts.
#[derive(Debug, Clone, Copy)]
struct ChainAnchor {
    column: u32,
    line: usize,
}

// This function is intentionally long: it's the transitional engine
// covering every CST shape that doesn't yet have a dedicated rule. Each
// future rule migration deletes a branch. Allowed while that migration
// is still ongoing — see `docs/spec-tracker.md`.
#[allow(clippy::too_many_lines)]
pub(crate) fn format_token_range(
    ctx: &FormatCtx<'_>,
    f: &mut Formatter,
    range: Range<usize>,
    leading_from: usize,
) {
    let toks = &ctx.tokens[range.clone()];
    if toks.is_empty() {
        return;
    }
    let src = ctx.source;
    let opts = ctx.opts;

    let m = ctx.masks;
    // Per-chain anchor column for multi-line ternary continuation
    // alignment. The chain start column is captured when we hit the
    // chain's first `?` and equals the column right after the most
    // recent assignment operator on the same source line (`=`, `<=`,
    // …). Continuation lines after each chain `:` pad to this column.
    let mut ternary_start_col: HashMap<usize, ChainAnchor> = HashMap::new();
    // Maps chain_id of a chain `:` we just emitted; the next token
    // pads to that chain's start column.
    let mut pending_chain_continuation: Option<usize> = None;
    // Column right after the most recent same-line `=` / `<=` / op-equals
    // we emitted at top level (bracket_depth == 0). Cleared on `;` and
    // when an assignment-operator gap contains a newline.
    let mut last_assign_anchor_col: Option<ChainAnchor> = None;
    // Flag set in the iteration that emitted an assignment operator;
    // the next iteration captures `f.col` after the inter-token gap.
    let mut assign_just_seen = false;

    let first_global_idx = range.start;
    let mut cursor: usize = leading_from;

    let mut previous: Option<usize> = None;
    let mut wrap_depth: u32 = 0;
    let mut stmt_stack: Vec<bool> = Vec::new();
    let mut bracket_depth: u32 = 0;
    // Token-level block depth: `begin`/`end`, `case`/`endcase`, `fork`/`join*`,
    // brackets. CST depth (from module items and implicit bodies) adds on
    // top of this.
    let mut token_depth: u32 = 0;
    // Block-label continuation: 2 = expect `:` after block keyword,
    // 1 = expect label identifier after `:`, 0 = not in a label.
    let mut label_pending: u8 = 0;
    let mut prev_scope_depth: u32 = 0;
    let mut in_statement_around_directive = false;

    for (local_i, t) in toks.iter().enumerate() {
        let global_i = first_global_idx + local_i;
        // Macro call-site preservation: a token whose origin lies in a
        // `\`define` body is part of an expansion. We skip the
        // subsequent tokens of the run; the run's first token is
        // emitted as the original source's macro call (e.g.
        // `\`assert(cond)`) instead of the expanded text.
        if m.macro_calls.skip_tok.contains(&global_i) {
            continue;
        }
        let token_begin = ctx.extents[global_i].preprocessed.begin;
        let between = &src[cursor..token_begin];

        // A closer dedents immediately so the token itself prints at the
        // outer depth (e.g., `end` sits at the begin's parent level).
        // Skip when this closer is owned by a newline-triggered wrap pair —
        // the dedent is then handled by `wrap_depth` instead, avoiding a
        // double pop.
        if is_closer(t.text) && !m.wrap.close[global_i] {
            token_depth = token_depth.saturating_sub(1);
        }
        // Generic wrap closer (`)`, `}`, `]` of a newline-bearing pair):
        // pop the wrap depth so the closer itself prints at outer level.
        if m.wrap.close[global_i] {
            wrap_depth = wrap_depth.saturating_sub(1);
        }

        // Pre-emit structural depth: CST-computed base + current token-level
        // block depth + any active newline-triggered wrap depth.
        let curr_depth = m.cst_depth[global_i] + token_depth + wrap_depth + m.chain_depth[global_i];
        f.depth = curr_depth;
        let scope_depth = curr_depth - m.chain_depth[global_i];
        let comment_depth = if m.closes_indented_body[global_i] || is_closer(t.text) {
            scope_depth + 1
        } else if t.text == "else" {
            prev_scope_depth.clamp(scope_depth, scope_depth + 1)
        } else {
            scope_depth
        };

        if m.directive_lines.resumes[global_i] {
            f.in_statement = in_statement_around_directive;
        }
        if m.directive_lines.starts[global_i] {
            in_statement_around_directive = f.in_statement;
            f.in_statement = false;
        }

        // Pre-emit: clear `in_statement` when either the upcoming token
        // is a statement terminator (`;`, `end`, `endcase`, …) or it's
        // the CST-declared first token of a new Statement / CaseItem.
        let line_break = m.list_layout.line_breaks[global_i];
        if m.is_stmt_reset[global_i] || m.is_stmt_boundary[global_i] || line_break.is_required() {
            f.in_statement = false;
        }

        let slice = &ctx.trivia.slices[global_i];
        let opens_file = global_i == 0 && f.out.is_empty();
        let hides_directive = previous.is_some() && slice.has_visible_segment();
        let gap_has_bytes = cursor < token_begin || opens_file || hides_directive;
        let drops_blank_line = line_break == LineBreak::GroupEdge && !slice.has_visible_segment();
        let follows_source = gap_has_bytes && !slice.is_inline_blank() && !drops_blank_line;
        let column_gap = ctx.column_gaps[global_i];
        let continues_statement = f.in_statement;
        let opens_list = |i: usize| {
            m.wrap.open[i] || m.instance_paren[i] || m.port_paren[i] || m.parameter_list_paren[i]
        };
        let starts_at_statement_depth = opens_list(global_i)
            || m.instance_param_pound[global_i]
            || (t.text == "#" && global_i + 1 < ctx.tokens.len() && opens_list(global_i + 1));
        if starts_at_statement_depth {
            f.in_statement = false;
        }

        if line_break.is_required() && !follows_source {
            ensure_fresh_line(f);
            f.push_indent_for_new_line();
        } else if follows_source && line_break != LineBreak::Forbidden {
            emit_trivia_slice(
                f,
                slice,
                comment_depth,
                SliceLayout {
                    is_leading: opens_file,
                    tail_depth: curr_depth,
                    tail: match t.text {
                        _ if line_break == LineBreak::ItemStart && slice.starts_line() => {
                            Tail::Space
                        }
                        _ if line_break.is_required() => Tail::Break,
                        ";" | "," | ")" => Tail::Attach,
                        _ => Tail::Space,
                    },
                    head_attaches: previous.is_some_and(|p| is_opener(ctx.tokens[p].text)),
                },
            );
        } else if column_gap.is_none() {
            let gap = match previous {
                Some(previous) => ctx.gap_between(previous, global_i),
                None if between.is_empty() => Gap::None,
                None => Gap::Space,
            };
            if gap == Gap::Space {
                f.push_static(" ");
            }
        }
        if let Some(width) = column_gap {
            f.push_text(" ".repeat(width));
        }

        f.in_statement = continues_statement;

        if wants_allman_break(opts, t.text, between, previous.is_some()) {
            if let Some(FormatElement::StaticText(" ")) = f.out.last() {
                f.out.pop();
                f.col = f.col.saturating_sub(1);
            }
            f.push_hardline();
            f.push_indent_structural();
        }

        if let Some(column) = m.columns[global_i] {
            let offset = ctx.extents[global_i].original.begin;
            f.push_cell(column, SourcePlace::of(ctx.original, offset));
        }

        // Post-`=` anchor capture: if the previous token was an
        // assignment operator and the gap to this token had no newline,
        // this token's emit column is the RHS-start column. Stash it
        // for the next chain's first `?` to use as its anchor.
        if assign_just_seen {
            last_assign_anchor_col = if between.contains('\n') {
                None
            } else {
                Some(ChainAnchor {
                    column: f.col,
                    line: f.current_line(),
                })
            };
            assign_just_seen = false;
        }

        // Multi-line ternary chain alignment.
        //
        // (1) When this token is the chain's leftmost `?`, snapshot the
        //     post-`=` anchor (if any) as the chain's start column.
        // (2) When a chain `:` was just emitted and the next token
        //     starts a new line, pad up to the chain's start column.
        if t.text == "?" {
            if let Some(&(chain_id, pos)) = m.ternary_chains.by_q_tok.get(&global_i) {
                if pos == 0 {
                    if let Some(c) = last_assign_anchor_col {
                        ternary_start_col.insert(chain_id, c);
                    }
                }
            }
        }
        if let Some(chain_id) = pending_chain_continuation.take() {
            if let Some(&start) = ternary_start_col.get(&chain_id) {
                if start.column > f.col {
                    let pad = (start.column - f.col) as usize;
                    f.push_text(" ".repeat(pad));
                    f.push_follower(start.line);
                }
            }
        }

        let continues_row = m.list_layout.in_row[global_i];

        // Macro run start: emit the original call-site text and jump
        // the cursor past the expansion. Subsequent tokens in the run
        // are filtered out at the top of this loop.
        if let Some(run) = m.macro_calls.run_at_start.get(&global_i) {
            f.push_text(run.call_text.clone());
            cursor = run.expansion.end;
            previous = Some(global_i);
            prev_scope_depth = scope_depth;
            f.in_statement = if bracket_depth > 0 {
                continues_row
            } else {
                !m.is_stmt_reset[run.last_token]
            };
            continue;
        }

        f.push_text(t.text.to_owned());

        // Mark chain colons so the next token can align as a
        // continuation if it starts on a new line.
        if t.text == ":" {
            if let Some(&chain_id) = m.ternary_chains.by_colon_tok.get(&global_i) {
                pending_chain_continuation = Some(chain_id);
            }
        }

        // Track top-level assignment operators so a multi-line ternary
        // chain on their RHS can anchor its continuation lines to the
        // column right after `= ` / `<= ` / etc.
        if bracket_depth == 0
            && matches!(
                t.text,
                "=" | "<="
                    | "+="
                    | "-="
                    | "*="
                    | "/="
                    | "%="
                    | "&="
                    | "|="
                    | "^="
                    | "<<="
                    | ">>="
                    | "<<<="
                    | ">>>="
            )
        {
            assign_just_seen = true;
        }
        if t.text == ";" {
            last_assign_anchor_col = None;
            assign_just_seen = false;
        }

        // Increment token_depth on openers — except when this opener is the
        // start of a newline-triggered wrap pair, since `wrap_depth` already
        // owns the indent contribution for that group.
        if is_opener(t.text) && !m.wrap.open[global_i] {
            token_depth += 1;
        }

        cursor = t.end();
        previous = Some(global_i);
        prev_scope_depth = scope_depth;
        if m.wrap.open[global_i] {
            wrap_depth += 1;
        }

        if is_opener(t.text) {
            f.nest(1);
            // `(*` is the attribute opener; it groups like a bracket for
            // the purpose of suppressing statement-continuation indent.
            stmt_stack.push(f.in_statement || (continues_row && t.text != "(*"));
            bracket_depth += 1;
            f.in_statement = false;
            label_pending = 0;
        } else if is_closer(t.text) {
            f.nest(-1);
            bracket_depth = bracket_depth.saturating_sub(1);
            if let Some(saved) = stmt_stack.pop() {
                f.in_statement = saved;
            }
            label_pending = 0;
        } else if bracket_depth > 0 {
            f.in_statement = continues_row;
            label_pending = 0;
        } else {
            // Consume block-label continuation (`: ident` after a block
            // keyword) without flipping `in_statement` back to true.
            let suppress_in_stmt = if label_pending == 2 && t.text == ":" {
                label_pending = 1;
                true
            } else if label_pending == 1 {
                label_pending = 0;
                true
            } else {
                label_pending = 0;
                false
            };
            f.in_statement = !(suppress_in_stmt || m.is_stmt_reset[global_i]);
            // Prime the label-pending countdown if the just-emitted token
            // is a block keyword that may take a trailing `: label`. The
            // mask flags both block openers AND `;`; `;` doesn't take a
            // label, so exclude it explicitly.
            if m.is_stmt_reset[global_i] && t.text != ";" {
                label_pending = 2;
            }
        }
    }
}
