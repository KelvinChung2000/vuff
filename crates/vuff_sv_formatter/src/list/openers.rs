//! The delimiter that opens each port, parameter and connection list.

use std::ops::Range;

use vuff_sv_ast::RefNode;

use crate::analyze::{Leave, Rule, Walk};
use crate::flags::{
    F_ANSI_PORT_PAREN, F_INSTANCE_PARAM_POUND, F_INSTANCE_PAREN, F_PARAM_LIST_PAREN, F_PARAM_POUND,
    F_PORT_PAREN,
};

struct OpenerWatch {
    opener: &'static str,
    flags: u32,
    depth: u32,
    awaits: bool,
}

impl OpenerWatch {
    const fn new(opener: &'static str, flags: u32) -> Self {
        Self {
            opener,
            flags,
            depth: 0,
            awaits: false,
        }
    }
}

pub(crate) struct ListOpeners {
    watches: [OpenerWatch; 6],
}

impl Default for ListOpeners {
    fn default() -> Self {
        Self {
            watches: [
                OpenerWatch::new("(", F_PORT_PAREN),
                OpenerWatch::new("(", F_PORT_PAREN | F_ANSI_PORT_PAREN),
                OpenerWatch::new("(", F_PARAM_LIST_PAREN),
                OpenerWatch::new("(", F_INSTANCE_PAREN),
                OpenerWatch::new("#", F_PARAM_POUND),
                OpenerWatch::new("#", F_INSTANCE_PARAM_POUND),
            ],
        }
    }
}

impl ListOpeners {
    fn watch(&mut self, node: &RefNode<'_>) -> Option<&mut OpenerWatch> {
        let [ports, ansi_ports, parameters, connections, parameter_pound, instantiation_pound] =
            &mut self.watches;
        match node {
            RefNode::ListOfPorts(_) => Some(ports),
            RefNode::ListOfPortDeclarations(_) => Some(ansi_ports),
            RefNode::ParameterPortList(_) => Some(parameters),
            RefNode::HierarchicalInstance(_) => Some(connections),
            RefNode::ParameterValueAssignment(_) => Some(parameter_pound),
            RefNode::ModuleInstantiation(_)
            | RefNode::InterfaceInstantiation(_)
            | RefNode::ProgramInstantiation(_) => Some(instantiation_pound),
            _ => None,
        }
    }
}

impl Rule for ListOpeners {
    fn enter(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>) -> Leave {
        if let Some(watch) = self.watch(node) {
            watch.awaits |= watch.depth == 0;
            watch.depth += 1;
            return Leave::Call;
        }
        Leave::Skip
    }

    fn token(&mut self, w: &mut Walk<'_>, index: usize) {
        for watch in &mut self.watches {
            if watch.awaits && w.tokens[index].text == watch.opener {
                watch.awaits = false;
                w.flags[index] |= watch.flags;
            }
        }
    }

    fn leave(&mut self, _: &mut Walk<'_>, node: &RefNode<'_>, _: Range<usize>) {
        if let Some(watch) = self.watch(node) {
            watch.depth -= 1;
            watch.awaits &= watch.depth > 0;
        }
    }
}
