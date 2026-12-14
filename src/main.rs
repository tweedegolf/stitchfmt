#![warn(clippy::missing_docs_in_private_items)]
//! Command-line entry point for Stitchfmt.
mod cli;

use cli::args::{self, Command};
use std::{
    env,
    io::{self, Write},
    process::ExitCode,
};

/// Usage text for the two help flags.
const HELP: &str = "\
stitchfmt [OPTIONS] <FILE... | - | --stdin>

Format one Askama HTML template to stdout by default.

  --write                 Update changed files in place
  --check                 Report paths needing formatting (exit 1)
  --syntax-only           Validate Askama syntax without formatting
  --highlight             Emit JSON highlighting ranges in UTF-8 bytes
  --askama-only           Leave HTML and text unchanged
  --config PATH           Read settings from this TOML file
  --stdin, -              Read one UTF-8 template from stdin
  --stdin-filepath PATH   Use this path for stdin diagnostics and settings
  -h, --help              Show this help
  -V, --version           Show the version

Directories are searched recursively for .html files. Errors exit with code 2.";

/// Dispatch informational commands before opening any template files.
fn run() -> Result<u8, String> {
    match args::parse(env::args_os().skip(1))? {
        Command::Help => writeln!(io::stdout().lock(), "{HELP}"),
        Command::Version => writeln!(
            io::stdout().lock(),
            "stitchfmt {}",
            env!("CARGO_PKG_VERSION")
        ),
        Command::Run(args) => return cli::execute(args),
    }
    .map_err(|e| e.to_string())?;
    Ok(0)
}

/// Send operational errors to stderr with the same status as invalid syntax.
fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("stitchfmt: {error}");
            ExitCode::from(2)
        }
    }
}
