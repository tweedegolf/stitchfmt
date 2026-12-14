//! Recover the exact source ranges missing from Askama's AST. This layer
//! recognizes tokens only. Askama owns expression syntax and block matching.
use std::ops::Range;
use winnow::{
    LocatingSlice, ModalResult, Parser,
    ascii::{multispace0, take_escaped},
    combinator::{alt, opt, preceded},
    stream::Location,
    token::{any, one_of, take_till, take_until, take_while},
};

/// LocatingSlice tracks absolute UTF-8 byte positions across parser calls.
type Input<'s> = LocatingSlice<&'s str>;
/// Whitespace controls adjacent to opening or closing delimiters.
const MODIFIERS: [char; 3] = ['-', '+', '~'];

/// Template regions with different editing rules.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Kind {
    /// An interpolation between double braces.
    Expr,
    /// A statement such as an assignment or branch.
    Block,
    /// A possibly nested comment treated as one opaque region.
    Comment,
    /// The raw opener, literal body and closing statement together.
    Raw,
}

/// Categories shared by highlighting and spacing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    /// An identifier whose role depends on adjacent tokens.
    Word,
    /// Numeric literal including any exponent or type suffix.
    Number,
    /// A character or string literal including its delimiters.
    Quoted,
    /// Punctuation or a compound operator.
    Operator,
}

/// A source slice and its absolute UTF-8 byte range.
pub(crate) struct Token<'s> {
    /// Verbatim token text with no surrounding whitespace.
    pub text: &'s str,
    /// Byte range of the token in the full template.
    pub range: Range<usize>,
    /// Lexical category before context-sensitive classification.
    pub kind: TokenKind,
}

/// The delimiters, interior tokens and optional opaque raw body of a tag.
pub(crate) struct Tag<'s> {
    /// Whole region, including delimiters and any raw contents.
    pub range: Range<usize>,
    /// First byte after the opening delimiter and any modifier.
    pub open_end: usize,
    /// Start of the closing delimiter including its modifier, or EOF if incomplete.
    pub close_start: usize,
    /// Determines which parts of the region may be edited.
    pub kind: Kind,
    /// Bytes between raw statements, excluding the statements themselves.
    pub raw_body: Option<Range<usize>>,
    /// Interior tokens of the opening tag, empty for comments.
    pub tokens: Vec<Token<'s>>,
}

impl<'s> Tag<'s> {
    /// Return the statement name, or an empty string for non-statements.
    pub fn keyword(&self) -> &'s str {
        if matches!(self.kind, Kind::Block | Kind::Raw) {
            self.tokens.first().map_or("", |token| token.text)
        } else {
            ""
        }
    }

    /// Compute the nesting change after this tag. Assignments have no body.
    pub fn depth_change(&self) -> i32 {
        match self.keyword() {
            "if" | "for" | "macro" | "block" | "filter" | "call" | "match" => 1,
            "let" | "set" if !self.tokens.iter().any(|token| token.text == "=") => 1,
            "endwhen" => 0,
            word if word.starts_with("end") => -1,
            _ => 0,
        }
    }
}

/// Recognize identifier characters and numeric suffixes for token boundaries.
fn word_char(ch: char) -> bool {
    ch == '_' || (!ch.is_ascii_punctuation() && !ch.is_whitespace())
}

/// Keep decimal fractions and signed exponents together while leaving ranges intact.
fn number(input: &mut Input<'_>) -> ModalResult<()> {
    let digits = || take_while(1.., |c: char| c.is_ascii_digit() || c == '_');
    (
        one_of('0'..='9'),
        take_while(0.., |c: char| c.is_ascii_digit() || c == '_'),
        opt(('.', digits())),
        opt((one_of(['e', 'E']), opt(one_of(['+', '-'])), digits())),
        take_while(0.., word_char),
    )
        .void()
        .parse_next(input)
}

/// Consume escaped quotes and keep apparent delimiters inside unfinished strings.
fn quoted(input: &mut Input<'_>) -> ModalResult<()> {
    let quote = preceded(opt(one_of(['b', 'c'])), one_of(['"', '\''])).parse_next(input)?;
    // A final backslash is an unfinished escape while typing.
    take_escaped(take_till(1.., [quote, '\\']), '\\', opt(any)).parse_next(input)?;
    opt(quote).void().parse_next(input)
}

/// Read one token and its byte span, matching compound operators first.
fn token<'s>(input: &mut Input<'s>) -> ModalResult<Token<'s>> {
    let operator = alt([
        "..=", "..", "::", "==", "!=", ">=", "<=", "&&", "||", "<<", ">>", "+=", "-=", "*=", "/=",
        "%=",
    ]);
    let ((kind, text), range) = alt((
        quoted.value(TokenKind::Quoted),
        number.value(TokenKind::Number),
        take_while(1.., word_char).value(TokenKind::Word),
        operator.value(TokenKind::Operator),
        any.value(TokenKind::Operator),
    ))
    .with_taken()
    .with_span()
    .parse_next(input)?;
    Ok(Token { text, range, kind })
}

/// Consume a nested comment iteratively, starting after its first opener.
fn comment(input: &mut Input<'_>) -> ModalResult<()> {
    let mut depth = 1;
    while depth > 0 {
        take_until(0.., ("{#", "#}")).parse_next(input)?;
        depth += alt(("{#".value(1), "#}".value(-1))).parse_next(input)?;
    }
    Ok(())
}

/// Find the matching endraw tag without interpreting raw body expressions.
fn raw_end(input: &mut Input<'_>) -> ModalResult<usize> {
    loop {
        take_until(0.., "{%").parse_next(input)?;
        let start = input.current_token_start();
        "{%".parse_next(input)?;
        let end = (
            opt(one_of(MODIFIERS)),
            multispace0,
            "endraw",
            multispace0,
            opt(one_of(MODIFIERS)),
            "%}",
        );
        if opt(end).parse_next(input)?.is_some() {
            return Ok(start);
        }
    }
}

/// Locate an opener and initialize a tag that extends to EOF until closed.
fn opening<'s>(input: &mut Input<'s>) -> ModalResult<Tag<'s>> {
    take_until(0.., ("{{", "{%", "{#")).parse_next(input)?;
    let start = input.current_token_start();
    let kind = alt((
        "{{".value(Kind::Expr),
        "{%".value(Kind::Block),
        "{#".value(Kind::Comment),
    ))
    .parse_next(input)?;
    // Consume a modifier only at a delimiter. In particular {{ -x }} and
    // {{-x }} have different meanings.
    if kind != Kind::Comment {
        opt(one_of(MODIFIERS)).parse_next(input)?;
    }
    let open_end = input.current_token_start();
    let eof = open_end + input.len();
    Ok(Tag {
        range: start..eof,
        open_end,
        close_start: eof,
        kind,
        raw_body: None,
        tokens: Vec::new(),
    })
}

/// Consume an expression or statement, distinguishing a struct's closing
/// brace from an adjacent expression delimiter.
fn body<'s>(input: &mut Input<'s>, tag: &mut Tag<'s>) -> ModalResult<()> {
    let delimiter = if tag.kind == Kind::Block { "%}" } else { "}}" };
    let mut braces = 0usize;
    loop {
        multispace0.parse_next(input)?;
        if input.is_empty() {
            break;
        }
        let close = (opt(one_of(MODIFIERS)), delimiter).span();
        if braces == 0
            && let Some(range) = opt(close).parse_next(input)?
        {
            tag.close_start = range.start;
            tag.range.end = range.end;
            break;
        }
        let next = token(input)?;
        match next.text {
            "{" => braces += 1,
            "}" => braces = braces.saturating_sub(1),
            _ => {}
        }
        tag.tokens.push(next);
    }
    Ok(())
}

/// Extend the raw opener through its closing tag, or through EOF while typing.
fn extend_raw(input: &mut Input<'_>, tag: &mut Tag<'_>) {
    tag.kind = Kind::Raw;
    let start = tag.range.end;
    let end = match raw_end(input) {
        Ok(end) => {
            tag.range.end = input.current_token_start();
            end
        }
        Err(_) => {
            tag.range.end = input.current_token_start() + input.len();
            tag.range.end
        }
    };
    tag.raw_body = Some(start..end);
}

/// Route comments and raw regions around the expression tokenizer.
fn next_tag<'s>(input: &mut Input<'s>) -> ModalResult<Tag<'s>> {
    let mut tag = opening(input)?;
    if tag.kind == Kind::Comment {
        if comment(input).is_ok() {
            tag.range.end = input.current_token_start();
        }
    } else {
        body(input, &mut tag)?;
        if tag.keyword() == "raw" {
            extend_raw(input, &mut tag);
        }
    }
    Ok(tag)
}

/// Collect ordered template ranges, including an incomplete final tag for the editor.
pub(crate) fn tags(src: &str) -> Vec<Tag<'_>> {
    let mut result = Vec::new();
    let mut input = Input::new(src);
    while let Ok(tag) = next_tag(&mut input) {
        let done = tag.range.end == src.len();
        result.push(tag);
        if done {
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text without template delimiters produces no regions.
    #[test]
    fn plain_text_is_skipped() {
        assert!(tags("function run() { return 1; }").is_empty());
    }

    /// Byte positions survive multibyte text, whitespace controls and adjacent tags.
    #[test]
    fn delimiter_and_token_spans() {
        let src = "🙂{{- café -}}{{ -x }}";
        let result = tags(src);
        let [a, b] = &result[..] else {
            panic!("expected two tags")
        };
        assert_eq!(&src[a.range.start..a.open_end], "{{-");
        assert_eq!(&src[a.close_start..a.range.end], "-}}");
        assert_eq!(&src[a.tokens[0].range.clone()], "café");
        assert_eq!(a.range.end, b.range.start);
        assert_eq!(b.tokens[0].text, "-");
    }

    /// Adjacent brace tokens must not close a tag before its struct literal ends.
    #[test]
    fn nested_structs() {
        let src = "{{Outer{inner:Inner{x:1}}}}!";
        let tag = tags(src).pop().unwrap();
        assert_eq!(&src[tag.close_start..], "}}!");
        assert_eq!(tag.tokens.last().unwrap().text, "}");
    }

    /// Operators stay separate from numeric suffixes and signed exponents.
    #[test]
    fn number_boundaries() {
        let tag = tags("{{ 1..=4 3.14e-2f32 0xffu8 1_000 <= a && b::c }}")
            .pop()
            .unwrap();
        let words: Vec<_> = tag.tokens.iter().map(|t| t.text).collect();
        assert_eq!(
            words,
            [
                "1",
                "..=",
                "4",
                "3.14e-2f32",
                "0xffu8",
                "1_000",
                "<=",
                "a",
                "&&",
                "b",
                "::",
                "c"
            ]
        );
    }

    /// Escape sequences and delimiter-looking strings stay in one token.
    #[test]
    fn quoted_literals() {
        for literal in [r#""a\"}}b""#, r#"b"%}""#, r#"c"{{""#, r#"'\''"#, "b'}'"] {
            let src = format!("{{{{ {literal} }}}}");
            let tag = tags(&src).pop().unwrap();
            assert_eq!(tag.tokens.len(), 1, "{src}");
            assert_eq!(tag.tokens[0].text, literal);
            assert!(tag.tokens[0].kind == TokenKind::Quoted);
        }
    }

    /// Raw content may contain template-looking text, even a similar end keyword.
    #[test]
    fn raw_end_is_exact() {
        let src = "{% raw %}{{x}}{% endrawish %}{%~endraw+%}{{y}}";
        let result = tags(src);
        assert_eq!(result.len(), 2);
        assert_eq!(
            &src[result[0].raw_body.clone().unwrap()],
            "{{x}}{% endrawish %}"
        );
        assert_eq!(result[1].tokens[0].text, "y");
    }

    /// An unfinished region still covers the remainder of the document.
    #[test]
    fn incomplete_regions() {
        for src in ["{# {# nested #}", "{{", "{% if", "{% raw %}{{x}}{% end"] {
            let result = tags(src);
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].range, 0..src.len());
        }
    }

    /// Only statements that introduce or close bodies affect indentation.
    #[test]
    fn statement_depth() {
        for (src, delta) in [
            ("{{if}}", 0),
            ("{% set x = 1 %}", 0),
            ("{% let x %}", 1),
            ("{% block a %}", 1),
            ("{% endblock a %}", -1),
            ("{% endwhen %}", 0),
            ("{% else %}", 0),
        ] {
            assert_eq!(tags(src)[0].depth_change(), delta, "{src}");
        }
    }
}
