//! First and last token of each outermost module declaration.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};

#[derive(Default)]
pub(crate) struct ModuleSpans {
    depth: u32,
    pub(crate) spans: Vec<(usize, usize)>,
}

impl Rule for ModuleSpans {
    fn enter(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        let is_module = is_module(node);
        self.depth += u32::from(is_module);
        Leave::when(is_module)
    }

    fn leave(&mut self, _: &mut Walk<'_>, _: &RefNode<'_>, span: Range<usize>) {
        self.depth -= 1;
        if self.depth == 0 && !span.is_empty() {
            self.spans.push((span.start, span.end - 1));
        }
    }
}

fn is_module(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::ModuleDeclarationAnsi(_) | RefNode::ModuleDeclarationNonansi(_)
    )
}
