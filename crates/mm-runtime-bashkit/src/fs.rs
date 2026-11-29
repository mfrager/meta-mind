//! Scoped filesystem paths: no host FS, no escapes.
//!
//! v1 serves memory/virtual backings only. [`scope_path`] lexically pins
//! every [`EnvironmentPath`] under the session working directory: relative
//! paths join it, absolute paths must already sit under it, and `..`
//! segments that would climb above the scope are rejected. The interpreter's
//! own symlinks stay inside the virtual FS — there are no host paths to
//! escape to (`realfs`/mounts are not compiled in, and `Host`/`Mounted`
//! configurations are refused at `start`).
//!
//! [`EnvironmentPath`]: mm_runtime_environment::EnvironmentPath

use std::path::{Component, Path, PathBuf};

use mm_runtime_environment::{EnvironmentError, EnvironmentPath};

/// Lexically scope `path` under `working_dir`.
///
/// [`EnvironmentPath`] already rejects `..`-above-root and empty paths, but
/// it accepts absolute paths (e.g. `/etc/passwd`); this second gate pins
/// those to the working directory as well.
pub fn scope_path(working_dir: &str, path: &EnvironmentPath) -> Result<PathBuf, EnvironmentError> {
    let base = Path::new(working_dir);
    let joined = if Path::new(path.as_str()).is_absolute() {
        PathBuf::from(path.as_str())
    } else {
        base.join(path.relative())
    };
    let mut normalized = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(EnvironmentError::InvalidPath(format!(
                        "path escapes its scope: `{}`",
                        path.as_str()
                    )));
                }
            }
            Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    if normalized != *base && !normalized.starts_with(base) {
        return Err(EnvironmentError::InvalidPath(format!(
            "path escapes its scope: `{}`",
            path.as_str()
        )));
    }
    Ok(normalized)
}

// FUTURE: workspace-backed mounts (reviewed adapter with path scoping, R/W
// policy, and audit events). There is intentionally no constructor here that
// accepts a host path — v1 refuses `Mounted`/`Host` at `start`.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_paths_stay_inside_the_working_dir() {
        let inside =
            scope_path("/workspace", &EnvironmentPath::new("src/main.rs").unwrap()).unwrap();
        assert_eq!(inside, PathBuf::from("/workspace/src/main.rs"));
        let absolute = scope_path(
            "/workspace",
            &EnvironmentPath::new("/workspace/a.txt").unwrap(),
        )
        .unwrap();
        assert_eq!(absolute, PathBuf::from("/workspace/a.txt"));
        // Note: `../secret` never reaches this gate — `EnvironmentPath`
        // rejects above-root escapes at construction. This gate pins the
        // absolute paths it accepts.
        assert!(scope_path("/workspace", &EnvironmentPath::new("/etc/passwd").unwrap()).is_err());
        // Sibling-prefix confusion: `/workspace2` is not under `/workspace`.
        assert!(scope_path(
            "/workspace",
            &EnvironmentPath::new("/workspace2/a.txt").unwrap()
        )
        .is_err());
    }
}
