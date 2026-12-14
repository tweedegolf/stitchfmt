//! Public API contracts shared by the library, CLI and editor.
use stitchfmt::{
    AttributeLayout, AttributeWrapping, FormatOptions, HighlightKind, format, format_askama,
    format_with_options, highlight, parse, validate,
};

/// Verify both the expected formatting and stability on a second pass.
fn check(input: &str, expected: &str) {
    let output = format(input).unwrap();
    assert_eq!(output, expected);
    assert_eq!(format(&output).unwrap(), output);
}

/// TOML and library options must produce the same attribute layout.
#[test]
fn configured_layout() {
    let source = "<a href='/'\n title='home'>{{name}}</a>";
    let options = "attribute_layout='aligned'\nattribute_wrapping='preserve'"
        .parse::<FormatOptions>()
        .unwrap();
    let expected = "<a href=\"/\"\n   title=\"home\">{{ name }}</a>";
    assert_eq!(format_with_options(source, &options).unwrap(), expected);
    assert_eq!(format_with_options(expected, &options).unwrap(), expected);
    check(source, "<a href=\"/\" title=\"home\">{{ name }}</a>");
}

/// Indent blocks without introducing spaces between inline elements and prose.
#[test]
fn nested_blocks_and_text() {
    check(
        "<ul>{%for x in xs%}<li>{{x| upper}}</li>{%else%}<li>empty</li>{%endfor%}</ul>",
        "<ul>\n  {% for x in xs %}\n    <li>{{ x|upper }}</li>\n  {% else %}\n    <li>empty</li>\n  {% endfor %}\n</ul>",
    );
    check(
        "<div>\nHello\n<p>World!</p>\n</div>",
        "<div>\n  Hello\n  <p>World!</p>\n</div>",
    );
    check(
        "<p>{%if ok%}yes{%else%}no{%endif%}!</p>",
        "<p>{% if ok %}yes{% else %}no{% endif %}!</p>",
    );
    check(
        "<p>Hello <b>{{name}}</b>!</p>",
        "<p>Hello <b>{{ name }}</b>!</p>",
    );
    check(
        "<div><p></p><p>World</p></div>",
        "<div>\n  <p></p>\n  <p>World</p>\n</div>",
    );
}

/// Allow HTML and template nesting to cross conditional boundaries.
#[test]
fn match_arms_and_independent_conditional_elements() {
    check(
        "{% match x %}\n{% when Some with (y) %}\n{{y}}\n{% else %}\nnone\n{% endmatch %}",
        "{% match x %}\n{% when Some with (y) %}\n  {{ y }}\n{% else %}\n  none\n{% endmatch %}",
    );
    check(
        "<p>{% if show %}<s>{% endif %}{{text}}{% if show %}</s>{% endif %}</p>",
        "<p>{% if show %}<s>{% endif %}{{ text }}{% if show %}</s>{% endif %}</p>",
    );
}

/// Distinguish unary operators, whitespace control and delimiters inside literals.
#[test]
fn expressions_and_quoted_delimiters() {
    check(
        r#"{{ "}}"|lower }} {%if x=="%}"&&y!=0%}{{-x-}}{%endif%}"#,
        r#"{{ "}}"|lower }} {% if x == "%}" && y != 0 %}{{- x -}}{% endif %}"#,
    );
    check(
        "{{ -x }} {{-x-}} {{~y~}} {{+z+}} {{a*b+-c}} {{foo(1,2)|upper}}",
        "{{ -x }} {{- x -}} {{~ y ~}} {{+ z +}} {{ a * b + -c }} {{ foo(1, 2)|upper }}",
    );
    check("{{ x\n|upper }}", "{{ x|upper }}");
    check("{{foo::<u8>()}}", "{{ foo::<u8>() }}");
    check(
        "{{a.0}} {{foo.bar( &x , y )}}",
        "{{ a.0 }} {{ foo.bar(&x, y) }}",
    );
}

/// Literal comparison signs must neither consume a tag nor change nesting.
#[test]
fn comparisons_are_text() {
    check(
        "<div><p>1 < 2 and 3 > 2</p><p>π<4 {{n}}</p></div>",
        "<div>\n  <p>1 < 2 and 3 > 2</p>\n  <p>π<4 {{ n }}</p>\n</div>",
    );
    check("trailing <", "trailing <");
}

/// A slash touching an unquoted HTML attribute is part of the value.
#[test]
fn unquoted_trailing_slash() {
    check("<a href=/>home</a>", "<a href=/>home</a>");
    check("<img src=https://cdn/a/>", "<img src=https://cdn/a/>");
    check("<a href={{url}}/>", "<a href={{ url }}/>");
    check("<img src='a/'/>", "<img src=\"a/\" />");
    check("<input name=x disabled/>", "<input name=x disabled />");
    check(
        "<div id=a/><p>hi</p></div>",
        "<div id=a/>\n  <p>hi</p>\n</div>",
    );
}

/// The name of a filter can itself be the word filter.
#[test]
fn filter_identifier() {
    check("{{filter|upper}}", "{{ filter|upper }}");
    check("{{x|filter|upper}}", "{{ x|filter|upper }}");
}

/// A trailing escape must not reveal apparent delimiters inside a partial string.
#[test]
fn unfinished_escape_is_part_of_string() {
    let source = r#"{{ "é {{hidden}}\"#;
    let spans = highlight(source);
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[1].kind, HighlightKind::String);
    assert_eq!(spans[1].range, 3..source.len());
}

/// Check verbatim regions through the complete formatting pipeline.
#[test]
fn preserve_sensitive_content() {
    for s in [
        "<pre>   {{x}} <b>  foo\n    bar</b></pre>",
        "<pre><!-- </pre> --> {{x}} </pre>",
        "<pre><code title='</pre>'> {{x}} </code></pre>",
        "<PRE><pre> {{x}} </pre>  {{y}} </PRE>",
        "<pre><script>let end = '</pre>';</script>  {{x}} </pre>",
        "<textarea>   {{x}}\n  y</textarea>",
        "<script>if (a < b) { const s = '{{foo}}'; }</script>",
        "<style> a  { color:red; }</style>",
        "<!--  {{x}} -->",
        "{# before {# {{foo}} #} after #}",
        "{% raw %}<x  a=1>{{not syntax!}}{% endraw %}",
        r#"{{ "a   b" }}"#,
    ] {
        check(s, s);
    }
}

/// Keep Unicode boundaries, the byte order mark and Windows line endings.
#[test]
fn unicode_bom_and_crlf() {
    check(
        "\u{feff}<div  id=\"é\">\r\n<p>你好 {{name}}</p>\r\n</div>\r\n",
        "\u{feff}<div id=\"é\">\r\n  <p>你好 {{ name }}</p>\r\n</div>\r\n",
    );
}

/// Apply combined TOML and programmatic overrides when measuring attributes.
#[test]
fn wrapping_and_overrides() {
    let config = r#"
indent_width=4
print_width=24
filter_spacing="spaced"
closing_bracket_same_line=false
"#;
    let mut opts = config.parse::<FormatOptions>().unwrap();
    let input = r#"<input name="user" {%if x%}disabled{%endif%} value="{{name|trim}}"/>"#;
    let out = format_with_options(input, &opts).unwrap();
    assert_eq!(
        out,
        "<input\n    name=\"user\"\n    {% if x %}disabled{% endif %}\n    value=\"{{ name | trim }}\"\n/>"
    );
    assert_eq!(format_with_options(&out, &opts).unwrap(), out);
    opts.attribute_layout = AttributeLayout::Aligned;
    opts.closing_bracket_same_line = true;
    let out = format_with_options("<a a=\"1234\" b=\"123456789\">link</a>", &opts).unwrap();
    assert_eq!(out, "<a a=\"1234\"\n   b=\"123456789\">link</a>");
    opts.print_width = 26;
    assert_eq!(
        format_with_options(&out, &opts).unwrap(),
        "<a a=\"1234\" b=\"123456789\">link</a>"
    );
}

/// Askama-only edits must preserve all literal nodes in the parsed tree.
#[test]
fn validation_and_literal_preservation() {
    assert!(parse("{% if ok %}").is_err());
    assert!(validate("{% if ok %}a{% endif %}").is_ok());
    let src = "  before <a    href='/'>{{x+1}}</a>\r\n  after\n";
    let out = format_askama(src, &FormatOptions::default()).unwrap();
    assert_eq!(out, src.replace("{{x+1}}", "{{ x + 1 }}"));
    assert_eq!(parse(src).unwrap().nodes(), parse(&out).unwrap().nodes());
}

/// Configuration mistakes are reported through the public TOML interface.
#[test]
fn invalid_options() {
    for bad in [
        "print_width=0",
        "indent_width=-1",
        "attribute_quotes='bad'",
        "filter_spacing=true",
        "unknown='value'",
    ] {
        assert!(bad.parse::<FormatOptions>().is_err(), "{bad}");
    }
}

/// Editor spans must remain ordered and sliceable even in unfinished documents.
#[test]
fn highlights_are_byte_offsets_and_tolerate_incomplete_tags() {
    let src = "😊{{name|upper}} {# 👋 #} {% if";
    let spans = highlight(src);
    let slices: Vec<_> = spans.iter().map(|h| &src[h.range.clone()]).collect();
    assert_eq!(
        slices,
        ["{{", "name", "|", "upper", "}}", "{# 👋 #}", "{%", "if"]
    );
    assert_eq!(spans[3].kind, HighlightKind::Filter);
    assert_eq!(spans.last().unwrap().kind, HighlightKind::Keyword);
    for s in [
        "{%raw%}{{x}}{%endraw%}",
        "{{",
        "{#",
        "{% raw",
        "{% raw %}unfinished",
        "{{ \"unterminated",
    ] {
        let spans = highlight(s);
        assert!(spans.windows(2).all(|p| p[0].range.end <= p[1].range.start));
        assert!(spans.iter().all(|h| s.get(h.range.clone()).is_some()));
    }
}

/// Nested braces, escape sequences and raw text must survive both passes.
#[test]
fn parser_distinguishes_literals_from_delimiters() {
    check(
        r#"{{ "a \" }} {{ b" | upper }}"#,
        r#"{{ "a \" }} {{ b"|upper }}"#,
    );
    check("{{ Foo{a:1,b:2}}}", "{{ Foo{ a: 1, b: 2 } }}");
    check(
        "{#x{#y#}z#}{%~raw~%}{%not_a_tag%}{{broken {%~endraw~%}{{café+1.25e-3}}",
        "{#x{#y#}z#}{%~raw~%}{%not_a_tag%}{{broken {%~endraw~%}{{ café + 1.25e-3 }}",
    );
}

/// An unclosed string owns the rest of the buffer while typing.
#[test]
fn unfinished_strings_do_not_start_new_highlight_regions() {
    let source = r#"{{ "unfinished }} {{name}}"#;
    let tokens = highlight(source);
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[1].kind, HighlightKind::String);
    assert_eq!(&source[tokens[1].range.clone()], &source[3..]);
    assert!(validate(source).is_err());
}

/// Check each combination of wrapping, alignment and closing bracket placement.
#[test]
fn attribute_options_are_stable() {
    let source = r#"<div><input name="name"
        {% if required %}required{% endif %} value="{{user.name|trim}}" /></div>"#;
    for attribute_wrapping in [AttributeWrapping::Fit, AttributeWrapping::Preserve] {
        for attribute_layout in [AttributeLayout::Aligned, AttributeLayout::Indented] {
            for closing_bracket_same_line in [true, false] {
                for print_width in [1, 80, 240] {
                    let opts = FormatOptions {
                        attribute_layout,
                        closing_bracket_same_line,
                        print_width,
                        attribute_wrapping,
                        ..FormatOptions::default()
                    };
                    let out = format_with_options(source, &opts).unwrap();
                    assert_eq!(format_with_options(&out, &opts).unwrap(), out, "{opts:?}");
                }
            }
        }
    }
}

/// Sibling inline tags must not accumulate the preceding tag's indentation.
#[test]
fn inline_wrapping_has_bounded_indentation() {
    let source = "<span x y></span>".repeat(512);
    for attribute_layout in [AttributeLayout::Aligned, AttributeLayout::Indented] {
        let options = FormatOptions {
            attribute_layout,
            print_width: 40,
            ..FormatOptions::default()
        };
        let output = format_with_options(&source, &options).unwrap();
        assert!(output.len() < source.len() * 4);
        assert_eq!(output.matches("</span>").count(), 512);
        assert_eq!(format_with_options(&output, &options).unwrap(), output);
    }
}
