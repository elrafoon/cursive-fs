//! Filesystem inspection helpers used by the dialog.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::ObjectType;

/// One row in the browser list.
#[derive(Clone, Debug)]
pub(crate) enum Entry {
    /// The ".." row. Carries the location to navigate to, or `None` for the
    /// virtual list of drive roots (Windows only).
    Parent(Option<PathBuf>),
    /// A sub-directory the user can enter.
    Dir(PathBuf),
    /// A selectable file.
    File(PathBuf),
}

impl Entry {
    /// Human-readable label shown in the list.
    pub(crate) fn label(&self) -> String {
        match self {
            Entry::Parent(_) => "..".to_string(),
            Entry::Dir(p) => format!("[DIR]  {}", display_name(p)),
            Entry::File(p) => format!("       {}", display_name(p)),
        }
    }
}

/// Best-effort file name for display.
fn display_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string_lossy().into_owned())
}

/// List the contents of `dir`, or the drive roots when `dir` is `None`.
///
/// Directories are returned before files, each group sorted case-insensitively.
/// The first element is a [`Entry::Parent`] row, except at a filesystem root
/// that genuinely has no parent.
pub(crate) fn list_dir(
    dir: Option<&Path>,
    show_hidden: bool,
    extensions: Option<&[String]>,
    object_type: ObjectType,
) -> io::Result<Vec<Entry>> {
    let Some(dir) = dir else {
        return Ok(drive_roots().into_iter().map(Entry::Dir).collect());
    };

    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();

    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let raw_name = entry.file_name();
        let name = raw_name.to_string_lossy();

        // `metadata` follows symlinks, so a link to a directory behaves like one.
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue, // broken link or unreadable - skip quietly
        };

        if !show_hidden && is_hidden(&name, &meta) {
            continue;
        }

        if meta.is_dir() {
            dirs.push(path);
        } else if meta.is_file() {
            if object_type == ObjectType::Directory {
                continue; // only directories are relevant when picking a directory
            }
            if let Some(exts) = extensions
                && !matches_extension(&path, exts)
            {
                continue;
            }
            files.push(path);
        }
    }

    dirs.sort_by_key(|p| sort_key(p));
    files.sort_by_key(|p| sort_key(p));

    let mut rows = Vec::with_capacity(dirs.len() + files.len() + 1);
    match dir.parent() {
        Some(parent) => rows.push(Entry::Parent(Some(parent.to_path_buf()))),
        None => {
            // A root directory. On Windows, offer the list of drives; on Unix
            // `/` truly has no parent so no ".." row is shown.
            if cfg!(windows) {
                rows.push(Entry::Parent(None));
            }
        }
    }
    rows.extend(dirs.into_iter().map(Entry::Dir));
    rows.extend(files.into_iter().map(Entry::File));
    Ok(rows)
}

/// Create `name` as a new directory inside `parent`.
pub(crate) fn create_dir(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let path = parent.join(name);
    fs::create_dir(&path)?;
    Ok(path)
}

/// Case-insensitive key used to sort entries by file name.
fn sort_key(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Whether `path`'s extension is one of the accepted `extensions`.
fn matches_extension(path: &Path, extensions: &[String]) -> bool {
    match path.extension() {
        Some(ext) => {
            let ext = ext.to_string_lossy();
            extensions.iter().any(|e| e.eq_ignore_ascii_case(&ext))
        }
        None => false,
    }
}

#[cfg(windows)]
fn is_hidden(name: &str, meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    name.starts_with('.') || meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _meta: &fs::Metadata) -> bool {
    name.starts_with('.')
}

#[cfg(windows)]
fn drive_roots() -> Vec<PathBuf> {
    (b'A'..=b'Z')
        .map(|c| PathBuf::from(format!("{}:\\", c as char)))
        .filter(|p| p.exists())
        .collect()
}

#[cfg(not(windows))]
fn drive_roots() -> Vec<PathBuf> {
    vec![PathBuf::from("/")]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    /// Collapse a listing into compact `kind:name` strings, skipping `..`.
    fn rows(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .filter_map(|e| match e {
                Entry::Parent(_) => None,
                Entry::Dir(p) => Some(format!("d:{}", p.file_name().unwrap().to_string_lossy())),
                Entry::File(p) => Some(format!("f:{}", p.file_name().unwrap().to_string_lossy())),
            })
            .collect()
    }

    #[test]
    fn lists_directories_before_files_each_sorted() {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("Zeta")).unwrap();
        fs::create_dir(root.join("alpha")).unwrap();
        fs::write(root.join("b.txt"), "").unwrap();
        fs::write(root.join("a.txt"), "").unwrap();

        let entries = list_dir(Some(root), false, None, ObjectType::File).unwrap();

        assert!(matches!(entries[0], Entry::Parent(_)));
        assert_eq!(rows(&entries), ["d:alpha", "d:Zeta", "f:a.txt", "f:b.txt"]);
    }

    #[test]
    fn hides_dotfiles_unless_requested() {
        let tmp = tempdir().unwrap();
        fs::write(tmp.path().join(".secret"), "").unwrap();
        fs::write(tmp.path().join("visible.txt"), "").unwrap();

        let hidden = list_dir(Some(tmp.path()), false, None, ObjectType::File).unwrap();
        assert_eq!(rows(&hidden), ["f:visible.txt"]);

        let shown = list_dir(Some(tmp.path()), true, None, ObjectType::File).unwrap();
        assert_eq!(rows(&shown), ["f:.secret", "f:visible.txt"]);
    }

    #[test]
    fn extension_filter_limits_files_but_keeps_directories() {
        let tmp = tempdir().unwrap();
        fs::create_dir(tmp.path().join("sub")).unwrap();
        fs::write(tmp.path().join("keep.rs"), "").unwrap();
        fs::write(tmp.path().join("drop.txt"), "").unwrap();

        let exts = vec!["rs".to_string()];
        let entries = list_dir(Some(tmp.path()), false, Some(&exts), ObjectType::File).unwrap();

        assert_eq!(rows(&entries), ["d:sub", "f:keep.rs"]);
    }

    #[test]
    fn directory_mode_omits_files() {
        let tmp = tempdir().unwrap();
        fs::create_dir(tmp.path().join("sub")).unwrap();
        fs::write(tmp.path().join("file.txt"), "").unwrap();

        let entries = list_dir(Some(tmp.path()), false, None, ObjectType::Directory).unwrap();

        assert_eq!(rows(&entries), ["d:sub"]);
    }

    #[test]
    fn create_dir_creates_a_folder() {
        let tmp = tempdir().unwrap();
        let made = create_dir(tmp.path(), "fresh").unwrap();
        assert!(made.is_dir());
        assert_eq!(made, tmp.path().join("fresh"));
    }

    #[test]
    fn missing_directory_is_an_error() {
        let tmp = tempdir().unwrap();
        let missing = tmp.path().join("does-not-exist");
        assert!(list_dir(Some(&missing), false, None, ObjectType::File).is_err());
    }
}
