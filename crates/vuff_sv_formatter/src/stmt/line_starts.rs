//! Tokens that open a statement, a declaration or another body item, and
//! keywords that close a body after its last item. Each of them starts a
//! line. The body of a construct without `begin` is not marked: its line
//! break stays with the author.

use vuff_sv_ast::{NodeEvent, RefNode, SyntaxTree, Token};

use crate::extent::{first_offset, header_imports, last_offset};

pub(crate) fn line_start_mask(
    tree: &SyntaxTree,
    tokens: &[Token<'_>],
    closes_indented_body: &[bool],
) -> Vec<bool> {
    let mut mask = LineStarts {
        tokens,
        closes_indented_body,
        starts: vec![false; tokens.len()],
    };
    for event in tree.into_iter().event() {
        if let NodeEvent::Enter(node) = event {
            mask.mark_items(node);
        }
    }
    mask.break_before_else();
    mask.starts
}

struct LineStarts<'a> {
    tokens: &'a [Token<'a>],
    closes_indented_body: &'a [bool],
    starts: Vec<bool>,
}

impl LineStarts<'_> {
    fn mark_items(&mut self, node: RefNode<'_>) {
        match node {
            RefNode::SeqBlock(block) => {
                self.mark_each(&block.nodes.2);
                self.mark_each(&block.nodes.3);
            }
            RefNode::ParBlock(block) => {
                self.mark_each(&block.nodes.2);
                self.mark_each(&block.nodes.3);
            }
            RefNode::GenerateBlockMultiple(block) => self.mark_each(&block.nodes.3),
            RefNode::GenerateRegion(region) => self.mark_each(&region.nodes.1),
            RefNode::FunctionBodyDeclarationWithoutPort(body) => {
                self.mark_each(&body.nodes.4);
                self.mark_each(&body.nodes.5);
            }
            RefNode::FunctionBodyDeclarationWithPort(body) => {
                self.mark_each(&body.nodes.5);
                self.mark_each(&body.nodes.6);
            }
            RefNode::TaskBodyDeclarationWithoutPort(body) => {
                self.mark_each(&body.nodes.3);
                self.mark_each(&body.nodes.4);
            }
            RefNode::TaskBodyDeclarationWithPort(body) => {
                self.mark_each(&body.nodes.4);
                self.mark_each(&body.nodes.5);
            }
            RefNode::ClassConstructorDeclaration(body) => {
                self.mark_each(&body.nodes.5);
                if let Some((super_keyword, ..)) = &body.nodes.6 {
                    self.mark(super_keyword);
                }
                self.mark_each(&body.nodes.7);
            }
            RefNode::PropertyDeclaration(property) => {
                self.mark_each(&property.nodes.4);
                self.mark(&property.nodes.5);
            }
            RefNode::SequenceDeclaration(sequence) => {
                self.mark_each(&sequence.nodes.4);
                self.mark(&sequence.nodes.5);
            }
            RefNode::PackageDeclaration(package) => {
                for (attributes, item) in &package.nodes.6 {
                    let first = attributes
                        .first()
                        .map_or_else(|| first_offset(item), first_offset);
                    self.mark_between(first, last_offset(item));
                }
            }
            RefNode::SequentialBody(body) => self.mark(&body.nodes.1),
            node if is_body_item(&node) => self.mark(node),
            node => self.mark_each(header_imports(&node).get(1..).unwrap_or_default()),
        }
    }

    fn mark_each<'n, T>(&mut self, items: &'n [T])
    where
        &'n T: IntoIterator<Item = RefNode<'n>>,
    {
        for item in items {
            self.mark(item);
        }
    }

    fn mark<'n>(&mut self, item: impl IntoIterator<Item = RefNode<'n>> + Clone) {
        self.mark_between(first_offset(item.clone()), last_offset(item));
    }

    fn mark_between(&mut self, first: Option<usize>, last: Option<usize>) {
        let (Some(first), Some(last)) = (first, last) else {
            return;
        };
        if let Some(index) = self.token_at(first) {
            self.starts[index] = self.tokens[index].text != ";";
        }
        let mut after = self.tokens.partition_point(|t| t.offset <= last);
        if self.tokens.get(after).is_some_and(|t| t.text == ";") {
            after += 1;
        }
        if self.closes_indented_body.get(after) == Some(&true) {
            self.starts[after] = true;
        }
    }

    fn token_at(&self, offset: usize) -> Option<usize> {
        self.tokens.binary_search_by_key(&offset, |t| t.offset).ok()
    }

    fn break_before_else(&mut self) {
        for keyword in 1..self.tokens.len() {
            if self.tokens[keyword].text == "else" && self.tokens[keyword - 1].text == ";" {
                self.starts[keyword] = true;
            }
        }
    }
}

fn is_body_item(node: &RefNode<'_>) -> bool {
    matches!(
        node,
        RefNode::Description(_)
            | RefNode::TimeunitsDeclaration(_)
            | RefNode::ModuleItem(_)
            | RefNode::NonPortModuleItem(_)
            | RefNode::InterfaceItem(_)
            | RefNode::NonPortInterfaceItem(_)
            | RefNode::ProgramItem(_)
            | RefNode::NonPortProgramItem(_)
            | RefNode::ClassItem(_)
            | RefNode::InterfaceClassItem(_)
            | RefNode::StructUnionMember(_)
            | RefNode::ConstraintBlockItem(_)
            | RefNode::CoverageSpecOrOption(_)
            | RefNode::BinsOrOptions(_)
            | RefNode::CrossBodyItem(_)
            | RefNode::ClockingItem(_)
            | RefNode::SpecifyItem(_)
            | RefNode::CaseItemNondefault(_)
            | RefNode::CaseItemDefault(_)
            | RefNode::CasePatternItemNondefault(_)
            | RefNode::CaseInsideItemNondefault(_)
            | RefNode::RandcaseItem(_)
            | RefNode::Production(_)
            | RefNode::UdpPortDeclaration(_)
            | RefNode::UdpBody(_)
            | RefNode::CombinationalEntry(_)
            | RefNode::SequentialEntry(_)
            | RefNode::DesignStatement(_)
            | RefNode::ConfigRuleStatement(_)
            | RefNode::CaseGenerateItemNondefault(_)
            | RefNode::CaseGenerateItemDefault(_)
    )
}
