//! Delimited lists: port, parameter and connection lists (Annex A.1.3,
//! A.4.1.1) and every other bracketed group that the source wrapped.
//! Each file provides a per-token mask that the emitter reads.

pub(crate) mod line_breaks;
pub(crate) mod openers;
pub(crate) mod port_columns;
pub(crate) mod wrap_mask;
