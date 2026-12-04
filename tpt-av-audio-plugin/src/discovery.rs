//! CLAP plugin discovery: finds `.clap` bundles in the standard locations.
//!
//! Search order: every directory in the `CLAP_PATH` environment variable
//! (split with the platform's path-list separator), then the per-OS default
//! directories from the CLAP specification. Directories that do not exist
//! are skipped. Discovery only lists candidates; loading one still runs the
//! plugin's code, so callers should load only plugins they trust.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Maximum depth to descend below a search directory.
const MAX_DEPTH: usize = 4;

/// Returns the directories to search, in priority order, for the current OS.
pub fn search_paths() -> Vec<PathBuf> {
    search_paths_with(|name| std::env::var_os(name), std::env::consts::OS)
}

/// Same as [`search_paths`] with the environment and OS injected, for tests.
pub fn search_paths_with(env: impl Fn(&str) -> Option<OsString>, os: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();

    if let Some(value) = env("CLAP_PATH") {
        paths.extend(std::env::split_paths(&value).filter(|p| !p.as_os_str().is_empty()));
    }

    let dir = |name: &str| env(name).map(PathBuf::from);
    match os {
        "windows" => {
            if let Some(common) = dir("COMMONPROGRAMFILES") {
                paths.push(common.join("CLAP"));
            }
            if let Some(local) = dir("LOCALAPPDATA") {
                paths.push(local.join("Programs").join("Common").join("CLAP"));
            }
        }
        "macos" => {
            if let Some(home) = dir("HOME") {
                paths.push(home.join("Library/Audio/Plug-Ins/CLAP"));
            }
            paths.push(PathBuf::from("/Library/Audio/Plug-Ins/CLAP"));
        }
        _ => {
            if let Some(home) = dir("HOME") {
                paths.push(home.join(".clap"));
            }
            paths.push(PathBuf::from("/usr/lib/clap"));
            paths.push(PathBuf::from("/usr/local/lib/clap"));
        }
    }
    paths
}

/// Finds `.clap` bundles under `dirs`, recursing up to a fixed depth. Does
/// not descend into bundles themselves. Returns a sorted, de-duplicated list.
pub fn scan(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    for dir in dirs {
        scan_dir(dir, 0, &mut found);
    }
    found.into_iter().collect()
}

fn scan_dir(dir: &Path, depth: usize, found: &mut BTreeSet<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_clap_bundle(&path) {
            found.insert(path);
        } else if depth < MAX_DEPTH && path.is_dir() {
            scan_dir(&path, depth + 1, found);
        }
    }
}

fn is_clap_bundle(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "clap")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A unique scratch directory under the system temp dir.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tpt-clap-discovery-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn clap_path_comes_first_and_is_split() {
        let env = |name: &str| match name {
            "CLAP_PATH" => Some(std::env::join_paths(["/opt/a", "/opt/b"]).unwrap()),
            "HOME" => Some(OsString::from("/home/u")),
            _ => None,
        };
        let paths = search_paths_with(env, "linux");
        assert_eq!(paths[0], PathBuf::from("/opt/a"));
        assert_eq!(paths[1], PathBuf::from("/opt/b"));
        assert!(paths.contains(&PathBuf::from("/home/u/.clap")));
        assert!(paths.contains(&PathBuf::from("/usr/lib/clap")));
    }

    #[test]
    fn windows_defaults_use_program_files_and_local_appdata() {
        let env = |name: &str| match name {
            "COMMONPROGRAMFILES" => Some(OsString::from(r"C:\Common")),
            "LOCALAPPDATA" => Some(OsString::from(r"C:\Local")),
            _ => None,
        };
        let paths = search_paths_with(env, "windows");
        assert!(paths.contains(&PathBuf::from(r"C:\Common").join("CLAP")));
        assert!(paths.contains(
            &PathBuf::from(r"C:\Local")
                .join("Programs")
                .join("Common")
                .join("CLAP")
        ));
    }

    #[test]
    fn macos_defaults_include_system_plugin_folder() {
        let paths = search_paths_with(|_| None, "macos");
        assert_eq!(paths, vec![PathBuf::from("/Library/Audio/Plug-Ins/CLAP")]);
    }

    #[test]
    fn scan_finds_bundles_recursively_and_sorted() {
        let root = scratch("recursive");
        fs::create_dir_all(root.join("vendor/sub")).unwrap();
        fs::write(root.join("b.clap"), b"").unwrap();
        fs::write(root.join("vendor/a.clap"), b"").unwrap();
        fs::write(root.join("vendor/sub/c.clap"), b"").unwrap();
        fs::write(root.join("notes.txt"), b"").unwrap();

        let found = scan(std::slice::from_ref(&root));
        let names: Vec<_> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        // Sorted by full path: `b.clap` sits at the root, the rest under `vendor/`.
        assert_eq!(names, vec!["b.clap", "a.clap", "c.clap"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_does_not_descend_into_bundles() {
        let root = scratch("bundles");
        fs::create_dir_all(root.join("Plugin.clap/Contents")).unwrap();
        fs::write(root.join("Plugin.clap/Contents/inner.clap"), b"").unwrap();

        let found = scan(std::slice::from_ref(&root));
        assert_eq!(found, vec![root.join("Plugin.clap")]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_skips_missing_directories_and_dedups() {
        let root = scratch("dedup");
        fs::write(root.join("x.clap"), b"").unwrap();
        let missing = root.join("does-not-exist");

        let found = scan(&[root.clone(), root.clone(), missing]);
        assert_eq!(found, vec![root.join("x.clap")]);
        let _ = fs::remove_dir_all(&root);
    }
}
