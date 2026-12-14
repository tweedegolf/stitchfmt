#![warn(clippy::missing_docs_in_private_items)]
#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

mod config;
mod format;
mod highlight;
mod html;
mod layout;
mod tags;

pub use askama_parser::Ast;
pub use config::*;
pub use highlight::{Highlight, HighlightKind, highlight};

use std::fmt;

/// A parsing or formatting failure located in the original template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// UTF-8 byte offset in the template.
    pub offset: usize,
    /// Diagnostic text without the input path or line prefix.
    pub message: String,
}

impl Error {
    /// Attach a message to a UTF-8 byte offset.
    fn new(offset: usize, message: impl Into<String>) -> Self {
        Self {
            offset,
            message: message.into(),
        }
    }

    /// One-based line and character column.
    pub fn location(&self, source: &str) -> (usize, usize) {
        let prefix = source.get(..self.offset).unwrap_or(source);
        (
            prefix.bytes().filter(|&b| b == b'\n').count() + 1,
            prefix.rsplit('\n').next().unwrap().chars().count() + 1,
        )
    }
}

impl fmt::Display for Error {
    /// Leave location formatting to the caller, which knows the file path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Error {}

/// Parse with Askama's default delimiters.
pub fn parse(source: &str) -> Result<Ast<'_>, Error> {
    Ast::from_str(source, None, &Default::default()).map_err(|e| {
        Error::new(
            e.offset,
            e.message.unwrap_or("invalid Askama syntax".into()),
        )
    })
}

/// Check template syntax without formatting or resolving external templates.
pub fn validate(source: &str) -> Result<(), Error> {
    parse(source).map(drop)
}

/// Format HTML and Askama using the default [FormatOptions].
pub fn format(source: &str) -> Result<String, Error> {
    format_with_options(source, &FormatOptions::default())
}

/// Format Askama tags only, preserving literal template output.
pub fn format_askama(source: &str, options: &FormatOptions) -> Result<String, Error> {
    format::format_tags(source, options, false)
}

/// Format both HTML and Askama with the supplied options.
pub fn format_with_options(source: &str, options: &FormatOptions) -> Result<String, Error> {
    let formatted = format::format_tags(source, options, true)?;
    layout::layout(&formatted, options)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Positions count characters, even after multibyte input and CRLF.
    #[test]
    fn diagnostic_positions() {
        let src = "α\r\n😊x";
        for (byte, expected) in [
            (0, (1, 1)),
            (2, (1, 2)),
            (4, (2, 1)),
            (8, (2, 2)),
            (9, (2, 3)),
        ] {
            assert_eq!(Error::new(byte, "here").location(src), expected);
        }
    }

    /// The public AST exposes the borrowed template's top-level nodes.
    #[test]
    fn parse_returns_askama_nodes() {
        let ast = parse("Hello {{ name }}").unwrap();
        assert_eq!(ast.nodes().len(), 2);
        assert!(matches!(&*ast.nodes()[1], askama_parser::Node::Expr(..)));
    }

    /// Syntax checks report unbalanced blocks without requiring a context type.
    #[test]
    fn syntax_errors_keep_the_parser_location() {
        let src = "valid\n{% if %}";
        let error = validate(src).unwrap_err();
        assert_eq!(error.location(src).0, 2);
        assert_eq!(error.to_string(), error.message);
        assert!(!error.message.is_empty());
    }
}
