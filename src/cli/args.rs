//! Parse OS arguments without touching the filesystem or process streams.
use std::{ffi::OsString, path::PathBuf};

/// An invocation can request information without providing a template.
#[derive(Debug)]
pub enum Command {
    /// Print usage without opening any input files.
    Help,
    /// Print the package version and exit.
    Version,
    /// Run one validated invocation.
    Run(Args),
}

/// Exactly one output mode can be active.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// Write one formatted source to stdout.
    #[default]
    Print,
    /// Stage changes until every input has passed validation.
    Write,
    /// Report files that would change.
    Check,
    /// Check Askama syntax without applying a style.
    Syntax,
    /// Emit semantic token ranges for a single source.
    Highlight,
}

/// Parsed input paths and formatting options before directory expansion.
#[derive(Debug, Default)]
pub struct Args {
    /// Requested output or validation operation.
    pub mode: Mode,
    /// Unexpanded file and directory arguments in command-line order.
    pub paths: Vec<PathBuf>,
    /// Read the only source from the standard input stream.
    pub stdin: bool,
    /// Optional path for configuration discovery and editor diagnostics.
    pub stdin_path: Option<PathBuf>,
    /// Preserve literal HTML and limit edits to template tags.
    pub askama_only: bool,
    /// Optional settings file to use instead of per-file discovery.
    pub config: Option<PathBuf>,
}

impl Args {
    /// Record a mode while rejecting duplicates and incompatible actions.
    fn set_mode(&mut self, mode: Mode) -> Result<(), String> {
        if self.mode != Mode::Print {
            return Err("select only one output mode".into());
        }
        self.mode = mode;
        Ok(())
    }

    /// Consume a single argument and, for value-taking flags, its next argument.
    fn option(
        &mut self,
        arg: OsString,
        rest: &mut impl Iterator<Item = OsString>,
    ) -> Result<(), String> {
        let mut value = || {
            rest.next()
                .ok_or_else(|| format!("{} requires a value", arg.to_string_lossy()))
        };
        match arg.to_str() {
            Some("--write") => self.set_mode(Mode::Write)?,
            Some("--check") => self.set_mode(Mode::Check)?,
            Some("--syntax-only") => self.set_mode(Mode::Syntax)?,
            Some("--highlight") => self.set_mode(Mode::Highlight)?,
            Some("--askama-only") => self.askama_only = true,
            Some("--config") if self.config.is_some() => {
                return Err("--config may only be specified once".into());
            }
            Some("--config") => self.config = Some(value()?.into()),
            Some("--stdin-filepath") => self.stdin_path = Some(value()?.into()),
            Some("--stdin" | "-") if self.stdin => {
                return Err("stdin may only be specified once".into());
            }
            Some("--stdin" | "-") => self.stdin = true,
            Some(s) if s.starts_with('-') => {
                return Err(format!("unknown option {s}. Use --help for usage."));
            }
            _ => self.paths.push(arg.into()),
        }
        Ok(())
    }

    /// Reject combinations that would ignore input or attempt to replace stdin.
    fn validate(&self) -> Result<(), String> {
        if self.stdin && (!self.paths.is_empty() || self.mode == Mode::Write) {
            return Err("stdin must be the only input and cannot be used with --write".into());
        }
        if self.stdin_path.is_some() && !self.stdin {
            return Err("--stdin-filepath requires --stdin or -".into());
        }
        if self.askama_only && matches!(self.mode, Mode::Syntax | Mode::Highlight) {
            return Err("--askama-only requires a formatting mode".into());
        }
        if !self.stdin && self.paths.is_empty() {
            return Err("no input files. Use --help for usage.".into());
        }
        Ok(())
    }
}

/// Parse arguments after the program name. Paths after -- are always literal.
pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Command, String> {
    let mut result = Args::default();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(Command::Help),
            Some("-V" | "--version") => return Ok(Command::Version),
            Some("--") => {
                result.paths.extend(args.map(PathBuf::from));
                break;
            }
            _ => result.option(arg, &mut args)?,
        }
    }
    result.validate()?;
    Ok(Command::Run(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse test arguments without changing global process state.
    fn request(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(OsString::from))
    }

    /// Help and version are terminal actions that need no source.
    #[test]
    fn informational_commands() {
        for arg in ["-h", "--help"] {
            assert!(matches!(request(&[arg]), Ok(Command::Help)));
        }
        for arg in ["-V", "--version"] {
            assert!(matches!(request(&[arg]), Ok(Command::Version)));
        }
    }

    /// Literal paths following the option terminator can resemble flags.
    #[test]
    fn literal_paths() {
        let Command::Run(args) = request(&["--check", "--", "--write", "-"]).unwrap() else {
            panic!()
        };
        assert_eq!(args.mode, Mode::Check);
        assert_eq!(args.paths, [PathBuf::from("--write"), PathBuf::from("-")]);
        assert!(!args.stdin);
    }

    /// Both stdin aliases carry the file name used for config discovery.
    #[test]
    fn stdin_metadata() {
        for flag in ["--stdin", "-"] {
            let Command::Run(args) =
                request(&[flag, "--askama-only", "--stdin-filepath", "page.html"]).unwrap()
            else {
                panic!()
            };
            assert!(args.stdin && args.askama_only);
            assert_eq!(args.stdin_path, Some("page.html".into()));
            assert!(args.config.is_none());
        }
    }

    /// Parse config paths even if the files have not been created.
    #[test]
    fn defers_config_io() {
        let Command::Run(args) = request(&["--config", "missing.toml", "index.html"]).unwrap()
        else {
            panic!()
        };
        assert_eq!(args.config, Some("missing.toml".into()));
    }

    /// Detect missing values, multiple modes, mixed inputs and contradictory settings.
    #[test]
    fn conflicting_arguments() {
        let cases: &[&[&str]] = &[
            &[],
            &["--config"],
            &["--unknown"],
            &["--write", "-"],
            &["--check", "--write", "x"],
            &["-", "--stdin"],
            &["-", "page.html"],
            &["--stdin-filepath", "page.html", "x"],
            &["--syntax-only", "--askama-only", "x"],
            &["--highlight", "--askama-only", "x"],
            &["--config", "a.toml", "--config", "b.toml", "x"],
        ];
        for case in cases {
            assert!(request(case).is_err(), "{case:?}");
        }
    }
}
