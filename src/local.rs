//! Windows LocalAppData scan helpers for fork saves and caches.
//!
//! Every Victory fork may use a different data root. Vic deliberately keeps
//! this list explicit: only the three directories below are ever imported,
//! removed or cleared from Vic's Tools/Cache pages. Nothing is discovered
//! recursively from arbitrary user input.

use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::storage;

const FLAVORS: [(&str, &str); 3] = [
    ("victory", "victory"),
    ("leonida", "leonida"),
    ("darner", "darner"),
];

#[derive(Clone, Debug)]
pub struct LocalLocation {
    pub id: &'static str,
    pub name: &'static str,
    pub path: PathBuf,
}

impl LocalLocation {
    pub fn exists(&self) -> bool {
        self.path.is_dir()
    }

    pub fn modified(&self) -> Option<SystemTime> {
        fs::metadata(&self.path)
            .and_then(|metadata| metadata.modified())
            .ok()
    }
}

#[derive(Clone, Debug, Default)]
pub struct LocalSummary {
    pub files: u64,
    pub bytes: u64,
}

pub fn save_locations() -> Vec<LocalLocation> {
    locations("saves")
}

pub fn cache_locations() -> Vec<LocalLocation> {
    locations("cache")
}

fn locations(leaf: &'static str) -> Vec<LocalLocation> {
    let Some(root) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else {
        return Vec::new();
    };
    FLAVORS
        .iter()
        .map(|(id, folder)| LocalLocation {
            id,
            name: folder,
            path: root.join(folder).join("data").join("7952987A").join(leaf),
        })
        .collect()
}

/// Compare two existing paths without requiring them to be canonicalized in
/// the UI. Windows path comparison is case-insensitive through canonicalize.
pub fn same_path(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// Permanently remove one of the three local save directories. The path must
/// match a known LocalAppData candidate; this prevents a stale UI row from
/// deleting an arbitrary directory.
pub fn remove_saves(path: &Path) -> Result<LocalSummary, String> {
    if !save_locations()
        .iter()
        .any(|location| same_path(&location.path, path))
    {
        return Err("拒绝移除未知的存档路径".to_owned());
    }
    if !path.is_dir() {
        return Err(format!("本地存档目录不存在：{}", path.display()));
    }
    if fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("存档目录不能是符号链接".to_owned());
    }

    let summary = measure(path, 0)?;
    fs::remove_dir_all(path).map_err(|error| format!("无法移除本地存档：{error}"))?;
    Ok(summary)
}

/// Clear one of the three local cache directories. The directory itself is
/// removed when it ends up empty, so the Tools page stops listing it until the
/// game creates it again.
pub fn clear_cache(path: &Path, working_dir: &Path) -> Result<LocalSummary, String> {
    if !cache_locations()
        .iter()
        .any(|location| same_path(&location.path, path))
    {
        return Err("拒绝清空未知的缓存路径".to_owned());
    }
    let cleared = storage::clear_cache(path, working_dir)?;
    if fs::read_dir(path)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(false)
    {
        let _ = fs::remove_dir(path);
    }
    Ok(LocalSummary {
        files: cleared.files,
        bytes: cleared.bytes,
    })
}

/// Measure one of the local cache directories. The cache page displays the
/// on-disk footprint, so this intentionally walks real files instead of using
/// the allocated size of the directory entry.
pub fn cache_usage(path: &Path) -> Result<LocalSummary, String> {
    if !path.exists() {
        return Ok(LocalSummary::default());
    }
    if !path.is_dir() {
        return Err(format!("缓存路径不是文件夹：{}", path.display()));
    }
    if fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("缓存目录不能是符号链接".to_owned());
    }
    measure(path, 0)
}

fn measure(path: &Path, depth: usize) -> Result<LocalSummary, String> {
    if depth > 48 {
        return Err("目录层级过深".to_owned());
    }
    let mut summary = LocalSummary::default();
    let entries =
        fs::read_dir(path).map_err(|error| format!("无法读取目录 {}：{error}", path.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("无法读取目录条目：{error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("无法读取目录条目类型：{error}"))?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let child = measure(&entry.path(), depth + 1)?;
            summary.files = summary.files.saturating_add(child.files);
            summary.bytes = summary.bytes.saturating_add(child.bytes);
        } else if file_type.is_file() {
            summary.files = summary.files.saturating_add(1);
            summary.bytes = summary
                .bytes
                .saturating_add(entry.metadata().map(|metadata| metadata.len()).unwrap_or(0));
        }
    }
    Ok(summary)
}
