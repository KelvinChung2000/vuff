//! Masks for the token that opens each kind of list. One token per list
//! node is flagged, the first one spelled like the opener.

use vuff_sv_ast::{NodeEvent, RefNode, SyntaxTree, Token};
pub(crate) fn port_list_paren_mask(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<bool> {
    opener_mask(tree, tokens, "(", |node| {
        matches!(
            node,
            RefNode::ListOfPorts(_) | RefNode::ListOfPortDeclarations(_)
        )
    })
}
pub(crate) fn ansi_port_list_paren_mask(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<bool> {
    opener_mask(tree, tokens, "(", |node| {
        matches!(node, RefNode::ListOfPortDeclarations(_))
    })
}
pub(crate) fn parameter_port_list_paren_mask(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<bool> {
    opener_mask(tree, tokens, "(", |node| {
        matches!(node, RefNode::ParameterPortList(_))
    })
}
pub(crate) fn instance_paren_mask(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<bool> {
    opener_mask(tree, tokens, "(", |node| {
        matches!(node, RefNode::HierarchicalInstance(_))
    })
}
pub(crate) fn parameter_value_pound_mask(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<bool> {
    opener_mask(tree, tokens, "#", |node| {
        matches!(node, RefNode::ParameterValueAssignment(_))
    })
}
pub(crate) fn instance_parameter_pound_mask(tree: &SyntaxTree, tokens: &[Token<'_>]) -> Vec<bool> {
    opener_mask(tree, tokens, "#", |node| {
        matches!(
            node,
            RefNode::ModuleInstantiation(_)
                | RefNode::InterfaceInstantiation(_)
                | RefNode::ProgramInstantiation(_)
        )
    })
}

fn opener_mask(
    tree: &SyntaxTree,
    tokens: &[Token<'_>],
    opener: &str,
    is_list: impl Fn(&RefNode<'_>) -> bool,
) -> Vec<bool> {
    let mut mask = vec![false; tokens.len()];
    let mut list_depth: u32 = 0;
    let mut awaits_opener = false;

    for event in tree.into_iter().event() {
        match event {
            NodeEvent::Enter(ref node) if is_list(node) => {
                awaits_opener |= list_depth == 0;
                list_depth += 1;
            }
            NodeEvent::Leave(ref node) if is_list(node) => {
                list_depth -= 1;
                awaits_opener &= list_depth > 0;
            }
            NodeEvent::Enter(RefNode::Locate(loc)) if awaits_opener => {
                if let Ok(i) = tokens.binary_search_by_key(&loc.offset, |t| t.offset) {
                    if tokens[i].text == opener {
                        mask[i] = true;
                        awaits_opener = false;
                    }
                }
            }
            _ => {}
        }
    }
    mask
}
