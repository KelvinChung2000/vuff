//! Tokens that can start a column in rows that the author aligned.

use vuff_sv_ast::{RefNode, Token};

use crate::align::Column;
use crate::analyze::{Leave, Rule, Walk};
use crate::flags::{F_DECL_NAME, F_PORT_PACKED};
use crate::punctuation::Role;
use crate::trivia::first_offset;

#[derive(Default)]
pub(crate) struct DeclaredNames;

impl Rule for DeclaredNames {
    fn enter(&mut self, w: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        let name = match node {
            RefNode::ListOfVariableDeclAssignments(l) => first_offset(*l),
            RefNode::ListOfNetDeclAssignments(l) => first_offset(*l),
            RefNode::ListOfParamAssignments(l) => first_offset(*l),
            RefNode::ListOfPortIdentifiers(l) => first_offset(*l),
            RefNode::ListOfVariableIdentifiers(l) => first_offset(*l),
            RefNode::ListOfVariablePortIdentifiers(l) => first_offset(*l),
            RefNode::ListOfTypeAssignments(l) => first_offset(*l),
            RefNode::ListOfTfVariableIdentifiers(l) => first_offset(*l),
            RefNode::TypeDeclarationDataType(d) => first_offset(&d.nodes.2),
            _ => return Leave::Skip,
        };
        w.set_flag(name, F_DECL_NAME);
        Leave::Skip
    }
}

pub(crate) fn build_columns(
    tokens: &[Token<'_>],
    flags: &[u32],
    roles: &[Role],
) -> Vec<Option<Column>> {
    const ASSIGN: &[&str] = &[
        "=", "<=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "<<<=", ">>>=",
    ];
    (0..tokens.len())
        .map(|i| {
            if (flags[i] & F_DECL_NAME) != 0 {
                return Some(Column::Name);
            }
            let prev = |b: usize| i.checked_sub(b).map(|p| tokens[p].text);
            if ASSIGN.contains(&tokens[i].text) {
                Some(Column::Assignment)
            } else if tokens[i].text == "(" && prev(2) == Some(".") {
                Some(Column::Connection)
            } else if tokens[i].text == "["
                && roles[i] == Role::PackedBracket
                && prev(1) != Some("]")
                && (flags[i] & F_PORT_PACKED) == 0
            {
                Some(Column::PackedRange)
            } else if prev(1) == Some(":")
                && roles[i - 1] == Role::Other
                && !prev(2).is_some_and(|t| matches!(t, "begin" | "fork" | "end"))
            {
                Some(Column::AfterLabel)
            } else {
                None
            }
        })
        .collect()
}
