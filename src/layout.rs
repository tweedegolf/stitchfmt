//! Interleave HTML and template regions without modifying their contents.
use crate::{
    Error, FormatOptions,
    config::MAX_INDENT,
    html::{Element, Shape, contains_tag, elements},
    tags::{Tag, tags},
    validate,
};

/// A top-level source region with independent HTML or Askama depth.
#[derive(Clone, Copy)]
enum Item<'a> {
    /// HTML region including any embedded template attributes.
    Html(&'a Element),
    /// Template tag outside HTML tags and protected bodies.
    Template(&'a Tag<'a>),
}

impl Item<'_> {
    /// Return the change in depth for the corresponding language.
    fn depth(self) -> i32 {
        match self {
            Self::Html(e) => match e.shape {
                Shape::Open => 1,
                Shape::Close => -1,
                _ => 0,
            },
            Self::Template(t) => t.depth_change(),
        }
    }

    /// Branches align with the enclosing control statement.
    fn branch(self) -> bool {
        matches!(self, Self::Template(t) if matches!(t.keyword(), "else" | "elif" | "when" | "endwhen"))
    }

    /// Only HTML supplies intrinsic block layout. Template blocks inherit it.
    fn block(self) -> bool {
        matches!(self, Self::Html(e) if e.block())
    }

    /// Locate this item in the source after the Askama pass.
    fn range(self) -> std::ops::Range<usize> {
        match self {
            Self::Html(e) => e.range.clone(),
            Self::Template(t) => t.range.clone(),
        }
    }
}

/// A control block containing block-level HTML gets its own lines. An
/// inline branch such as `<p>{% if ok %}yes{% endif %}</p>` stays inline.
fn block_items(items: &[Item<'_>]) -> Vec<bool> {
    let mut blocks: Vec<_> = items.iter().map(|item| item.block()).collect();
    let mut stack = Vec::new();
    let mut count = 0;
    for (i, &item) in items.iter().enumerate() {
        if item.block() {
            count += 1;
        }
        if let Item::Template(t) = item {
            match t.depth_change() {
                1 => stack.push((i, count)),
                -1 => {
                    if let Some((start, before)) = stack.pop() {
                        blocks[start] = count > before;
                        blocks[i] = count > before;
                    }
                }
                _ if item.branch() => blocks[i] = true,
                _ => {}
            }
        }
    }
    blocks
}

/// Keep the first line attached to the preceding item. Indent later text
/// lines as content and the final whitespace-only line for the next item.
fn multiline(out: &mut String, text: &str, content_indent: usize, next_indent: usize) {
    for (i, line) in text.split_inclusive('\n').enumerate() {
        if i == 0 {
            out.push_str(line);
            continue;
        }
        let body = line.trim_start_matches([' ', '\t']);
        if !body.trim_ascii().is_empty() {
            out.push_str(&" ".repeat(content_indent));
        } else if !body.ends_with('\n') {
            out.push_str(&" ".repeat(next_indent));
        }
        out.push_str(body);
    }
    if text.ends_with('\n') {
        out.push_str(&" ".repeat(next_indent));
    }
}

/// Only split whitespace between block items. Preserve inline prose.
fn gap(
    out: &mut String,
    text: &str,
    content_indent: usize,
    next_indent: usize,
    split: bool,
    newline: &str,
) {
    if text.contains('\n') {
        multiline(out, text, content_indent, next_indent);
    } else if text.trim_ascii().is_empty() && (split || out.is_empty()) {
        if split {
            out.push_str(newline);
        }
        out.push_str(&" ".repeat(next_indent));
    } else {
        out.push_str(text);
    }
}

/// Merge disjoint source regions, skipping template tags inside HTML attributes.
fn items<'a>(html: &'a [Element], template: &'a [Tag<'a>]) -> Vec<Item<'a>> {
    let mut result: Vec<_> = html.iter().map(Item::Html).collect();
    result.extend(
        template
            .iter()
            .filter(|tag| !contains_tag(html, tag))
            .map(Item::Template),
    );
    result.sort_by_key(|item| item.range().start);
    result
}

/// Avoid separating empty pairs or inserting whitespace into protected bodies.
fn split_before(items: &[Item<'_>], blocks: &[bool], i: usize) -> bool {
    i > 0
        && blocks[i - 1]
        && blocks[i]
        && !(items[i - 1].depth() > 0 && items[i].depth() < 0)
        && !matches!(items[i], Item::Html(e) if e.shape == Shape::Protected)
}

/// HTML elements and template blocks can cross each other's boundaries.
#[derive(Default)]
struct Depth {
    /// Unclosed non-void HTML elements.
    html: i32,
    /// Open Askama blocks outside HTML tags.
    template: i32,
}

impl Depth {
    /// Compute content and item columns before consuming an event.
    fn indents(&self, item: Item<'_>, width: usize) -> (usize, usize) {
        let content = self.html + self.template;
        let level = content + item.depth().min(0) - i32::from(item.branch());
        let spaces = |n: i32| (n.max(0) as usize).saturating_mul(width).min(MAX_INDENT);
        (spaces(content), spaces(level))
    }

    /// Clamp unmatched closing tags in fragments without affecting the other language.
    fn advance(&mut self, item: Item<'_>) {
        let depth = match item {
            Item::Html(_) => &mut self.html,
            Item::Template(_) => &mut self.template,
        };
        *depth = (*depth + item.depth()).max(0);
    }
}

/// Measure the output incrementally so a long line of inline tags is scanned once.
#[derive(Default)]
struct Column {
    /// Bytes already accounted for in the output.
    measured: usize,
    /// Unicode characters since the most recent line break.
    chars: usize,
}

impl Column {
    /// Advance over the bytes added since the previous opening tag.
    fn at(&mut self, out: &str) -> usize {
        let added = &out[self.measured..];
        self.measured = out.len();
        self.chars = match added.rsplit_once('\n') {
            Some((_, tail)) => tail.chars().count(),
            None => self.chars + added.chars().count(),
        };
        self.chars
    }
}

/// Rewrite inter-item whitespace and opening tags in source order.
fn render(src: &str, items: &[Item<'_>], options: &FormatOptions) -> String {
    let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::with_capacity(src.len());
    let mut depth = Depth::default();
    let mut column = Column::default();
    let blocks = block_items(items);
    let mut pos = 0;
    for (i, &item) in items.iter().enumerate() {
        let range = item.range();
        let (content, indent) = depth.indents(item, options.indent_width);
        let split = split_before(items, &blocks, i);
        gap(
            &mut out,
            &src[pos..range.start],
            content,
            indent,
            split,
            newline,
        );
        match item {
            Item::Html(e) => {
                let col = column.at(&out);
                out.push_str(&e.render(src, col, indent, newline, options));
            }
            Item::Template(t) => out.push_str(&src[t.range.clone()]),
        }
        depth.advance(item);
        pos = range.end;
    }
    out.push_str(&src[pos..]);
    out
}

/// HTML indentation may change literal nodes but must never edit template tags.
fn check_layout(src: &str, template: &[Tag<'_>], out: &str) -> Result<(), Error> {
    if out == src {
        return Ok(());
    }
    validate(out)?;
    let original = template.iter().map(|t| &src[t.range.clone()]);
    if !original.eq(tags(out).iter().map(|t| &out[t.range.clone()])) {
        return Err(Error::new(0, "HTML formatting would change template tags"));
    }
    Ok(())
}

/// Apply and verify HTML layout to a template whose tags are already formatted.
pub(crate) fn layout(src: &str, options: &FormatOptions) -> Result<String, Error> {
    let template = tags(src);
    let html = elements(src, &template)?;
    let out = render(src, &items(&html, &template), options);
    check_layout(src, &template, &out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Repeated calls account for multibyte additions and line breaks exactly once.
    #[test]
    fn incremental_column() {
        let mut column = Column::default();
        for (text, expected) in [("é", 1), ("é😊", 2), ("é😊", 2), ("é😊\r\nα", 1)] {
            assert_eq!(column.at(text), expected);
        }
    }

    /// Deeply nested input still tracks levels after reaching the indentation limit.
    #[test]
    fn indentation_limit() {
        let html = elements("</p>", &[]).unwrap();
        let close = Item::Html(&html[0]);
        let mut depth = Depth {
            html: MAX_INDENT as i32 / 2 + 1,
            template: 0,
        };
        assert_eq!(depth.indents(close, 2), (MAX_INDENT, MAX_INDENT));
        depth.advance(close);
        assert_eq!(depth.indents(close, 2), (MAX_INDENT, MAX_INDENT - 2));
    }

    /// Each embedded template expression is emitted exactly once.
    #[test]
    fn attribute_tags_are_not_separate_items() {
        let src = r#"<p title="{{ x }}">{{ y }}</p>"#;
        let template = tags(src);
        let html = elements(src, &template).unwrap();
        let regions: Vec<_> = items(&html, &template)
            .iter()
            .map(|i| &src[i.range()])
            .collect();
        assert_eq!(regions, [r#"<p title="{{ x }}">"#, "{{ y }}", "</p>"]);
    }

    /// Only control blocks with block-level children inherit block layout.
    #[test]
    fn block_layout_depends_on_children() {
        for (name, expected) in [("div", true), ("span", false)] {
            let src = format!("{{% if ok %}}<{name}>hi</{name}>{{% endif %}}");
            let template = tags(&src);
            let html = elements(&src, &template).unwrap();
            assert_eq!(block_items(&items(&html, &template)), vec![expected; 4]);
        }
    }

    /// Template and HTML closing events affect their own counters only.
    #[test]
    fn crossing_scopes() {
        let src = "{% if a %}<s>{% endif %}x{% if a %}</s>{% endif %}";
        let template = tags(src);
        let html = elements(src, &template).unwrap();
        let mut depth = Depth::default();
        let levels: Vec<_> = items(&html, &template)
            .iter()
            .map(|&item| {
                depth.advance(item);
                (depth.html, depth.template)
            })
            .collect();
        assert_eq!(levels, [(0, 1), (1, 1), (1, 0), (1, 1), (0, 1), (0, 0)]);
    }

    /// Branch keywords outdent without consuming the surrounding block.
    #[test]
    fn branch_columns() {
        let mut depth = Depth {
            html: 1,
            template: 1,
        };
        let template = tags("{% else %}");
        let branch = Item::Template(&template[0]);
        assert_eq!(depth.indents(branch, 4), (8, 4));
        depth.advance(branch);
        assert_eq!(depth.template, 1);
    }

    /// Preserve CRLF, inline spacing and blank lines while reindenting prose.
    #[test]
    fn multiline_indentation() {
        let mut out = String::new();
        multiline(&mut out, "inline  text\r\n \r\n   more\r\n   ", 4, 2);
        assert_eq!(out, "inline  text\r\n\r\n    more\r\n  ");
    }

    /// A close without a matching opening tag in a fragment must not underflow.
    #[test]
    fn unmatched_html_close() {
        assert_eq!(
            layout("</div>\n<p>text</p>", &FormatOptions::default()).unwrap(),
            "</div>\n<p>text</p>"
        );
    }

    /// Revalidation catches syntactically valid but unintended tag edits.
    #[test]
    fn rejects_changed_template_tokens() {
        let src = "<p>{{ x }}</p>";
        let template = tags(src);
        assert!(check_layout(src, &template, "<p>{{ y }}</p>").is_err());
        assert!(check_layout(src, &template, "{{").is_err());
        assert!(check_layout(src, &template, "  <p>{{ x }}</p>").is_ok());
    }
}
