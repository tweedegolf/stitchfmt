//! Group conditional attributes before measuring or wrapping opening tags.
use super::{Element, Shape};
use crate::config::MAX_INDENT;
use crate::{AttributeLayout, AttributeQuotes, AttributeWrapping, FormatOptions, tags::Tag};
use std::ops::Range;

/// A conditional can emit several attributes. Only break between groups.
pub(super) fn groups(
    src: &str,
    mut starts: Vec<usize>,
    limit: usize,
    tags: &[Tag<'_>],
) -> Vec<Range<usize>> {
    let mut depth = 0;
    let mut pending = tags.iter().peekable();
    starts.retain(|&start| {
        while let Some(t) = pending.next_if(|t| t.range.start < start) {
            depth += t.depth_change();
        }
        depth == 0
    });
    starts.push(limit);
    starts
        .windows(2)
        .map(|w| {
            let start = w[0];
            start..start + src[start..w[1]].trim_ascii_end().len()
        })
        .collect()
}

/// Return the unquoted contents only when the outer pair matches.
fn unquote(value: &str) -> Option<&str> {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|s| s.strip_suffix(quote))
        {
            return Some(inner);
        }
    }
    None
}

/// Normalize assignment spacing and choose quotes without editing the value.
fn attribute(text: &str, quotes: AttributeQuotes) -> String {
    let Some((key, value)) = text.split_once('=') else {
        return text.into();
    };
    if key.starts_with('{') {
        return text.into();
    }
    let key = key.trim_ascii_end();
    let value = value.trim_ascii_start();
    if quotes == AttributeQuotes::AvoidEscapes
        && let Some(inner) = unquote(value)
    {
        if !inner.contains('"') {
            return format!("{key}=\"{inner}\"");
        }
        if !inner.contains('\'') {
            return format!("{key}='{inner}'");
        }
    }
    format!("{key}={value}")
}

/// Render a multiline group, aligning with either the tag or first attribute.
fn wrapped(
    head: &str,
    attrs: &[String],
    closing: &str,
    (column, indent): (usize, usize),
    newline: &str,
    options: &FormatOptions,
) -> String {
    // When a tag already starts beyond the width, indent its attributes
    // from the nesting level so inline siblings cannot drift to the right.
    let overflow = column > options.print_width.min(MAX_INDENT) && column > indent;
    let column = if overflow { indent } else { column };
    let first_attr = head.chars().count() + 1;
    let aligned = !overflow
        && options.attribute_layout == AttributeLayout::Aligned
        && column + first_attr <= MAX_INDENT;
    let offset = if aligned {
        first_attr
    } else {
        options.indent_width
    };
    let separator = format!("{newline}{}", " ".repeat((column + offset).min(MAX_INDENT)));
    let first = if aligned { " " } else { &separator };
    let mut result = format!("{head}{first}{}", attrs.join(&separator));
    if options.closing_bracket_same_line {
        result.push_str(closing);
    } else {
        result.push_str(newline);
        result.push_str(&" ".repeat(column));
        result.push_str(closing.trim_start());
    }
    result
}

impl Element {
    /// Adjacent template statements may own an attribute separator. Only
    /// rearrange groups that have their own leading whitespace.
    fn can_reflow(&self, src: &str) -> bool {
        matches!(self.shape, Shape::Open | Shape::Empty | Shape::Sensitive)
            && self
                .attrs
                .iter()
                .all(|a| src.as_bytes()[a.start - 1].is_ascii_whitespace())
    }

    /// Format an opening tag using the actual output column for wrapping.
    pub(crate) fn render(
        &self,
        src: &str,
        column: usize,
        indent: usize,
        newline: &str,
        options: &FormatOptions,
    ) -> String {
        let original = &src[self.range.clone()];
        if !self.can_reflow(src) {
            return original.to_owned();
        }
        let (head, closing) = if self.self_closing {
            (&original[..original.len() - 2], " />")
        } else {
            (&original[..original.len() - 1], ">")
        };
        let Some(first) = self.attrs.first() else {
            return format!("{}{closing}", head.trim_ascii_end());
        };
        let head = src[self.range.start..first.start].trim_ascii_end();
        let attrs: Vec<_> = self
            .attrs
            .iter()
            .map(|r| attribute(&src[r.clone()], options.attribute_quotes))
            .collect();
        let flat = format!("{head} {}{closing}", attrs.join(" "));
        let preserve =
            options.attribute_wrapping == AttributeWrapping::Preserve && original.contains('\n');
        if !preserve && (attrs.len() == 1 || column + flat.chars().count() <= options.print_width) {
            return flat;
        }
        wrapped(head, &attrs, closing, (column, indent), newline, options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{html::elements, tags::tags};

    /// Render one opening tag at an explicit column without layout traversal.
    fn render(src: &str, column: usize, opts: &FormatOptions) -> String {
        elements(src, &tags(src)).unwrap()[0].render(src, column, 0, "\n", opts)
    }

    /// An embedded control block may contain several separate assignments.
    #[test]
    fn conditional_group() {
        let src = r#"<a id="i" {% if a %}x="x" {% if b %}y{% endif %}{% endif %} hidden>"#;
        let opts = FormatOptions {
            print_width: 10,
            ..Default::default()
        };
        assert_eq!(
            render(src, 0, &opts),
            "<a\n  id=\"i\"\n  {% if a %}x=\"x\" {% if b %}y{% endif %}{% endif %}\n  hidden>"
        );
    }

    /// Delimiters can change without altering either embedded quote style.
    #[test]
    fn safe_quotes() {
        for (src, want) in [
            ("hidden", "hidden"),
            ("x = 'hello'", "x=\"hello\""),
            ("x=abc", "x=abc"),
            ("x=\"{{ \"y\" }}\"", "x='{{ \"y\" }}'"),
            ("x=\"a'b\"c\"", "x=\"a'b\"c\""),
        ] {
            assert_eq!(attribute(src, AttributeQuotes::AvoidEscapes), want);
        }
        assert_eq!(
            attribute("x = 'hello'", AttributeQuotes::Preserve),
            "x='hello'"
        );
    }

    /// The start column and Unicode character count both affect wrapping.
    #[test]
    fn width_includes_indentation() {
        let src = "<a x='é' y='a'>";
        let opts = FormatOptions {
            print_width: src.chars().count() + 2,
            attribute_quotes: AttributeQuotes::Preserve,
            ..Default::default()
        };
        assert_eq!(render(src, 2, &opts), src);
        assert_eq!(render(src, 3, &opts), "<a\n     x='é'\n     y='a'>");
    }

    /// Aligned layouts keep the first attribute even with a separate closing bracket.
    #[test]
    fn aligned_wrapping() {
        let opts = FormatOptions {
            closing_bracket_same_line: false,
            attribute_layout: AttributeLayout::Aligned,
            attribute_wrapping: AttributeWrapping::Preserve,
            ..FormatOptions::default()
        };
        assert_eq!(
            render("<input x\n y/>", 2, &opts),
            "<input x\n         y\n  />"
        );
    }

    /// Opening tags without attributes still normalize closing whitespace.
    #[test]
    fn bare_tags() {
        assert_eq!(render("<br/>", 0, &FormatOptions::default()), "<br />");
        assert_eq!(render("<p  >", 0, &FormatOptions::default()), "<p>");
    }

    /// An adjacent conditional may own the space before an attribute.
    #[test]
    fn separator_belongs_to_conditional() {
        let src = r#"<div class="x"{% if x %} id="foo"{% endif %}>"#;
        assert_eq!(render(src, 0, &FormatOptions::default()), src);
    }
}
