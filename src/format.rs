//! Askama spacing rules and syntax tree preservation.
use crate::{
    AskamaTagLayout, Error, FilterSpacing, FormatOptions, NamedArgumentSpacing,
    html::{Shape, contains_tag, elements},
    parse,
    tags::{Kind, Tag, tags},
};

/// Operators with a space on each side when used between operands.
fn binary(word: &str) -> bool {
    const OPERATORS: &[&str] = &[
        "+", "-", "*", "/", "%", "==", "!=", "<", ">", "<=", ">=", "&&", "||", "=", "~", "&", "^",
        "<<", ">>", "+=", "-=", "*=", "/=", "%=",
    ];
    OPERATORS.contains(&word)
}

/// Prefix operators bind to their operand even if the same token can be binary.
fn prefix(word: &str, prev: &str) -> bool {
    const BEFORE_OPERAND: &[&str] = &[
        "", "(", "[", ",", ":", "if", "elif", "in", "match", "when", "for", "!", "..", "..=",
    ];
    matches!(word, "!" | "&" | "*" | "-" | "+" | "&&")
        && (binary(prev) || BEFORE_OPERAND.contains(&prev))
}

/// Decide the gap between two tokens after classifying the previous operator.
fn needs_space(prev: &str, word: &str, prev_prefix: bool, spacing: FilterSpacing) -> bool {
    match (prev, word) {
        ("", _) => true,
        ("|", _) | (_, "|") => spacing == FilterSpacing::Spaced,
        _ if prev_prefix => false,
        (_, ")" | "]" | "," | ":" | "." | "::" | "?" | ".." | "..=")
        | ("(" | "[" | "." | "::" | ".." | "..=", _) => false,
        _ if prev == "," || binary(prev) || binary(word) => true,
        (_, "(" | "[") => matches!(
            prev,
            "if" | "elif" | "let" | "set" | "match" | "in" | "for" | "when" | "with" | "as" | "mut"
        ),
        (_, "!") => matches!(prev, "if" | "elif" | "in" | "match"),
        ("!", _) | ("{", "}") => false,
        (_, "{") => prev == "with",
        _ => true,
    }
}

/// Leave Rust generics and macro arguments to Rust's own spacing conventions.
fn contains_rust_syntax(tag: &Tag<'_>) -> bool {
    tag.tokens.windows(2).any(|pair| {
        matches!(
            (pair[0].text, pair[1].text),
            ("::", "<") | ("!", "(" | "{" | "[")
        ) && pair[0].range.end == pair[1].range.start
    })
}

/// Keep original multiline whitespace when requested, otherwise normalize it.
fn separator(gap: &str, space: bool, layout: AskamaTagLayout) -> &str {
    if gap.contains('\n') && layout == AskamaTagLayout::Preserve {
        gap
    } else if space {
        " "
    } else {
        ""
    }
}

/// Write only the interior of a tag, tracking unary operators across gaps.
fn write_tokens(out: &mut String, src: &str, tag: &Tag<'_>, options: &FormatOptions) {
    let compact = options.named_argument_spacing == NamedArgumentSpacing::Compact;
    let mut prev = "";
    let mut prev_prefix = false;
    let mut depth = 0usize;
    let mut pos = tag.open_end;
    for token in &tag.tokens {
        // Inside parentheses a bare `=` is always a macro default or named argument.
        let named = compact && depth > 0 && (prev == "=" || token.text == "=");
        let space = !named && needs_space(prev, token.text, prev_prefix, options.filter_spacing);
        match token.text {
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            _ => {}
        }
        out.push_str(separator(
            &src[pos..token.range.start],
            space,
            options.askama_tag_layout,
        ));
        out.push_str(token.text);
        prev_prefix = prefix(token.text, prev);
        prev = token.text;
        pos = token.range.end;
    }
    out.push_str(separator(
        &src[pos..tag.close_start],
        true,
        options.askama_tag_layout,
    ));
}

/// Copy delimiter modifiers verbatim and format the supported interior.
fn write_tag(
    out: &mut String,
    src: &str,
    tag: &Tag<'_>,
    options: &FormatOptions,
) -> Result<(), Error> {
    if tag.close_start == tag.range.end {
        return Err(Error::new(
            tag.range.start,
            "unsupported template delimiter",
        ));
    }
    out.push_str(&src[tag.range.start..tag.open_end]);
    if contains_rust_syntax(tag) {
        out.push(' ');
        out.push_str(src[tag.open_end..tag.close_start].trim_ascii());
        out.push(' ');
    } else {
        write_tokens(out, src, tag, options);
    }
    out.push_str(&src[tag.close_start..tag.range.end]);
    Ok(())
}

/// Copy all gaps and protected regions untouched while applying tag edits.
fn rewrite(src: &str, options: &FormatOptions, html: bool) -> Result<String, Error> {
    let template = tags(src);
    let mut protected = if html {
        elements(src, &template)?
    } else {
        Vec::new()
    };
    protected.retain(|el| el.shape == Shape::Protected);
    let mut out = String::with_capacity(src.len());
    let mut pos = 0;
    for tag in template {
        if matches!(tag.kind, Kind::Raw | Kind::Comment) || contains_tag(&protected, &tag) {
            continue;
        }
        out.push_str(&src[pos..tag.range.start]);
        write_tag(&mut out, src, &tag, options)?;
        pos = tag.range.end;
    }
    out.push_str(&src[pos..]);
    Ok(out)
}

/// Compare with the original Askama tree, including literal text and whitespace controls.
fn check_spacing(before: &crate::Ast<'_>, out: &str) -> Result<(), Error> {
    if parse(out)?.nodes() != before.nodes() {
        return Err(Error::new(
            0,
            "formatting would change the Askama syntax tree",
        ));
    }
    Ok(())
}

/// Reject invalid input before editing and verify any changed output.
pub(crate) fn format_tags(src: &str, options: &FormatOptions, html: bool) -> Result<String, Error> {
    options.validate().map_err(|e| Error::new(0, e))?;
    let before = parse(src)?;
    let out = rewrite(src, options, html)?;
    if out != src {
        check_spacing(&before, &out)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unary prefix follows the operand's context, including after a binary operator.
    #[test]
    fn unary_and_binary_spacing() {
        for (src, want) in [
            ("{{a*-b}}", "{{ a * -b }}"),
            ("{{x-y}}", "{{ x - y }}"),
            ("{{foo(&a,*b)}}", "{{ foo(&a, *b) }}"),
            ("{%if !a||!b%}{%endif%}", "{% if !a || !b %}{% endif %}"),
        ] {
            assert_eq!(
                format_tags(src, &FormatOptions::default(), false).unwrap(),
                want
            );
        }
    }

    /// The filter spacing setting must leave logical OR and other operators intact.
    #[test]
    fn filter_spacing_is_local() {
        let options = FormatOptions {
            filter_spacing: FilterSpacing::Spaced,
            ..Default::default()
        };
        let result = format_tags("{{a||b|upper|trim}}", &options, false).unwrap();
        assert_eq!(result, "{{ a || b | upper | trim }}");
    }

    /// Compact named arguments leave assignments and comparisons spaced.
    #[test]
    fn named_argument_spacing_is_local() {
        let options = FormatOptions {
            named_argument_spacing: NamedArgumentSpacing::Compact,
            ..Default::default()
        };
        for (src, spaced, compact) in [
            (
                "{% macro m(a, b = 1) %}{% endmacro %}",
                "{% macro m(a, b = 1) %}{% endmacro %}",
                "{% macro m(a, b=1) %}{% endmacro %}",
            ),
            (
                "{% let x=f(a = -1, b=(c==d), e = g(h = !i)) %}",
                "{% let x = f(a = -1, b = (c == d), e = g(h = !i)) %}",
                "{% let x = f(a=-1, b=(c == d), e=g(h=!i)) %}",
            ),
            (
                "{% let (a, b)=(c, d) %}",
                "{% let (a, b) = (c, d) %}",
                "{% let (a, b) = (c, d) %}",
            ),
            ("{{ x|f(a = 1) }}", "{{ x|f(a = 1) }}", "{{ x|f(a=1) }}"),
        ] {
            assert_eq!(
                format_tags(src, &FormatOptions::default(), false).unwrap(),
                spaced
            );
            assert_eq!(format_tags(src, &options, false).unwrap(), compact);
        }
    }

    /// Preserve mode keeps multiline gaps including the gap at the closing delimiter.
    #[test]
    fn multiline_gaps() {
        let src = "{{\r\n   x| upper\r\n}}";
        let options = FormatOptions {
            askama_tag_layout: AskamaTagLayout::Preserve,
            ..FormatOptions::default()
        };
        assert_eq!(
            format_tags(src, &options, false).unwrap(),
            "{{\r\n   x|upper\r\n}}"
        );
        assert_eq!(
            format_tags(src, &FormatOptions::default(), false).unwrap(),
            "{{ x|upper }}"
        );
    }

    /// Macro input and generics have spacing rules outside the template grammar.
    #[test]
    fn rust_syntax_detection() {
        for (src, want) in [
            ("{{foo!( x )}}", true),
            ("{{f::<T>()}}", true),
            ("{{a < b}}", false),
            ("{{f(x)}}", false),
        ] {
            assert_eq!(contains_rust_syntax(&tags(src)[0]), want, "{src}");
        }
    }

    /// Only changes that preserve the parsed template may pass the spacing guard.
    #[test]
    fn verify_spacing_edits() {
        let original = parse("x {{name}}").unwrap();
        assert!(check_spacing(&original, "x {{ name }}").is_ok());
        for edited in ["x {{ other }}", "x {{- name }}", "x{{ name }}", "x {{"] {
            assert!(check_spacing(&original, edited).is_err(), "{edited}");
        }
    }

    /// A failed delimiter lookup must never return a partial rewrite.
    #[test]
    fn unclosed_tag_is_rejected() {
        let src = "abc{{name";
        let err = rewrite(src, &FormatOptions::default(), false).unwrap_err();
        assert_eq!(err.offset, 3);
    }

    /// HTML protection is deliberately limited to the combined pass.
    #[test]
    fn content_protection_depends_on_mode() {
        let src = "<pre>{{a}}</pre>{{b}}";
        let options = FormatOptions::default();
        assert_eq!(
            format_tags(src, &options, true).unwrap(),
            "<pre>{{a}}</pre>{{ b }}"
        );
        assert_eq!(
            format_tags(src, &options, false).unwrap(),
            "<pre>{{ a }}</pre>{{ b }}"
        );
    }

    /// Programmatic configurations use the same bounds as project files.
    #[test]
    fn invalid_options_fail_before_rendering() {
        let options = FormatOptions {
            print_width: 0,
            ..Default::default()
        };
        assert!(
            format_tags("{{x}}", &options, true)
                .unwrap_err()
                .message
                .contains("print_width")
        );
    }
}
