//! Optional checks on a local corpus. Never modify the source files.
use std::{fs, path::Path};
use stitchfmt::{AttributeLayout, FormatOptions, format_with_options};

/// Aggregate failures so a single run reports all affected paths.
#[derive(Debug, Default)]
struct Counts {
    cases: usize,
    errors: usize,
    unstable: usize,
}

impl Counts {
    /// A valid template must reach its final layout in a single pass.
    fn check(&mut self, path: &Path, src: &str, layout: AttributeLayout) {
        self.cases += 1;
        let opts = FormatOptions {
            attribute_layout: layout,
            ..FormatOptions::default()
        };
        let out = match format_with_options(src, &opts) {
            Ok(out) => out,
            Err(e) => {
                self.errors += 1;
                eprintln!("{layout:?} {} {:?} {e}", path.display(), e.location(src));
                return;
            }
        };
        if format_with_options(&out, &opts).as_ref() != Ok(&out) {
            self.unstable += 1;
            eprintln!("unstable {layout:?} {}", path.display());
        }
    }

    /// Check both attribute layouts on every real HTML file, avoiding symlink cycles.
    fn visit(&mut self, path: &Path) {
        if path.is_symlink() {
            return;
        }
        if path.is_dir() {
            for file in fs::read_dir(path).unwrap() {
                self.visit(&file.unwrap().path());
            }
        } else if path.extension().is_some_and(|ext| ext == "html") {
            let src = fs::read_to_string(path).unwrap();
            for layout in [AttributeLayout::Indented, AttributeLayout::Aligned] {
                self.check(path, &src, layout);
            }
        }
    }
}

/// Reject an empty corpus to catch typos in the environment variable.
#[test]
#[ignore = "set ASKAMA_TEMPLATES to a directory of real HTML templates"]
fn real_templates() {
    let path = std::env::var_os("ASKAMA_TEMPLATES").unwrap();
    let mut counts = Counts::default();
    counts.visit(Path::new(&path));
    eprintln!("{counts:?}");
    assert!(counts.cases > 0);
    assert_eq!(counts.errors, 0);
    assert_eq!(counts.unstable, 0);
}
