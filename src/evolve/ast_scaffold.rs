//! AST syntax pre-validation for evolution edits.
//!
//! Syntax pre-validation with source coordinates so a candidate's source is
//! checked as Rust rather than as lines of text. An iterative lexical scan
//! guards nesting depth and records fallback delimiter/literal error
//! coordinates before `syn` validates the full Rust grammar.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A syntax error in candidate source. `line`/`column` are one-based and
/// present when `syn` or the lexical scanner located an error span; `None`
/// means `syn` rejected the file without a concrete span (never a made-up 1:1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AstSyntaxError {
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub message: String,
}

impl fmt::Display for AstSyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, self.column) {
            (Some(line), Some(column)) => write!(
                f,
                "Rust syntax error at line {line}, column {column}: {}",
                self.message
            ),
            _ => write!(f, "Rust syntax error (position unknown): {}", self.message),
        }
    }
}

impl std::error::Error for AstSyntaxError {}

/// Pre-validate Rust source before writing it or running the compiler.
pub fn validate_rust_syntax(source: &str) -> Result<(), AstSyntaxError> {
    let scan = super::ast::scan_rust_syntax_safety(source);
    if scan.max_syn_depth > super::ast::MAX_SYN_BODY_DEPTH * 2 {
        return Err(AstSyntaxError {
            line: Some(1),
            column: Some(1),
            message: format!(
                "syntax tree exceeds maximum safe nesting depth ({})",
                super::ast::MAX_SYN_BODY_DEPTH * 2
            ),
        });
    }

    let Err(syn_err) = syn::parse_file(source) else {
        return Ok(());
    };

    let lc = syn_err.span().start();
    let (line, column) = if lc.line > 0 {
        (Some(lc.line), Some(lc.column + 1))
    } else if let Some((lex_line, lex_col)) = scan.first_error_pos {
        (Some(lex_line), Some(lex_col))
    } else {
        (None, None)
    };

    Err(AstSyntaxError {
        line,
        column,
        message: syn_err.to_string(),
    })
}

#[cfg(test)]
#[path = "../../tests/unit/evolve/ast_scaffold_test.rs"]
mod tests;
