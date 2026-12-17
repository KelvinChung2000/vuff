//! Pair each run of macro-expanded tokens with its call site, so the
//! formatter re-emits `` `my_macro(args) `` instead of the expansion.

use std::collections::{HashMap, HashSet};

use vuff_sv_ast::{DirectiveKind, DirectiveSpan, Parsed, PpRange, Token};

#[derive(Debug)]
pub(crate) struct MacroRun {
    pub(crate) expansion: PpRange,
    pub(crate) last_token: usize,
    pub(crate) call_site: PpRange,
    pub(crate) call_text: String,
}

#[derive(Debug, Default)]
pub(crate) struct MacroCallInfo {
    pub(crate) run_at_start: HashMap<usize, MacroRun>,
    pub(crate) skip_tok: HashSet<usize>,
}

pub(crate) fn build_macro_calls(parsed: &Parsed, tokens: &[Token<'_>]) -> MacroCallInfo {
    let mut info = MacroCallInfo::default();
    for directive in parsed.tree.directives() {
        let (Some(call_site), Some(expansion)) = (call_site(parsed, directive), directive.pp_range)
        else {
            continue;
        };
        let first = tokens.partition_point(|t| t.offset < expansion.begin);
        let end = tokens.partition_point(|t| t.offset < expansion.end);
        if first == end {
            continue;
        }
        info.skip_tok.extend(first + 1..end);
        info.run_at_start.insert(
            first,
            MacroRun {
                expansion,
                last_token: end - 1,
                call_site,
                call_text: parsed.original[call_site.begin..call_site.end].to_owned(),
            },
        );
    }
    info
}

pub(crate) fn call_site(parsed: &Parsed, directive: &DirectiveSpan) -> Option<PpRange> {
    if directive.original_path != parsed.original_path {
        return None;
    }
    let range = directive.original_range;
    let begin = match directive.kind {
        DirectiveKind::MacroUsage => range.begin,
        DirectiveKind::PositionMacro => range.begin - "`".len(),
        _ => return None,
    };
    let text = parsed.original[begin..range.end].trim_end();
    Some(PpRange {
        begin,
        end: begin + text.len(),
    })
}
