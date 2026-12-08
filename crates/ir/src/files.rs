use std::path::Path;

use edn::Value;

use crate::scan::{Scanner, SourceFile};

pub struct Adapter {
    root: String,
}

fn canonical(path: &str) -> Result<String, String> {
    if path.contains('\0') {
        return Err(format!("invalid path: {path}"));
    }
    std::fs::canonicalize(path)
        .map_err(|e| format!("cannot canonicalize path: {path}: {e}"))
        .map(|p| portable(&p.to_string_lossy()))
}

/// Windows `canonicalize` answers in verbatim form (`\\?\C:\a`,
/// `\\?\UNC\server\share\a`). IR joins and strips paths textually with `/`,
/// so the verbatim prefix goes and every separator becomes `/`: `C:/a` and
/// `//server/share/a`, both of which Win32 file APIs accept as given.
fn portable(path: &str) -> String {
    let path = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
    };
    path.replace('\\', "/")
}

fn absolute(root: &str, path: &str) -> String {
    let native = Path::new(path);
    if native.has_root() || native.is_absolute() {
        return path.to_owned();
    }
    format!("{root}/{path}")
}

/// A symlink or (on Windows) any other reparse point (a junction, a mount point,
/// an app execution alias): each can lead the walk out of the tree.
#[cfg(windows)]
fn is_link(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || meta.file_type().is_symlink()
}

#[cfg(not(windows))]
fn is_link(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn entries(path: &str) -> Result<Vec<(String, bool)>, String> {
    let mut result = Vec::new();
    let read = std::fs::read_dir(path).map_err(|e| format!("{path}: {e}"))?;
    for entry in read {
        let entry = entry.map_err(|e| format!("{path}: {e}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let full = format!("{path}/{name}");
        let meta = std::fs::symlink_metadata(&full).map_err(|e| format!("{full}: {e}"))?;
        if is_link(&meta) {
            return Err(format!("source symbolic link unsupported: {full}"));
        }
        result.push((name, meta.is_dir()));
    }
    result.sort();
    Ok(result)
}

fn atomic_write(path: &str, bytes: &str) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent()
        && parent != Path::new("")
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let temporary = format!("{path}.uml{}.tmp", std::process::id());
    let outcome = std::fs::write(&temporary, bytes)
        .map_err(|e| e.to_string())
        .and_then(|()| std::fs::rename(&temporary, path).map_err(|e| e.to_string()));
    if outcome.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    outcome
}

fn walk(
    root: &str,
    relative: &str,
    scanner: &dyn Scanner,
    opts: &Value,
    files: &mut Vec<SourceFile>,
) -> Result<(), String> {
    let dir = if relative.is_empty() {
        root.to_owned()
    } else {
        format!("{root}/{relative}")
    };
    for (name, directory) in entries(&dir)? {
        let rel = if relative.is_empty() {
            name
        } else {
            format!("{relative}/{name}")
        };
        if directory {
            if scanner.accepts_directory(&rel, opts) {
                walk(root, &rel, scanner, opts, files)?;
            }
        } else if scanner.accepts(&rel, opts) {
            let real = canonical(&format!("{root}/{rel}"))?;
            files.push(SourceFile {
                path: real.clone(),
                source: std::fs::read(&real).map_err(|e| format!("{real}: {e}"))?,
            });
        }
    }
    Ok(())
}

impl Adapter {
    pub fn new(root: &str) -> Result<Adapter, String> {
        Ok(Adapter {
            root: canonical(root)?,
        })
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let target = absolute(&self.root, path);
        std::fs::read(&target).map_err(|e| format!("{target}: {e}"))
    }

    pub fn write(&self, path: &str, text: &str) -> Result<(), String> {
        atomic_write(&absolute(&self.root, path), text)
    }

    pub fn snapshot(
        &self,
        path: &str,
        scanner: &dyn Scanner,
        opts: &Value,
    ) -> Result<(String, Vec<SourceFile>), String> {
        let canonical_root = canonical(&absolute(&self.root, path))?;
        let mut files = Vec::new();
        walk(&canonical_root, "", scanner, opts, &mut files)?;
        let mut seen: std::collections::HashSet<String> =
            files.iter().map(|f| f.path.clone()).collect();
        for path in scanner.metadata_paths(&canonical_root) {
            if let Ok(source) = std::fs::read(&path) {
                let real = canonical(&path)?;
                if seen.insert(real.clone()) {
                    files.push(SourceFile { path: real, source });
                }
            }
        }
        Ok((canonical_root, files))
    }

    pub fn filenames(&self) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        let mut stack = vec![String::new()];
        while let Some(path) = stack.pop() {
            let dir = if path.is_empty() {
                self.root.clone()
            } else {
                format!("{}/{}", self.root, path)
            };
            for (name, directory) in entries(&dir)? {
                let rel = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}/{name}")
                };
                if directory {
                    if !matches!(
                        name.as_str(),
                        ".git" | "node_modules" | ".uml-viewer" | ".claude"
                    ) {
                        stack.push(rel);
                    }
                } else {
                    names.push(rel);
                }
            }
        }
        Ok(names)
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::{absolute, portable};

    #[test]
    fn a_verbatim_drive_path_becomes_a_slash_drive_path() {
        assert_eq!("C:/Users/a b/src", portable(r"\\?\C:\Users\a b\src"));
    }

    #[test]
    fn a_verbatim_unc_path_becomes_a_slash_unc_path() {
        assert_eq!(
            "//server/share/proj/src",
            portable(r"\\?\UNC\server\share\proj\src")
        );
    }

    #[test]
    fn drive_and_unc_paths_are_absolute_and_relative_ones_join_the_root() {
        assert_eq!("D:/out.edn", absolute("C:/p", "D:/out.edn"));
        assert_eq!(r"D:\out.edn", absolute("C:/p", r"D:\out.edn"));
        assert_eq!(r"\\server\s\o.edn", absolute("C:/p", r"\\server\s\o.edn"));
        assert_eq!("C:/p/out.edn", absolute("C:/p", "out.edn"));
    }
}

#[cfg(all(test, unix))]
mod unix_tests {
    use super::{absolute, portable};

    #[test]
    fn verbatim_windows_paths_still_normalize_cleanly() {
        assert_eq!("C:/Users/a b/src", portable(r"\\?\C:\Users\a b\src"));
        assert_eq!(
            "//server/share/proj/src",
            portable(r"\\?\UNC\server\share\proj\src")
        );
    }

    #[test]
    fn posix_absolute_paths_are_kept_and_relative_ones_join_the_root() {
        assert_eq!("/tmp/out.edn", absolute("/Users/a/p", "/tmp/out.edn"));
        assert_eq!("/Users/a/p/out.edn", absolute("/Users/a/p", "out.edn"));
    }
}
