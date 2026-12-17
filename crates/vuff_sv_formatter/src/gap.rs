//! Horizontal space between two tokens that share a line. The emitter
//! and the port column measurement both read it from here.

use std::ops::RangeInclusive;

use crate::context::FormatCtx;
use crate::punctuation::Role;
use crate::tokens::spacing::{
    force_space_between, is_escaped_identifier, no_space_between, SpacingToken,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gap {
    None,
    Space,
}

impl Gap {
    pub(crate) const fn spaced(is_spaced: bool) -> Self {
        if is_spaced {
            Self::Space
        } else {
            Self::None
        }
    }

    const fn width(self) -> usize {
        match self {
            Self::None => 0,
            Self::Space => 1,
        }
    }
}

impl<'a> FormatCtx<'a> {
    pub(crate) fn text(&self, i: usize) -> &'a str {
        self.masks
            .macro_calls
            .run_at_start
            .get(&i)
            .map_or(self.tokens[i].text, |run| run.call_text.as_str())
    }

    pub(crate) fn emitted_tokens(
        &self,
        first: usize,
        last: usize,
    ) -> impl Iterator<Item = usize> + '_ {
        let range: RangeInclusive<usize> = first..=last;
        range.filter(|i| !self.masks.macro_calls.skip_tok.contains(i))
    }

    pub(crate) fn inline_width(&self, first: usize, last: usize) -> usize {
        let mut width = 0;
        let mut previous = None;
        for i in self.emitted_tokens(first, last) {
            width += previous.map_or(0, |p| self.gap_between(p, i).width());
            width += self.text(i).chars().count();
            previous = Some(i);
        }
        width
    }

    pub(crate) fn gap_between(&self, previous: usize, current: usize) -> Gap {
        let masks = self.masks;
        let previous_is_macro = masks.macro_calls.run_at_start.contains_key(&previous);
        let follows = |mask: &[bool]| !previous_is_macro && mask[previous];
        let (before, after) = (self.spacing_token(previous), self.spacing_token(current));

        let is_stream_direction = |text: &str| matches!(text, "<<" | ">>");
        let beside_stream_direction = masks.in_streaming[current]
            && (is_stream_direction(self.tokens[current].text) || is_stream_direction(before.text));
        let is_tight = beside_stream_direction
            || masks.punctuation.roles[current] == Role::ScopePound
            || masks.call_paren[current]
            || masks.select_bracket[current]
            || masks.parameter_list_paren[current]
            || masks.concat_close[current]
            || masks.concat_before_open[current]
            || follows(&masks.concat_open)
            || follows(&masks.apostrophe_brace)
            || follows(&masks.param_pound);
        let is_spaced = masks.param_pound[current]
            || masks.port_paren[current]
            || masks.instance_paren[current]
            || masks.control_paren[current]
            || masks.punctuation.roles[current] == Role::ConditionalOperator
            || (!previous_is_macro
                && masks.punctuation.roles[previous] == Role::ConditionalOperator);

        let in_directive =
            masks.directive_lines.contains[previous] && masks.directive_lines.contains[current];
        if in_directive {
            Gap::spaced(!self.touches(previous, current))
        } else if is_escaped_identifier(before.text) {
            Gap::Space
        } else if is_tight {
            Gap::None
        } else if is_spaced {
            Gap::Space
        } else if let Some(gap) = self.punctuation_gap(previous, current) {
            gap
        } else if force_space_between(before, after) {
            Gap::Space
        } else if no_space_between(before, after) || self.touches(previous, current) {
            Gap::None
        } else {
            Gap::Space
        }
    }

    fn spacing_token(&self, i: usize) -> SpacingToken<'a> {
        SpacingToken {
            text: self.text(i),
            is_prefix_operator: self.masks.prefix_operator[i]
                || self.masks.punctuation.roles[i] == Role::RepetitionOperator,
        }
    }

    fn touches(&self, previous: usize, current: usize) -> bool {
        self.extents[previous].preprocessed.end == self.extents[current].preprocessed.begin
    }
}
