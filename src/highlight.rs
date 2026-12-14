//! Map source tokens to editor categories without requiring a complete document.
use crate::tags::{Kind, Tag, TokenKind, tags};
use std::ops::Range;

/// The category of a template token in the CLI and editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightKind {
    /// A statement name or reserved word.
    Keyword,
    /// An identifier without a more specific syntactic role.
    Variable,
    /// A quoted literal.
    String,
    /// A numeric literal including its suffix.
    Number,
    /// A filter name following a pipe or filter keyword.
    Filter,
    /// An operator or punctuation mark.
    Operator,
    /// A complete or partial Askama comment.
    Comment,
    /// An opening or closing marker with its whitespace modifier.
    Delimiter,
    /// An identifier followed by a call.
    Function,
    /// A field name following a dot.
    Property,
}

impl HighlightKind {
    /// Stable token name used by the JSON protocol.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keyword => "keyword",
            Self::Variable => "variable",
            Self::String => "string",
            Self::Number => "number",
            Self::Filter => "filter",
            Self::Operator => "operator",
            Self::Comment => "comment",
            Self::Delimiter => "delimiter",
            Self::Function => "function",
            Self::Property => "property",
        }
    }
}

/// A non-empty source range and its semantic category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlight {
    /// Half-open UTF-8 byte range in the original document.
    pub range: Range<usize>,
    /// Category for the editor to style.
    pub kind: HighlightKind,
}

/// Classify identifiers using the statement and adjacent punctuation.
fn word_kind(tag: &Tag<'_>, index: usize) -> HighlightKind {
    use HighlightKind::*;
    let prev = index.checked_sub(1).map(|i| tag.tokens[i].text);
    let next = tag.tokens.get(index + 1).map(|t| t.text);
    let word = tag.tokens[index].text;
    let reserved = [
        "let", "if", "mut", "in", "as", "is", "defined", "not", "true", "false", "with",
    ];
    if matches!(prev, Some("|" | "filter")) {
        Filter
    } else if (index == 0 && !tag.keyword().is_empty()) || reserved.contains(&word) {
        Keyword
    } else if next == Some("(") {
        Function
    } else if prev == Some(".") {
        Property
    } else {
        Variable
    }
}

/// Skip absent closing delimiters in incomplete editor buffers.
fn push(spans: &mut Vec<Highlight>, range: Range<usize>, kind: HighlightKind) {
    if !range.is_empty() {
        spans.push(Highlight { range, kind });
    }
}

/// Emit tokens in source order while leaving the body of a raw block opaque.
fn highlight_tag(spans: &mut Vec<Highlight>, tag: Tag<'_>) {
    use HighlightKind::*;
    if tag.kind == Kind::Comment {
        push(spans, tag.range, Comment);
        return;
    }
    push(spans, tag.range.start..tag.open_end, Delimiter);
    for (i, token) in tag.tokens.iter().enumerate() {
        let kind = match token.kind {
            TokenKind::Quoted => String,
            TokenKind::Number => Number,
            TokenKind::Operator => Operator,
            TokenKind::Word => word_kind(&tag, i),
        };
        push(spans, token.range.clone(), kind);
    }
    if let Some(body) = tag.raw_body {
        push(spans, tag.close_start..body.start, Delimiter);
        push(spans, body.end..tag.range.end, Keyword);
    } else {
        push(spans, tag.close_start..tag.range.end, Delimiter);
    }
}

/// Highlight complete or partial templates in ascending UTF-8 byte order.
pub fn highlight(source: &str) -> Vec<Highlight> {
    let mut spans = Vec::new();
    for tag in tags(source) {
        highlight_tag(&mut spans, tag);
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Collect token text with the names used on the wire.
    fn tokens(src: &str) -> Vec<(&str, &'static str)> {
        highlight(src)
            .into_iter()
            .map(|s| (&src[s.range], s.kind.as_str()))
            .collect()
    }

    /// Field access, method calls and filter calls have different roles.
    #[test]
    fn contextual_categories() {
        assert_eq!(
            tokens(r#"{{-user.name.trim()|truncate(2,"…")-}}"#),
            [
                ("{{-", "delimiter"),
                ("user", "variable"),
                (".", "operator"),
                ("name", "property"),
                (".", "operator"),
                ("trim", "function"),
                ("(", "operator"),
                (")", "operator"),
                ("|", "operator"),
                ("truncate", "filter"),
                ("(", "operator"),
                ("2", "number"),
                (",", "operator"),
                ("\"…\"", "string"),
                (")", "operator"),
                ("-}}", "delimiter")
            ]
        );
    }

    /// The filter block keyword gives the following word its filter role.
    #[test]
    fn filter_block() {
        assert_eq!(
            tokens("{% filter upper %}")[1..3],
            [("filter", "keyword"), ("upper", "filter")]
        );
    }

    /// Nested comments produce one span and raw bodies produce none.
    #[test]
    fn opaque_regions() {
        assert_eq!(
            tokens("{# {# x #} #}{% raw %}{{x}}{% endraw %}"),
            [
                ("{# {# x #} #}", "comment"),
                ("{%", "delimiter"),
                ("raw", "keyword"),
                ("%}", "delimiter"),
                ("{% endraw %}", "keyword")
            ]
        );
    }

    /// Highlighting must remain usable after every keystroke.
    #[test]
    fn partial_input_stays_in_bounds() {
        let source = "π{% if value is defined %}{{ \"é\"|trim }}{# 🙂 #}{% endif %}";
        for (end, _) in source.char_indices() {
            let src = &source[..end];
            let mut last = 0;
            for span in highlight(src) {
                assert!(last <= span.range.start);
                assert!(!src[span.range.clone()].is_empty());
                last = span.range.end;
            }
        }
    }
}
