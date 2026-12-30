//! Binary editor model: document, validation, cursor and execution-line logic.
//! Nothing in this module depends on GPUI.

pub mod document;
pub mod snippets;
pub mod templates;

pub use document::{BinaryDocument, BinaryLine, EditorValidationError, LineStatus, ParsedLine};
