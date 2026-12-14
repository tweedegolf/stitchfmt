//! Input expansion, filesystem preferences and per-file replacement.
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use stitchfmt::FormatOptions;

/// Expand directories, retaining explicitly named files of any extension.
/// A file named both directly and by traversal should only be processed once.
pub fn expand(paths: Vec<PathBuf>) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            collect(&path, &mut files).map_err(|e| format!("{}: {e}", path.display()))?;
        } else {
            files.push(path);
        }
    }
    files.sort();
    files.dedup();
    if files.is_empty() {
        return Err("no input files. Use --help for usage.".into());
    }
    Ok(files)
}

/// Read a TOML file and include its path in parser diagnostics.
pub fn read_options(path: &Path) -> Result<FormatOptions, String> {
    let source = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    source
        .parse()
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Walk upwards until the nearest settings file or repository boundary.
pub fn discover(path: &Path) -> Result<FormatOptions, String> {
    let full = std::path::absolute(path).map_err(|e| e.to_string())?;
    for dir in full.ancestors().skip(1) {
        let config = dir.join("stitchfmt.toml");
        if config
            .try_exists()
            .map_err(|e| format!("{}: {e}", config.display()))?
        {
            return read_options(&config);
        }
        if dir.join(".git").exists() {
            break;
        }
    }
    Ok(FormatOptions::default())
}

/// Visit real directories only, excluding common generated subtrees.
fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir()
            && !matches!(
                entry.file_name().to_str(),
                Some(".git" | "target" | "node_modules")
            )
        {
            collect(&path, files)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "html") {
            files.push(path);
        }
    }
    Ok(())
}

/// A proposed replacement and the source it was computed from.
pub struct Change {
    /// Original path for settings and diagnostics.
    pub path: PathBuf,
    /// Snapshot used to detect edits made while formatting other files.
    pub original: String,
    /// Complete formatted contents of the new file.
    pub formatted: String,
}

/// Own the temporary file until a successful rename transfers it to the destination.
struct Staged {
    /// Resolved target, retaining an explicitly supplied symlink.
    target: PathBuf,
    /// Same-directory temporary path, cleared after the rename.
    temp: Option<PathBuf>,
}

impl Drop for Staged {
    /// Remove unfinished replacements if any file in the batch fails.
    fn drop(&mut self) {
        if let Some(path) = &self.temp {
            let _ = fs::remove_file(path);
        }
    }
}

/// Create a private file before writing potentially sensitive template contents.
fn create_temp(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

impl Staged {
    /// Prepare a replacement without modifying the original file.
    fn prepare(change: &Change, index: usize) -> io::Result<Self> {
        let target = change.path.canonicalize()?;
        let permissions = target.metadata()?.permissions();
        if permissions.readonly() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "file is read-only",
            ));
        }
        let temp = target.with_file_name(format!(".stitchfmt-{}-{index}.tmp", std::process::id()));
        let mut file = create_temp(&temp)?;
        let staged = Self {
            target,
            temp: Some(temp),
        };
        let result = file
            .write_all(change.formatted.as_bytes())
            .and_then(|()| file.set_permissions(permissions));
        drop(file);
        result?;
        Ok(staged)
    }

    /// Abort if another editor has changed the file since the first read.
    fn verify(&self, original: &str) -> io::Result<()> {
        if fs::read(&self.target)? != original.as_bytes() {
            return Err(io::Error::other("file changed while formatting"));
        }
        Ok(())
    }

    /// Replace the target atomically on its own filesystem.
    fn commit(mut self) -> io::Result<()> {
        fs::rename(self.temp.as_ref().unwrap(), &self.target)?;
        self.temp = None;
        Ok(())
    }
}

/// Stage all writes and recheck all sources before the first rename.
pub fn replace_all(changes: &[Change]) -> Result<(), String> {
    let mut staged = Vec::with_capacity(changes.len());
    for (index, change) in changes.iter().enumerate() {
        let file = Staged::prepare(change, index)
            .map_err(|e| format!("{}: {e}", change.path.display()))?;
        staged.push(file);
    }
    for (file, change) in staged.iter().zip(changes) {
        file.verify(&change.original)
            .map_err(|e| format!("{}: {e}", change.path.display()))?;
    }
    for (file, change) in staged.into_iter().zip(changes) {
        file.commit()
            .map_err(|e| format!("{}: {e}", change.path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Isolate concurrent tests without a runtime dependency on tempfile.
    struct Sandbox(PathBuf);

    impl Sandbox {
        /// Create a private directory with a distinct name per test.
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("stitchfmt-files-{}-{name}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Sandbox {
        /// Remove only the test's own directory, even if an assertion fails.
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Directory expansion is sorted, non-duplicating and excludes generated files.
    #[test]
    fn recursive_expansion() {
        let root = Sandbox::new("tree");
        for name in [".git", "node_modules", "target", "src"] {
            fs::create_dir(root.0.join(name)).unwrap();
            fs::write(root.0.join(name).join("a.html"), "").unwrap();
        }
        let html = root.0.join("src/a.html");
        let text = root.0.join("b.txt");
        fs::write(&text, "").unwrap();
        assert_eq!(expand(vec![html.clone(), root.0.clone()]).unwrap(), [html]);
        assert_eq!(expand(vec![text.clone()]).unwrap(), [text]);
    }

    /// Skip links to files and directories, including cycles back to the root.
    #[cfg(unix)]
    #[test]
    fn traversal_skips_symlinks() {
        use std::os::unix::fs::symlink;
        let root = Sandbox::new("links");
        let file = root.0.join("original.html");
        fs::write(&file, "").unwrap();
        symlink(&file, root.0.join("alias.html")).unwrap();
        symlink(&root.0, root.0.join("loop")).unwrap();
        assert_eq!(expand(vec![root.0.clone()]).unwrap(), [file]);
    }

    /// A directory with no HTML files must not report a successful check.
    #[test]
    fn empty_directory() {
        let root = Sandbox::new("empty");
        assert!(expand(vec![root.0.clone()]).is_err());
    }

    /// Discovery stops at a repository boundary and loads the nearest project file.
    #[test]
    fn nearest_config_wins() {
        let root = Sandbox::new("config");
        let project = root.0.join("project");
        let sub = project.join("src");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir(project.join(".git")).unwrap();
        fs::write(root.0.join("stitchfmt.toml"), "indent_width=8").unwrap();
        let file = sub.join("unsaved.html");
        assert_eq!(discover(&file).unwrap(), FormatOptions::default());
        fs::write(project.join("stitchfmt.toml"), "indent_width=4").unwrap();
        assert_eq!(discover(&file).unwrap().indent_width, 4);
        fs::write(sub.join("stitchfmt.toml"), "indent_width=1").unwrap();
        assert_eq!(discover(&file).unwrap().indent_width, 1);
    }

    /// Both missing files and parse errors include the config file path.
    #[test]
    fn config_errors() {
        let root = Sandbox::new("invalid");
        let path = root.0.join("broken.toml");
        assert!(read_options(&path).unwrap_err().contains("broken.toml"));
        fs::write(&path, "[").unwrap();
        assert!(read_options(&path).unwrap_err().contains("broken.toml"));
    }

    /// Describe a change to an isolated test file.
    fn change(path: &Path, original: &str) -> Change {
        Change {
            path: path.into(),
            original: original.into(),
            formatted: "new".into(),
        }
    }

    /// A stale source cancels all replacements, including earlier files.
    #[test]
    fn concurrent_edit_cancels_batch() {
        let root = Sandbox::new("edited");
        let first = root.0.join("first.html");
        let last = root.0.join("last.html");
        fs::write(&first, "old").unwrap();
        fs::write(&last, "edited").unwrap();
        let err = replace_all(&[change(&first, "old"), change(&last, "old")]).unwrap_err();
        assert!(err.contains("last.html") && err.contains("changed while formatting"));
        assert_eq!(fs::read_to_string(first).unwrap(), "old");
        assert_eq!(fs::read_to_string(last).unwrap(), "edited");
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 2);
    }

    /// A pre-existing file at the temporary path is never removed or overwritten.
    #[test]
    fn temp_collision_preserves_existing_file() {
        let root = Sandbox::new("collision");
        let temp = root.0.join("existing");
        fs::write(&temp, "unrelated").unwrap();
        assert_eq!(
            create_temp(&temp).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(temp).unwrap(), "unrelated");
    }

    /// A read-only template remains untouched without leaving a temporary file.
    #[test]
    fn read_only_file() {
        let root = Sandbox::new("readonly");
        let file = root.0.join("index.html");
        fs::write(&file, "original").unwrap();
        let original = fs::metadata(&file).unwrap().permissions();
        let mut permissions = original.clone();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();
        let result = Staged::prepare(&change(&file, "original"), 0);
        fs::set_permissions(&file, original).unwrap();
        assert_eq!(
            result.err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(fs::read_to_string(file).unwrap(), "original");
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
    }

    /// Replacing a directory fails and cleans up the staged file.
    #[test]
    fn rename_failure_cleans_up() {
        let root = Sandbox::new("rename");
        let directory = root.0.join("dir");
        fs::create_dir(&directory).unwrap();
        let staged = Staged::prepare(&change(&directory, ""), 0).unwrap();
        assert!(staged.commit().is_err());
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
    }

    /// A successful replacement retains all Unix permission bits.
    #[cfg(unix)]
    #[test]
    fn replacement_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let root = Sandbox::new("mode");
        let file = root.0.join("page.html");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        replace_all(&[change(&file, "old")]).unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_eq!(fs::read_to_string(file).unwrap(), "new");
    }
}
