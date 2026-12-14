//! Apply one command to the entire input set, staging writes until validation succeeds.
pub mod args;
mod files;

use args::{Args, Mode};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use stitchfmt::{FormatOptions, format_askama, format_with_options, highlight, validate};

/// Serialize fixed category names and numeric byte ranges directly to the writer.
fn print_highlights(out: &mut impl Write, source: &str) -> io::Result<()> {
    write!(out, "[")?;
    for (i, h) in highlight(source).iter().enumerate() {
        if i > 0 {
            write!(out, ",")?;
        }
        // The only strings in the protocol are fixed enum names.
        write!(
            out,
            r#"{{"start":{},"end":{},"kind":"{}"}}"#,
            h.range.start,
            h.range.end,
            h.kind.as_str()
        )?;
    }
    writeln!(out, "]")
}

/// A buffer's display path also anchors settings discovery.
enum Input {
    /// A buffer with a diagnostic path that need not exist.
    Stdin(PathBuf),
    /// A disk file eligible for in-place replacement.
    File(PathBuf),
}

impl Input {
    /// Expand all input paths and enforce single-buffer output modes.
    fn resolve(args: Args) -> Result<Vec<Self>, String> {
        if args.stdin {
            return Ok(vec![Self::Stdin(
                args.stdin_path.unwrap_or_else(|| "<stdin>".into()),
            )]);
        }
        let files = files::expand(args.paths)?;
        if files.len() > 1 && matches!(args.mode, Mode::Print | Mode::Highlight) {
            return Err("use --check, --syntax-only or --write for multiple files".into());
        }
        Ok(files.into_iter().map(Self::File).collect())
    }

    /// Get the path used in diagnostics, including for unsaved editor buffers.
    fn path(&self) -> &Path {
        match self {
            Self::Stdin(p) | Self::File(p) => p,
        }
    }

    /// Read one source as UTF-8, preserving the path on I/O failures.
    fn read(&self) -> Result<String, String> {
        let result = match self {
            Self::File(path) => fs::read_to_string(path),
            Self::Stdin(_) => io::read_to_string(io::stdin().lock()),
        };
        result.map_err(|e| format!("{}: {e}", self.path().display()))
    }
}

/// Collect changes separately from diagnostics so a later error cancels writes.
#[derive(Default)]
struct Batch {
    /// Replacements held until the complete input set has been checked.
    writes: Vec<files::Change>,
    /// At least one check found a style difference.
    changed: bool,
    /// At least one template failed to parse or format.
    failed: bool,
}

impl Batch {
    /// Handle one successfully formatted buffer according to the requested mode.
    fn accept(
        &mut self,
        mode: Mode,
        path: &Path,
        source: &str,
        out: String,
        stdout: &mut impl Write,
    ) -> io::Result<()> {
        match mode {
            Mode::Print => stdout.write_all(out.as_bytes())?,
            Mode::Check if out != source => {
                writeln!(stdout, "{}", path.display())?;
                self.changed = true;
            }
            Mode::Write if out != source => self.writes.push(files::Change {
                path: path.to_owned(),
                original: source.to_owned(),
                formatted: out,
            }),
            _ => {}
        }
        Ok(())
    }

    /// Errors take precedence over differences. Replace files only after all inputs pass.
    fn finish(self) -> Result<u8, String> {
        if self.failed {
            return Ok(2);
        }
        files::replace_all(&self.writes)?;
        Ok(u8::from(self.changed))
    }
}

/// Report a single template diagnostic using character positions.
fn diagnostic(path: &Path, src: &str, error: stitchfmt::Error) -> String {
    let (line, col) = error.location(src);
    format!("{}:{line}:{col}: {error}", path.display())
}

/// Options shared by all inputs in one invocation.
struct Job {
    /// Output policy applied to each buffer.
    mode: Mode,
    /// Skip HTML layout for text templates.
    askama_only: bool,
    /// Fixed style when supplied, otherwise discover a style per file.
    options: Option<FormatOptions>,
}

impl Job {
    /// Discover a style for this path only when the user omitted an explicit one.
    fn options_for(&self, path: &Path) -> Result<FormatOptions, String> {
        match self.options {
            Some(options) => Ok(options),
            None => files::discover(path),
        }
    }

    /// Handle one buffer. Template errors are accumulated so later inputs
    /// still get diagnostics, while I/O and configuration failures stop the job.
    fn process(
        &self,
        path: &Path,
        src: &str,
        batch: &mut Batch,
        stdout: &mut impl Write,
    ) -> Result<(), String> {
        let result = match self.mode {
            Mode::Highlight => return print_highlights(stdout, src).map_err(|e| e.to_string()),
            Mode::Syntax => validate(src).map(|_| None),
            _ => {
                let options = self.options_for(path)?;
                let format = if self.askama_only {
                    format_askama
                } else {
                    format_with_options
                };
                format(src, &options).map(Some)
            }
        };
        match result {
            Err(error) => {
                eprintln!("{}", diagnostic(path, src, error));
                batch.failed = true;
            }
            Ok(Some(out)) => batch
                .accept(self.mode, path, src, out, stdout)
                .map_err(|e| e.to_string())?,
            Ok(None) => {}
        }
        Ok(())
    }
}

/// Process files in deterministic order and return the CLI exit status.
pub fn execute(args: Args) -> Result<u8, String> {
    let job = Job {
        mode: args.mode,
        askama_only: args.askama_only,
        options: args
            .config
            .as_deref()
            .map(files::read_options)
            .transpose()?,
    };
    let mut batch = Batch::default();
    let mut stdout = io::stdout().lock();
    for input in Input::resolve(args)? {
        job.process(input.path(), &input.read()?, &mut batch, &mut stdout)?;
    }
    // A template without a final newline may still be in the line buffer.
    stdout.flush().map_err(|e| e.to_string())?;
    batch.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The single-buffer modes cannot concatenate the results of several inputs.
    #[test]
    fn restrict_multiple_inputs() {
        for mode in [Mode::Print, Mode::Highlight] {
            let args = Args {
                mode,
                paths: vec!["one.html".into(), "two.html".into()],
                ..Args::default()
            };
            assert!(Input::resolve(args).is_err());
        }
    }

    /// Untitled buffers have a useful default path in diagnostics.
    #[test]
    fn stdin_label() {
        let args = Args {
            stdin: true,
            ..Args::default()
        };
        let sources = Input::resolve(args).unwrap();
        assert_eq!(sources[0].path(), Path::new("<stdin>"));
    }

    /// A check reports changed paths exactly once and leaves clean files silent.
    #[test]
    fn check_records_changes() {
        let mut batch = Batch::default();
        let mut output = Vec::new();
        for (path, text) in [("dirty", "new"), ("clean", "old")] {
            batch
                .accept(
                    Mode::Check,
                    Path::new(path),
                    "old",
                    text.into(),
                    &mut output,
                )
                .unwrap();
        }
        assert_eq!(output, b"dirty\n");
        assert_eq!(batch.finish().unwrap(), 1);
    }

    /// Diagnostics override differences and discard pending replacements.
    #[test]
    fn failed_batch_never_writes() {
        let mut batch = Batch::default();
        batch
            .accept(
                Mode::Write,
                Path::new("missing.html"),
                "old",
                "new".into(),
                &mut io::sink(),
            )
            .unwrap();
        assert_eq!(batch.writes.len(), 1);
        batch.failed = true;
        batch.changed = true;
        assert_eq!(batch.finish().unwrap(), 2);
    }

    /// Failed file replacements report the target path.
    #[test]
    fn write_failure_reports_path() {
        let batch = Batch {
            writes: vec![files::Change {
                path: "Cargo.toml/unreachable.html".into(),
                original: "old".into(),
                formatted: "new".into(),
            }],
            ..Default::default()
        };
        assert!(batch.finish().unwrap_err().contains("unreachable.html"));
    }

    /// JSON for plain text needs no syntax spans.
    #[test]
    fn empty_highlights_are_valid_json() {
        let mut bytes = Vec::new();
        print_highlights(&mut bytes, "<p>Text</p>").unwrap();
        assert_eq!(bytes, b"[]\n");
    }

    /// A closed output stream must not silently truncate the JSON array.
    #[test]
    fn highlight_write_errors_propagate() {
        assert!(print_highlights(&mut &mut [0u8; 2][..], "{{x}}").is_err());
    }

    /// Output failures must abort either stdout mode, even for valid input.
    #[test]
    fn process_propagates_output_errors() {
        for mode in [Mode::Print, Mode::Highlight, Mode::Check] {
            let job = Job {
                mode,
                askama_only: false,
                options: Some(FormatOptions::default()),
            };
            let mut batch = Batch::default();
            let mut sink = &mut [0u8; 1][..];
            assert!(
                job.process(Path::new("x.html"), "{{x}}", &mut batch, &mut sink)
                    .is_err()
            );
        }
    }

    /// Error columns are Unicode character counts, not byte offsets.
    #[test]
    fn diagnostic_prefix() {
        let error = stitchfmt::Error {
            offset: 6,
            message: "test".into(),
        };
        assert_eq!(
            diagnostic(Path::new("page.html"), "a\n😊", error),
            "page.html:2:2: test"
        );
    }
}
