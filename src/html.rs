//! Map quick-xml events to the original template without exposing Askama
//! expressions or strings to the HTML reader.
mod attributes;

use crate::{Error, tags::Tag};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::{io::BufRead, ops::Range};
use winnow::stream::Offset;

/// HTML elements that never increase indentation, even without a trailing slash.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
/// Elements whose bodies must bypass HTML parsing and whitespace edits.
const SENSITIVE: &[&str] = &["pre", "textarea", "script", "style"];
/// Elements that can introduce a break before an adjacent block.
const BLOCK: &[&str] = &[
    "html",
    "head",
    "body",
    "header",
    "main",
    "footer",
    "nav",
    "div",
    "section",
    "article",
    "aside",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "p",
    "ol",
    "ul",
    "li",
    "form",
    "fieldset",
    "hr",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "th",
    "td",
    "dl",
    "dt",
    "dd",
    "blockquote",
    "figure",
    "details",
    "summary",
    "pre",
];

/// How an HTML event participates in indentation and editing.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Shape {
    /// Begin a nested HTML scope.
    Open,
    /// Close an HTML scope, possibly in a different template branch.
    Close,
    /// A void or self-closing element has no nested content.
    Empty,
    /// Only the opening tag can be reformatted.
    Sensitive,
    /// Copy a comment, declaration or sensitive body verbatim.
    Protected,
}

/// One non-overlapping source region with independent attribute groups.
pub(crate) struct Element {
    /// Half-open byte range including the angle brackets when present.
    pub range: Range<usize>,
    /// Controls indentation and whether attribute layout is permitted.
    pub shape: Shape,
    /// ASCII lowercase name used for comparisons only.
    name: String,
    /// Original byte ranges that may be wrapped independently.
    attrs: Vec<Range<usize>>,
    /// True only when the slash before the closing bracket is markup.
    self_closing: bool,
}

impl Element {
    /// Start with a verbatim region until an opening tag supplies attributes.
    fn new(range: Range<usize>, shape: Shape, name: String) -> Self {
        Self {
            range,
            shape,
            name,
            attrs: Vec::new(),
            self_closing: false,
        }
    }

    /// Whether this event belongs to a block-level HTML element.
    pub fn block(&self) -> bool {
        BLOCK.contains(&self.name.as_str())
    }
}

/// Check whether a template tag is already covered by a sorted HTML region.
pub(crate) fn contains_tag(elements: &[Element], tag: &Tag<'_>) -> bool {
    let i = elements.partition_point(|el| el.range.end <= tag.range.start);
    elements
        .get(i)
        .is_some_and(|el| el.range.start < tag.range.end)
}

/// A byte-for-byte projection keeps reader offsets valid in the source.
struct Projection<'s> {
    /// Original text used for attribute values and output.
    src: &'s str,
    /// Equal-length bytes presented to quick-xml in place of the source.
    masked: Vec<u8>,
    /// Ordered template regions used to group conditional attributes.
    tags: &'s [Tag<'s>],
}

impl<'s> Projection<'s> {
    /// Hide template bytes and the BOM, which quick-xml otherwise skips
    /// without counting it in the reader position.
    fn new(src: &'s str, tags: &'s [Tag<'s>]) -> Self {
        let mut masked = src.as_bytes().to_vec();
        if src.starts_with('\u{feff}') {
            masked[..3].fill(b'x');
        }
        for tag in tags {
            masked[tag.range.clone()].fill(b'x');
        }
        // XML treats every less-than sign as markup. In HTML, comparisons
        // such as "1 < 2" are text. Leave the original bytes in the output.
        for i in 0..masked.len() {
            if masked[i] == b'<'
                && !matches!(
                    masked.get(i + 1),
                    Some(b'a'..=b'z' | b'A'..=b'Z' | b'!' | b'?' | b'/')
                )
            {
                masked[i] = b'x';
            }
        }
        Self { src, masked, tags }
    }

    /// Return a reader that tolerates void elements, fragments and wrappers
    /// whose opening and closing tags are in separate conditional blocks.
    fn reader(&self) -> Reader<&[u8]> {
        let mut reader = Reader::from_reader(self.masked.as_slice());
        let config = reader.config_mut();
        config.check_end_names = false;
        config.allow_unmatched_ends = true;
        config.allow_dangling_amp = true;
        reader
    }

    /// Slice-reader keys borrow from the projection. Translate each key to
    /// its absolute start so the original attribute value stays untouched.
    fn attribute_positions(
        &self,
        node: &BytesStart<'_>,
        range: &Range<usize>,
    ) -> Result<Vec<usize>, Error> {
        let mut starts = Vec::new();
        for attr in node.html_attributes().with_checks(false) {
            let attr = attr.map_err(|e| Error::new(range.start, format!("HTML attribute: {e}")))?;
            let offset = attr.key.as_ref().offset_from(&self.masked.as_slice());
            if !range.contains(&offset)
                || offset == range.start
                || !self.src.is_char_boundary(offset)
            {
                return Err(Error::new(range.start, "invalid attribute location"));
            }
            starts.push(offset);
        }
        Ok(starts)
    }

    /// XML always strips the slash in an empty tag. In HTML it belongs to
    /// an adjacent unquoted value. Ask the HTML attribute reader with the
    /// slash included, even when it is the entire value of a root URL.
    fn empty(&self, node: &BytesStart<'_>, range: Range<usize>) -> Result<Element, Error> {
        let content = &self.masked[range.start + 1..range.end - 1];
        if node.contains(&b'=')
            && node
                .last()
                .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b'"' | b'\''))
        {
            let text =
                std::str::from_utf8(content).map_err(|e| Error::new(range.start, e.to_string()))?;
            let full = BytesStart::from_content(text, node.name().as_ref().len());
            if let Some(Ok(attr)) = full.html_attributes().with_checks(false).last()
                && attr.value.ends_with(b"/")
            {
                return self.opening(&full, range, false);
            }
        }
        self.opening(node, range, true)
    }

    /// Collect independently wrappable groups from one opening tag.
    fn opening(
        &self,
        node: &BytesStart<'_>,
        range: Range<usize>,
        self_closing: bool,
    ) -> Result<Element, Error> {
        let name = String::from_utf8_lossy(node.name().as_ref()).to_ascii_lowercase();
        let shape = if self_closing || VOID.contains(&name.as_str()) {
            Shape::Empty
        } else if SENSITIVE.contains(&name.as_str()) {
            Shape::Sensitive
        } else {
            Shape::Open
        };
        let starts = self.attribute_positions(node, &range)?;
        let mut element = Element::new(range.clone(), shape, name);
        element.self_closing = self_closing;
        if !starts.is_empty() {
            let limit = range.end - if self_closing { 2 } else { 1 };
            let first = self.tags.partition_point(|t| t.range.start < range.start);
            let last = self.tags.partition_point(|t| t.range.start < range.end);
            element.attrs = attributes::groups(self.src, starts, limit, &self.tags[first..last]);
        }
        Ok(element)
    }

    /// Find a full closing name so a string like `</scripted>` cannot end JS.
    fn body_length(&self, open: &Element) -> Result<usize, Error> {
        let close = format!("</{}", open.name);
        self.masked[open.range.end..]
            .windows(close.len() + 1)
            .position(|window| {
                let (prefix, rest) = window.split_at(close.len());
                prefix.eq_ignore_ascii_case(close.as_bytes())
                    && (rest[0] == b'>' || rest[0].is_ascii_whitespace())
            })
            .ok_or_else(|| {
                Error::new(
                    open.range.start,
                    format!("missing closing tag for {}", open.name),
                )
            })
    }

    /// Consume raw text and verify the closing tag with the XML reader.
    fn consume_raw(&self, reader: &mut Reader<&[u8]>, open: &Element) -> Result<(), Error> {
        let skip = self.body_length(open)?;
        reader.stream().consume(skip);
        match reader.read_event() {
            Ok(Event::End(e)) if e.name().as_ref().eq_ignore_ascii_case(open.name.as_bytes()) => {
                Ok(())
            }
            _ => Err(Error::new(open.range.end + skip, "invalid closing tag")),
        }
    }

    /// A preformatted block can contain markup. Only an actual end event
    /// closes it, never a lookalike in a comment, attribute or script.
    fn consume_pre(&self, reader: &mut Reader<&[u8]>, open: &Element) -> Result<(), Error> {
        let mut depth = 1;
        while depth > 0 {
            let start = reader.buffer_position() as usize;
            match reader
                .read_event()
                .map_err(|e| Error::new(start, format!("HTML: {e}")))?
            {
                Event::Start(node) => {
                    let name = String::from_utf8_lossy(node.name().as_ref()).to_ascii_lowercase();
                    if name == "pre" {
                        depth += 1;
                    } else if SENSITIVE.contains(&name.as_str()) {
                        let range = start..reader.buffer_position() as usize;
                        self.consume_raw(reader, &Element::new(range, Shape::Sensitive, name))?;
                    }
                }
                Event::End(node) if node.name().as_ref().eq_ignore_ascii_case(b"pre") => depth -= 1,
                Event::Eof => {
                    return Err(Error::new(open.range.start, "missing closing tag for pre"));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Represent protected contents and their closing tag as a single verbatim region.
    fn protected_body(&self, reader: &mut Reader<&[u8]>, open: &Element) -> Result<Element, Error> {
        let start = open.range.end;
        if open.name == "pre" {
            self.consume_pre(reader, open)?;
        } else {
            self.consume_raw(reader, open)?;
        }
        Ok(Element::new(
            start..reader.buffer_position() as usize,
            Shape::Protected,
            open.name.clone(),
        ))
    }
}

/// Convert the projected document into ordered HTML regions. Text and
/// entities remain in the gaps so inline whitespace can be preserved.
pub(crate) fn elements(src: &str, tags: &[Tag<'_>]) -> Result<Vec<Element>, Error> {
    let projection = Projection::new(src, tags);
    let mut reader = projection.reader();
    let mut result = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader
            .read_event()
            .map_err(|e| Error::new(start, format!("HTML: {e}")))?;
        let range = start..reader.buffer_position() as usize;
        let element = match event {
            Event::Eof => break,
            Event::Text(_) | Event::GeneralRef(_) => continue,
            Event::Start(node) => projection.opening(&node, range, false)?,
            Event::Empty(node) => projection.empty(&node, range)?,
            Event::End(node) => Element::new(
                range,
                Shape::Close,
                String::from_utf8_lossy(node.name().as_ref()).to_ascii_lowercase(),
            ),
            _ => Element::new(range, Shape::Protected, String::new()),
        };
        if element.shape == Shape::Sensitive {
            let body = projection.protected_body(&mut reader, &element)?;
            result.push(element);
            result.push(body);
        } else {
            result.push(element);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::tags;

    /// A Unicode BOM and multibyte template text must not shift HTML offsets.
    #[test]
    fn projection_keeps_offsets() {
        let src = "\u{feff}é{{ \"<i>\" }}<p title=\"{{ café }}\">x</p>";
        let tags = tags(src);
        let masked = Projection::new(src, &tags);
        assert_eq!(masked.masked.len(), src.len());
        let items = elements(src, &tags).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(&src[items[0].attrs[0].clone()], "title=\"{{ café }}\"");
        assert!(!contains_tag(&items, &tags[0]));
        assert!(contains_tag(&items, &tags[1]));
    }

    /// Opening tags, void elements and explicit self-closing tags affect depth differently.
    #[test]
    fn html_shapes() {
        let events = elements("<DIV><br><span/><img src=x>&amp;</div>", &[]).unwrap();
        let shapes: Vec<_> = events.iter().map(|e| e.shape).collect();
        assert_eq!(
            shapes,
            [
                Shape::Open,
                Shape::Empty,
                Shape::Empty,
                Shape::Empty,
                Shape::Close
            ]
        );
        assert!(events[0].block());
        assert!(!events[1].block());
    }

    /// Protect all content up to the exact case-insensitive closing name.
    #[test]
    fn sensitive_body_is_opaque() {
        let src = "<script>if (a < b) s='</scripted>';</SCRIPT ><p></p>";
        let events = elements(src, &[]).unwrap();
        assert_eq!(events[1].shape, Shape::Protected);
        assert_eq!(
            &src[events[1].range.clone()],
            "if (a < b) s='</scripted>';</SCRIPT >"
        );
        assert_eq!(events[2].name, "p");
    }

    /// Reject a malformed closing tag even when its initial name matches.
    #[test]
    fn invalid_sensitive_close() {
        let src = "<style>π</style wrong>";
        let error = elements(src, &[]).err().unwrap();
        assert_eq!(error.offset, "<style>π".len());
        assert_eq!(error.message, "invalid closing tag");
    }

    /// A projected attribute can only be used within the corresponding opening tag.
    #[test]
    fn mismatched_attribute_range() {
        let projection = Projection::new("<a href='x'>", &[]);
        let mut reader = projection.reader();
        let Event::Start(node) = reader.read_event().unwrap() else {
            panic!("expected opening tag");
        };
        let error = projection.attribute_positions(&node, &(0..2)).unwrap_err();
        assert_eq!(error.message, "invalid attribute location");
    }

    /// Self-closing sensitive elements have no following body to consume.
    #[test]
    fn self_closing_script() {
        let events = elements("<script src='x'/><p></p>", &[]).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[1].shape, Shape::Open);
    }

    /// Malformed markup carries the offset of the relevant opening tag.
    #[test]
    fn malformed_regions() {
        for src in ["π<pre>missing", "π<!-- unfinished", "π<p class=>"] {
            let err = elements(src, &[]).err().expect(src);
            assert_eq!(err.offset, "π".len(), "{src}");
        }
    }
}
