//! Annex A.9.1 attribute instances `(* ... *)`, which keep the line breaks
//! around their content.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::list::line_breaks::LineBreak;

#[derive(Default)]
pub(crate) struct Attributes {
    depth: u32,
    multiline: Vec<Range<usize>>,
}

impl Rule for Attributes {
    fn enter(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        let is_attribute = matches!(node, RefNode::AttributeInstance(_));
        self.depth += u32::from(is_attribute);
        Leave::when(is_attribute)
    }

    fn leave(&mut self, w: &mut Walk<'_>, _: &RefNode<'_>, span: Range<usize>) {
        self.depth -= 1;
        if self.depth == 0 && w.source(&span).contains('\n') {
            self.multiline.push(span);
        }
    }
}

impl Attributes {
    pub(crate) fn line_breaks(&self, token_count: usize) -> Vec<LineBreak> {
        let mut breaks = vec![LineBreak::AsInSource; token_count];
        for span in &self.multiline {
            let last = span.end - 1;
            breaks[(span.start + 1).min(last)] = LineBreak::GroupEdge;
            breaks[last] = LineBreak::GroupEdge;
        }
        breaks
    }
}
