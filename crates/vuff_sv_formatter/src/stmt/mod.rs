//! Annex A.6 — behavioral statements. Each sub-module owns one statement
//! shape (seq_block, if_statement, case_statement, assignment, …).

pub(crate) mod boundaries;
pub(crate) mod control_paren;
pub(crate) mod line_starts;
pub(crate) mod reset_mask;
pub(crate) mod seq_block;

pub(crate) use boundaries::statement_boundary_mask;
pub(crate) use control_paren::control_header_paren_mask;
pub(crate) use line_starts::line_start_mask;
pub(crate) use reset_mask::statement_reset_masks;
