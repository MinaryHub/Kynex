//! Where KYNEX keeps things on this computer: its own settings for this
//! user (`%APPDATA%\kynex`, or `~/.config/kynex`), and the user's projects
//! (`Documents\KYNEX`). Never the folder KYNEX is installed in, which an
//! installed program cannot write to.

use std::path::{Path, PathBuf};

/// The file a project starts as when there is none yet.
pub const NEW_PROJECT: &str = "새 프로젝트.json";

/// The project file KYNEX used before it kept projects in the projects
/// folder: in the folder it was started in.
const OLD_PROJECT: &str = "kynex-project.json";

/// How many recent projects are kept.
const RECENT: usize = 10;

fn non_empty_env(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

/// KYNEX's own settings for this user.
pub fn app_dir() -> PathBuf {
    let base = non_empty_env("APPDATA")
        .or_else(|| non_empty_env("XDG_CONFIG_HOME"))
        .map(PathBuf::from)
        .or_else(|| non_empty_env("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("kynex")
}

/// Where projects are made, opened and listed: `KYNEX` in the user's
/// documents, or `KYNEX_PROJECTS` if set.
pub fn projects_dir() -> PathBuf {
    if let Some(dir) = non_empty_env("KYNEX_PROJECTS") {
        return PathBuf::from(dir);
    }
    let home = non_empty_env("USERPROFILE")
        .or_else(|| non_empty_env("HOME"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    home.join("Documents").join("KYNEX")
}

/// The projects opened last, the latest first: those still there.
pub fn recent() -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(app_dir().join("recent.json")) else {
        return Vec::new();
    };
    let list: Vec<String> = serde_json::from_str(&text).unwrap_or_default();
    list.into_iter()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect()
}

/// Project `file` opened now: first among the recent. Not while testing,
/// which must leave the user's settings alone.
pub fn remember(file: &Path) {
    if cfg!(test) {
        return;
    }
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let mut list = recent();
    list.retain(|p| *p != file);
    list.insert(0, file);
    list.truncate(RECENT);
    let text: Vec<String> = list.iter().map(|p| p.display().to_string()).collect();
    let dir = app_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(
            dir.join("recent.json"),
            serde_json::to_string_pretty(&text).unwrap_or_default(),
        );
    }
}

/// The AI chat's settings for this user — which provider, and each one's
/// model and API key —, kept with KYNEX's own (`ai.json`), not in a
/// project: a project shared does not carry its maker's keys. `{}` if
/// none are kept.
pub fn ai_settings() -> serde_json::Value {
    std::fs::read_to_string(app_dir().join("ai.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}))
}

/// The AI chat's settings kept: for the user alone to read, where the
/// system has it so. Not while testing.
pub fn keep_ai_settings(settings: &serde_json::Value) -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    let dir = app_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join("ai.json");
    let tmp = dir.join(format!("ai.json.{}.tmp", std::process::id()));
    let text = serde_json::to_string_pretty(settings).unwrap_or_default();
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
        f.write_all(text.as_bytes())
            .and_then(|()| f.flush())
            .map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("{}: {e}", tmp.display())
            })?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    }
    std::fs::rename(&tmp, &file).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", file.display())
    })
}

/// Project `file` held for this KYNEX: two writing one file would undo each
/// other's work. A file beside it (`<project>.lock`) is held exclusively while
/// the project is open: another KYNEX cannot open it, and the OS releases the
/// lock automatically when this process exits, however it exits.
pub fn hold(file: &Path) -> Result<Option<std::fs::File>, String> {
    let lock = {
        let mut name = file.as_os_str().to_owned();
        name.push(".lock");
        PathBuf::from(name)
    };
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.truncate(true).share_mode(0);
    }
    match options.open(&lock) {
        Ok(mut f) => {
            #[cfg(not(windows))]
            {
                match f.try_lock() {
                    Ok(()) => {
                        let _ = f.set_len(0);
                    }
                    Err(std::fs::TryLockError::WouldBlock) => {
                        return Err(format!(
                            "{}: 다른 KYNEX가 이 프로젝트를 열고 있습니다",
                            file.display()
                        ));
                    }
                    Err(std::fs::TryLockError::Error(e)) => {
                        return Err(format!("{}: {e}", lock.display()));
                    }
                }
            }
            let _ = std::io::Write::write_all(&mut f, std::process::id().to_string().as_bytes());
            Ok(Some(f))
        }
        Err(e) if e.raw_os_error() == Some(32) => Err(format!(
            "{}: 다른 KYNEX가 이 프로젝트를 열고 있습니다",
            file.display()
        )),
        Err(e) => Err(format!("{}: {e}", lock.display())),
    }
}

/// The project to open when none is named: the last opened; else one left
/// in the folder KYNEX was started in by an older KYNEX; else a new one in
/// the projects folder.
pub fn default_project() -> PathBuf {
    if let Some(last) = recent().into_iter().next() {
        return last;
    }
    if Path::new(OLD_PROJECT).is_file() {
        return PathBuf::from(OLD_PROJECT);
    }
    projects_dir().join(NEW_PROJECT)
}

/// The project to open when none is named, held: the first of the recent
/// ones no other KYNEX has open, the older KYNEX's one, else a new one in
/// the projects folder (`새 프로젝트.json`, `새 프로젝트 2.json`, …). A second
/// KYNEX started with nothing named so opens a project of its own.
pub fn open_default() -> Result<(PathBuf, Option<std::fs::File>), String> {
    let new = projects_dir();
    let candidates = recent()
        .into_iter()
        .chain(
            Path::new(OLD_PROJECT)
                .is_file()
                .then(|| PathBuf::from(OLD_PROJECT)),
        )
        .chain((1..=100).map(|n| match n {
            1 => new.join(NEW_PROJECT),
            n => new.join(format!("새 프로젝트 {n}.json")),
        }));
    let mut last = String::from("열 수 있는 프로젝트가 없습니다");
    for file in candidates {
        if let Some(dir) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        match hold(&file) {
            Ok(lock) => return Ok((file, lock)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project held by one KYNEX is not opened by another, until let go.
    #[test]
    fn a_project_open_here_is_not_opened_again() {
        let dir = std::env::temp_dir().join(format!("kynex-hold-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("셀.json");
        let held = hold(&file).unwrap();
        assert!(held.is_some());
        let again = hold(&file);
        assert!(again.is_err(), "held twice");
        drop(held);
        assert!(hold(&file).is_ok(), "let go, taken again");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
