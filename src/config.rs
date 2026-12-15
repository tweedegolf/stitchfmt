//! Translate TOML into typed layout choices before either formatting pass runs.
use std::str::FromStr;
use toml::{Table, Value};

/// Bound generated whitespace even for deeply nested or unbalanced HTML.
pub(crate) const MAX_INDENT: usize = 1024;

/// Placement of attributes when an opening tag wraps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeLayout {
    /// Put every attribute on a new line one indentation level deeper.
    Indented,
    /// Keep the first attribute beside the tag name and align the rest below it.
    Aligned,
}

/// Whether to join a previously wrapped opening tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeWrapping {
    /// Join groups that fit the target width.
    Fit,
    /// Keep multiline groups even when they would fit on one line.
    Preserve,
}

/// Policy for the outer quotes of HTML attribute values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeQuotes {
    /// Prefer double quotes unless a different delimiter avoids escaping.
    AvoidEscapes,
    /// Keep the original delimiter.
    Preserve,
}

/// Treatment of existing line breaks inside a template tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskamaTagLayout {
    /// Join whitespace between tokens without changing quoted literals.
    SingleLine,
    /// Retain the original multiline gaps.
    Preserve,
}

/// Whitespace around a filter pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterSpacing {
    /// Omit spaces around filter pipes.
    Compact,
    /// Add a space on each side of a filter pipe.
    Spaced,
}

/// Whitespace around `=` in macro defaults and named arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamedArgumentSpacing {
    /// Omit spaces around `=` inside parentheses.
    Compact,
    /// Add a space on each side, like an assignment.
    Spaced,
}

/// Complete settings, resolved independently of filesystem discovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions {
    /// Soft line width for opening HTML tags, measured in characters.
    pub print_width: usize,
    /// Spaces per nesting level, from 1 through 64.
    pub indent_width: usize,
    /// Placement of wrapped attributes.
    pub attribute_layout: AttributeLayout,
    /// Policy for rejoining multiline attributes.
    pub attribute_wrapping: AttributeWrapping,
    /// Put the closing bracket on the final attribute line when enabled.
    pub closing_bracket_same_line: bool,
    /// Selection of outer attribute quotes.
    pub attribute_quotes: AttributeQuotes,
    /// Treatment of line breaks between Askama tokens.
    pub askama_tag_layout: AskamaTagLayout,
    /// Whitespace around filter pipes.
    pub filter_spacing: FilterSpacing,
    /// Whitespace around `=` in macro defaults and named arguments.
    pub named_argument_spacing: NamedArgumentSpacing,
}

impl Default for FormatOptions {
    /// Supply the defaults for all settings omitted from a project file.
    fn default() -> Self {
        Self {
            print_width: 140,
            indent_width: 2,
            attribute_layout: AttributeLayout::Indented,
            attribute_wrapping: AttributeWrapping::Fit,
            closing_bracket_same_line: true,
            attribute_quotes: AttributeQuotes::AvoidEscapes,
            askama_tag_layout: AskamaTagLayout::SingleLine,
            filter_spacing: FilterSpacing::Compact,
            named_argument_spacing: NamedArgumentSpacing::Spaced,
        }
    }
}

/// Parse an integer setting without truncating negative or oversized values.
fn width(key: &str, value: &Value) -> Result<usize, String> {
    value
        .as_integer()
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| format!("{key} must be a positive integer"))
}

/// Decode a named choice, listing all supported values in diagnostics.
fn choice<T: Copy>(key: &str, value: &Value, choices: &[(&str, T)]) -> Result<T, String> {
    for &(name, setting) in choices {
        if value.as_str() == Some(name) {
            return Ok(setting);
        }
    }
    let names = choices
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!("invalid value for {key}, expected one of {names}"))
}

/// Placement names accepted by the TOML reader.
const LAYOUTS: &[(&str, AttributeLayout)] = &[
    ("indented", AttributeLayout::Indented),
    ("aligned", AttributeLayout::Aligned),
];
/// Policies for retaining existing attribute line breaks.
const WRAPPING: &[(&str, AttributeWrapping)] = &[
    ("fit", AttributeWrapping::Fit),
    ("preserve", AttributeWrapping::Preserve),
];
/// Policies for choosing HTML attribute delimiters.
const QUOTES: &[(&str, AttributeQuotes)] = &[
    ("avoid-escapes", AttributeQuotes::AvoidEscapes),
    ("preserve", AttributeQuotes::Preserve),
];
/// Policies for gaps inside multiline Askama tags.
const TAG_LAYOUTS: &[(&str, AskamaTagLayout)] = &[
    ("single-line", AskamaTagLayout::SingleLine),
    ("preserve", AskamaTagLayout::Preserve),
];
/// Spacing choices for the filter operator.
const SPACING: &[(&str, FilterSpacing)] = &[
    ("compact", FilterSpacing::Compact),
    ("spaced", FilterSpacing::Spaced),
];
/// Spacing choices for `=` in macro defaults and named arguments.
const ARGUMENT_SPACING: &[(&str, NamedArgumentSpacing)] = &[
    ("compact", NamedArgumentSpacing::Compact),
    ("spaced", NamedArgumentSpacing::Spaced),
];

impl FromStr for FormatOptions {
    type Err = String;

    /// Start with the defaults and apply only the settings present in TOML.
    fn from_str(text: &str) -> Result<Self, String> {
        let table = text.parse::<Table>().map_err(|e| e.to_string())?;
        let mut options = Self::default();
        for (key, value) in table {
            options.apply(&key, &value)?;
        }
        options.validate()?;
        Ok(options)
    }
}

impl FormatOptions {
    /// Apply one explicit override, rejecting misspelled keys.
    fn apply(&mut self, key: &str, value: &Value) -> Result<(), String> {
        match key {
            "print_width" => self.print_width = width(key, value)?,
            "indent_width" => self.indent_width = width(key, value)?,
            "closing_bracket_same_line" => {
                self.closing_bracket_same_line = value
                    .as_bool()
                    .ok_or("closing_bracket_same_line must be a boolean")?
            }
            "attribute_layout" => self.attribute_layout = choice(key, value, LAYOUTS)?,
            "attribute_wrapping" => self.attribute_wrapping = choice(key, value, WRAPPING)?,
            "attribute_quotes" => self.attribute_quotes = choice(key, value, QUOTES)?,
            "askama_tag_layout" => self.askama_tag_layout = choice(key, value, TAG_LAYOUTS)?,
            "filter_spacing" => self.filter_spacing = choice(key, value, SPACING)?,
            "named_argument_spacing" => {
                self.named_argument_spacing = choice(key, value, ARGUMENT_SPACING)?
            }
            _ => return Err(format!("unknown setting {key:?}")),
        }
        Ok(())
    }

    /// Enforce identical bounds for library callers and TOML configurations.
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.print_width == 0 {
            return Err("print_width must be positive".into());
        }
        if !(1..=64).contains(&self.indent_width) {
            return Err("indent_width must be between 1 and 64".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty project file uses the documented defaults.
    #[test]
    fn empty_config() {
        let options = "".parse::<FormatOptions>().unwrap();
        assert_eq!(options, FormatOptions::default());
        assert_eq!(
            options,
            FormatOptions {
                print_width: 140,
                indent_width: 2,
                attribute_layout: AttributeLayout::Indented,
                attribute_wrapping: AttributeWrapping::Fit,
                closing_bracket_same_line: true,
                attribute_quotes: AttributeQuotes::AvoidEscapes,
                askama_tag_layout: AskamaTagLayout::SingleLine,
                filter_spacing: FilterSpacing::Compact,
                named_argument_spacing: NamedArgumentSpacing::Spaced,
            }
        );
    }

    /// Selecting a layout leaves wrapping, width and quote handling independent.
    #[test]
    fn partial_config() {
        let options = "attribute_layout='aligned'"
            .parse::<FormatOptions>()
            .unwrap();
        assert_eq!(
            options,
            FormatOptions {
                attribute_layout: AttributeLayout::Aligned,
                ..FormatOptions::default()
            }
        );
    }

    /// All nine settings can be changed together.
    #[test]
    fn all_settings() {
        let text = r#"
            print_width = 88
            indent_width = 4
            attribute_layout = "aligned"
            attribute_wrapping = "preserve"
            closing_bracket_same_line = false
            attribute_quotes = "preserve"
            askama_tag_layout = "preserve"
            filter_spacing = "spaced"
            named_argument_spacing = "compact"
        "#;
        assert_eq!(
            text.parse::<FormatOptions>().unwrap(),
            FormatOptions {
                print_width: 88,
                indent_width: 4,
                attribute_layout: AttributeLayout::Aligned,
                attribute_wrapping: AttributeWrapping::Preserve,
                closing_bracket_same_line: false,
                attribute_quotes: AttributeQuotes::Preserve,
                askama_tag_layout: AskamaTagLayout::Preserve,
                filter_spacing: FilterSpacing::Spaced,
                named_argument_spacing: NamedArgumentSpacing::Compact,
            }
        );
    }

    /// Invalid types, names and numeric bounds identify the setting to fix.
    #[test]
    fn invalid_options_identify_the_key() {
        for text in [
            "indent_width=65",
            "indent_width=-1",
            "print_width=0",
            "print_width=1.5",
            "closing_bracket_same_line=1",
            "attribute_layout='bad'",
            "filter_spacing=1",
            "named_argument_spacing='bad'",
            "typo=true",
        ] {
            let key = text.split_once('=').unwrap().0;
            assert!(
                text.parse::<FormatOptions>().unwrap_err().contains(key),
                "{text}"
            );
        }
    }

    /// The first and last supported indentation widths are inclusive.
    #[test]
    fn indentation_bounds() {
        for n in [1, 64] {
            assert_eq!(
                format!("indent_width={n}")
                    .parse::<FormatOptions>()
                    .unwrap()
                    .indent_width,
                n
            );
        }
    }
}
