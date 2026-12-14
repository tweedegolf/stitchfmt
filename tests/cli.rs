//! Exercise the built binary, including exit status and file effects.
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
};

/// Capture all three process streams and the exit status for a real invocation.
fn run(args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_stitchfmt"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

struct Temp(PathBuf);
impl Temp {
    /// Isolate concurrent cases in uniquely named temporary directories.
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("stitchfmt-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    /// Clean up fixtures on success and on panic.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const DIRTY: &str = "<div><p>{{n}}</p></div>";
const CLEAN: &str = "<div>\n  <p>{{ n }}</p>\n</div>";

/// Formatting to stdout respects the requested scope.
#[test]
fn stdin_formatting() {
    assert_eq!(run(&["-"], DIRTY).stdout, CLEAN.as_bytes());
    assert_eq!(
        run(&["--askama-only", "--stdin"], DIRTY).stdout,
        b"<div><p>{{ n }}</p></div>"
    );
}

/// Syntax checks ignore style differences, while format checks signal them.
#[test]
fn stdin_check_status() {
    assert_eq!(run(&["--check", "-"], DIRTY).status.code(), Some(1));
    assert!(run(&["--check", "-"], CLEAN).status.success());
    assert!(run(&["--syntax-only", "-"], DIRTY).status.success());
}

/// An invalid editor buffer reports its source path and line only on stderr.
#[test]
fn stdin_diagnostics() {
    let result = run(
        &["--stdin", "--stdin-filepath", "page.html"],
        "abc\n{% if %}",
    );
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("page.html:2:"));
    assert!(result.stdout.is_empty());
}

/// Editor paths select settings without reading or replacing the saved template.
#[test]
fn editor_buffer_is_the_only_source() {
    let dir = Temp::new("editor");
    let file = dir.0.join("user's page.html");
    fs::write(&file, "{% invalid %}").unwrap();
    fs::write(dir.0.join("stitchfmt.toml"), "filter_spacing='spaced'").unwrap();
    let args = ["--stdin", "--stdin-filepath", file.to_str().unwrap()];
    let input = "😊\r\n{{x|trim}}";
    let expected = "😊\r\n{{ x | trim }}";
    for text in [input, expected] {
        let output = run(&args, text);
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert_eq!(output.stdout, expected.as_bytes());
    }
    assert_eq!(fs::read_to_string(file).unwrap(), "{% invalid %}");
}

/// Verify the exact JSON contract and UTF-8 byte offsets consumed by the editor.
#[test]
fn highlight_protocol() {
    let output = run(&["--highlight", "-"], "😊{{x}}");
    assert!(output.status.success());
    let expected = concat!(
        r#"[{"start":4,"end":6,"kind":"delimiter"},"#,
        r#"{"start":6,"end":7,"kind":"variable"},"#,
        r#"{"start":7,"end":9,"kind":"delimiter"}]"#,
        "\n"
    );
    assert_eq!(output.stdout, expected.as_bytes());
}

/// Explicit config paths bypass discovery for editor buffers.
#[test]
fn project_configs_and_overrides() {
    let dir = Temp::new("config");
    let nested = dir.0.join("src");
    fs::create_dir(&nested).unwrap();
    let config = dir.0.join("stitchfmt.toml");
    fs::write(&config, "filter_spacing='spaced'").unwrap();
    let path = nested.join("form.html");
    let path = path.to_str().unwrap();
    let input = "{{x|trim}}";
    let args = ["--stdin", "--stdin-filepath", path];
    assert_eq!(run(&args, input).stdout, b"{{ x | trim }}");

    fs::write(nested.join("stitchfmt.toml"), "indent_width=0").unwrap();
    assert_eq!(run(&args, input).status.code(), Some(2));

    let explicit = [
        "--config",
        config.to_str().unwrap(),
        "--stdin-filepath",
        path,
        "-",
    ];
    assert_eq!(run(&explicit, input).stdout, b"{{ x | trim }}");
}

/// A syntax error anywhere in a tree must cancel all pending writes.
#[test]
fn recursive_check_and_write_preflight() {
    let dir = Temp::new("write");
    let file = dir.0.join("index.html");
    let sub = dir.0.join("sub");
    fs::create_dir(&sub).unwrap();
    let invalid = sub.join("invalid.html");
    let root = dir.0.to_str().unwrap();
    fs::write(&file, "{{name}}").unwrap();
    fs::write(dir.0.join("ignore.txt"), "{{").unwrap();
    assert_eq!(run(&["--check", root], "").status.code(), Some(1));
    fs::write(&invalid, "{% if x %}").unwrap();
    for mode in ["--check", "--write"] {
        assert_eq!(run(&[mode, root], "").status.code(), Some(2));
        assert_eq!(fs::read_to_string(&file).unwrap(), "{{name}}");
    }
    fs::write(&invalid, "{{x}}").unwrap();
    assert!(run(&["--write", root], "").status.success());
    assert_eq!(fs::read_to_string(&file).unwrap(), "{{ name }}");
    assert_eq!(fs::read_to_string(&invalid).unwrap(), "{{ x }}");
    assert!(run(&["--check", root], "").status.success());
}

/// Report bad arguments consistently as usage errors.
#[test]
fn usage_errors() {
    for args in [
        &["--write", "-"][..],
        &["--check", "--write", "-"],
        &["--config"],
        &["--bad"],
        &["--config", "a.toml", "--config", "b.toml", "-"],
        &[],
    ] {
        assert_eq!(run(args, "").status.code(), Some(2));
    }
}

/// Informational commands work without an input source.
#[test]
fn version_and_help() {
    let version = run(&["-V"], "");
    assert!(version.status.success());
    assert_eq!(
        version.stdout,
        concat!("stitchfmt ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
    let help = run(&["--help"], "");
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--stdin-filepath")
    );
}

/// Treat a literal dash after the option terminator as a filename.
#[test]
fn dash_filename() {
    let dir = Temp::new("dash");
    fs::write(dir.0.join("-"), DIRTY).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_stitchfmt"))
        .current_dir(&dir.0)
        .args(["--", "-"])
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, CLEAN.as_bytes());
}

/// An unreadable second input must prevent replacement of the first.
#[test]
fn read_error_cancels_writes() {
    let dir = Temp::new("read-error");
    let file = dir.0.join("a.html");
    fs::write(&file, DIRTY).unwrap();
    fs::write(dir.0.join("b.html"), [0xff]).unwrap();
    let result = run(&["--write", dir.0.to_str().unwrap()], "");
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("b.html"));
    assert_eq!(fs::read_to_string(file).unwrap(), DIRTY);
}

/// A broken style file must not disable live highlighting or syntax validation.
#[test]
fn non_formatting_modes_skip_discovery() {
    let dir = Temp::new("syntax");
    fs::write(dir.0.join("stitchfmt.toml"), "print_width=0").unwrap();
    let file = dir.0.join("template.html");
    fs::write(&file, DIRTY).unwrap();
    let path = file.to_str().unwrap();
    for mode in ["--highlight", "--syntax-only"] {
        let output = run(&[mode, path], "");
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
    }
    assert_eq!(run(&["--check", path], "").status.code(), Some(2));
}

/// A read-only destination must be detected before any earlier file is replaced.
#[test]
fn read_only_destination_cancels_batch() {
    let dir = Temp::new("write-denied");
    let first = dir.0.join("a.html");
    let last = dir.0.join("b.html");
    fs::write(&first, DIRTY).unwrap();
    fs::write(&last, DIRTY).unwrap();
    let original = last.metadata().unwrap().permissions();
    let mut locked = original.clone();
    locked.set_readonly(true);
    fs::set_permissions(&last, locked).unwrap();
    let result = run(&["--write", dir.0.to_str().unwrap()], "");
    fs::set_permissions(&last, original).unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&result.stderr).contains("b.html"));
    assert_eq!(fs::read_to_string(first).unwrap(), DIRTY);
    assert_eq!(fs::read_to_string(last).unwrap(), DIRTY);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
}

/// A buffered stdout failure must be reported even without a trailing newline.
#[cfg(unix)]
#[test]
fn stdout_flush_failure() {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    let (writer, reader) = UnixStream::pair().unwrap();
    drop(reader);
    let dir = Temp::new("stdout");
    let file = dir.0.join("index.html");
    fs::write(&file, DIRTY).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_stitchfmt"))
        .arg(&file)
        .stdout(OwnedFd::from(writer))
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert!(!result.stderr.is_empty());
    assert_eq!(fs::read_to_string(file).unwrap(), DIRTY);
}
