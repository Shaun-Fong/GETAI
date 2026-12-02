//! Per-branch cache and shared data locations.
//!
//! Builds from the same branch share one cache directory. The data directory is
//! shared by every branch so a save can move between Victory forks without being
//! copied by hand.

use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

use crate::packages::Package;

#[derive(Clone, Debug)]
pub struct BranchStorage {
    pub branch_id: String,
    pub branch_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub data_dir: PathBuf,
}

impl BranchStorage {
    pub fn for_package(package: &Package, working_dir: &Path, cache_override: &str) -> Self {
        let branch_dir = package
            .install_dir(working_dir)
            .parent()
            .unwrap_or(working_dir)
            .to_path_buf();
        let cache_dir = resolve_cache_path(&branch_dir, working_dir, cache_override);
        Self {
            branch_id: package.id.clone(),
            branch_dir,
            cache_dir,
            data_dir: data_dir(working_dir),
        }
    }

    pub fn ensure_dirs(&self) -> Result<(), String> {
        fs::create_dir_all(&self.cache_dir)
            .map_err(|error| format!("无法创建缓存目录 {}：{error}", self.cache_dir.display()))?;
        fs::create_dir_all(&self.data_dir)
            .map_err(|error| format!("无法创建存档目录 {}：{error}", self.data_dir.display()))
    }

    pub fn apply_environment(&self, env: &mut BTreeMap<String, String>) {
        apply_branch_environment(
            &self.branch_id,
            &self.cache_dir.to_string_lossy(),
            &self.data_dir.to_string_lossy(),
            env,
        );
    }
}

/// Inject the cache/data variables understood by each upstream runtime.
///
/// `VIC_*` is always present for diagnostics and future forks. The upstream
/// names below are taken from each project's config loader:
/// - Darner: DARNER_CACHE_DIR / DARNER_DATA_DIR
/// - Mandy: LEONIDA_CACHE_DIR / LEONIDA_DATA_DIR
/// - victory-amd (JAXE): JAXE_CACHE_DIR / JAXE_DATA_DIR
/// - ReVIctory / Foxhound / VIctory-NVIDIA: VICTORY_CACHE_DIR / VICTORY_DATA_DIR
fn apply_branch_environment(
    branch_id: &str,
    cache: &str,
    data: &str,
    env: &mut BTreeMap<String, String>,
) {
    env.insert("VIC_CACHE_DIR".to_owned(), cache.to_owned());
    env.insert("VIC_DATA_DIR".to_owned(), data.to_owned());

    let (cache_key, data_key) = match branch_id {
        "darner" => ("DARNER_CACHE_DIR", "DARNER_DATA_DIR"),
        "mandy" => ("LEONIDA_CACHE_DIR", "LEONIDA_DATA_DIR"),
        "victory-amd" => ("JAXE_CACHE_DIR", "JAXE_DATA_DIR"),
        "revictory" | "foxhound" | "nvidia" => ("VICTORY_CACHE_DIR", "VICTORY_DATA_DIR"),
        _ => return,
    };
    env.insert(cache_key.to_owned(), cache.to_owned());
    env.insert(data_key.to_owned(), data.to_owned());
}

pub fn default_cache_dir(package: &Package, working_dir: &Path) -> PathBuf {
    package
        .install_dir(working_dir)
        .parent()
        .unwrap_or(working_dir)
        .join("cache")
}

pub fn data_dir(working_dir: &Path) -> PathBuf {
    working_dir.join("data")
}

/// Resolve a user supplied cache path. Empty input means "use the branch
/// default"; relative paths are relative to the launcher working directory.
pub fn resolve_cache_path(branch_dir: &Path, working_dir: &Path, input: &str) -> PathBuf {
    let input = input.trim().trim_matches('"');
    if input.is_empty() {
        return branch_dir.join("cache");
    }
    let path = PathBuf::from(input);
    if path.is_absolute() {
        path
    } else {
        working_dir.join(path)
    }
}

#[derive(Clone, Debug, Default)]
pub struct CacheStats {
    pub path: PathBuf,
    pub exists: bool,
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
    pub modified: Option<SystemTime>,
    pub error: Option<String>,
}

pub fn cache_stats(path: &Path) -> CacheStats {
    let mut stats = CacheStats {
        path: path.to_path_buf(),
        exists: path.is_dir(),
        ..CacheStats::default()
    };
    if !stats.exists {
        if path.exists() {
            stats.error = Some("路径不是文件夹".to_owned());
        }
        return stats;
    }
    if let Err(error) = scan_cache(path, &mut stats, 0) {
        stats.error = Some(error);
    }
    stats
}

fn scan_cache(path: &Path, stats: &mut CacheStats, depth: usize) -> Result<(), String> {
    if depth > 48 {
        return Err("缓存目录层级过深".to_owned());
    }
    let entries = fs::read_dir(path)
        .map_err(|error| format!("无法读取缓存目录 {}：{error}", path.display()))?;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            stats.dirs = stats.dirs.saturating_add(1);
            if let Err(error) = scan_cache(&entry.path(), stats, depth + 1) {
                stats.error.get_or_insert(error);
            }
        } else if file_type.is_file() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            stats.files = stats.files.saturating_add(1);
            stats.bytes = stats.bytes.saturating_add(metadata.len());
            if let Ok(modified) = metadata.modified() {
                stats.modified = Some(stats.modified.map_or(modified, |old| old.max(modified)));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Default)]
pub struct ClearSummary {
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
}

/// Delete the *contents* of a cache directory while keeping the directory
/// itself. `protected` is the launcher working directory; it and anything that
/// contains it are refused so a mistyped path cannot wipe the installation.
pub fn clear_cache(path: &Path, protected: &Path) -> Result<ClearSummary, String> {
    let target = normalize_path(path);
    let protected = normalize_path(protected);
    if target.parent().is_none() {
        return Err("拒绝清空磁盘根目录".to_owned());
    }
    if target == protected || protected.starts_with(&target) {
        return Err("拒绝清空启动器工作目录或其上级目录".to_owned());
    }
    if let Ok(metadata) = fs::symlink_metadata(&target) {
        if metadata.file_type().is_symlink() {
            return Err("缓存目录不能是符号链接".to_owned());
        }
        if !target.is_dir() {
            return Err("缓存路径不是文件夹".to_owned());
        }
    } else {
        fs::create_dir_all(&target)
            .map_err(|error| format!("无法创建缓存目录 {}：{error}", target.display()))?;
        return Ok(ClearSummary::default());
    }

    let mut summary = ClearSummary::default();
    let entries = fs::read_dir(&target)
        .map_err(|error| format!("无法读取缓存目录 {}：{error}", target.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("无法读取缓存条目：{error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("无法读取缓存条目类型：{error}"))?;
        if file_type.is_dir() && !file_type.is_symlink() {
            let stats = cache_stats(&entry.path());
            summary.files = summary.files.saturating_add(stats.files);
            summary.dirs = summary.dirs.saturating_add(stats.dirs + 1);
            summary.bytes = summary.bytes.saturating_add(stats.bytes);
            fs::remove_dir_all(entry.path())
                .map_err(|error| format!("无法删除 {}：{error}", entry.path().display()))?;
        } else {
            if let Ok(metadata) = entry.metadata() {
                summary.bytes = summary.bytes.saturating_add(metadata.len());
            }
            summary.files = summary.files.saturating_add(1);
            remove_file_or_link(&entry.path())?;
        }
    }
    Ok(summary)
}

fn remove_file_or_link(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(first) => match fs::remove_dir(path) {
            Ok(()) => Ok(()),
            Err(_) => Err(format!("无法删除 {}：{first}", path.display())),
        },
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("vic-storage-{name}-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn relative_override_is_based_on_working_dir() {
        let branch = PathBuf::from(r"C:\Vic\packages\TrustNo1-Coder_Darner");
        let working = PathBuf::from(r"C:\Vic");
        assert_eq!(
            resolve_cache_path(&branch, &working, "custom-cache"),
            working.join("custom-cache")
        );
        assert_eq!(
            resolve_cache_path(&branch, &working, ""),
            branch.join("cache")
        );
    }

    #[test]
    fn stats_and_clear_walk_the_cache_recursively() {
        let root = temp_dir("clear");
        let cache = root.join("cache");
        let nested = cache.join("shaders").join("pipeline");
        fs::create_dir_all(&nested).unwrap();
        fs::write(cache.join("one.txt"), b"12345").unwrap();
        fs::write(nested.join("two.bin"), b"67890").unwrap();

        let stats = cache_stats(&cache);
        assert!(stats.exists);
        assert_eq!(stats.files, 2);
        assert_eq!(stats.bytes, 10);
        assert!(stats.modified.is_some());

        let summary = clear_cache(&cache, &root).unwrap();
        assert_eq!(summary.files, 2);
        assert_eq!(summary.bytes, 10);
        assert!(cache.is_dir());
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn every_upstream_gets_its_cache_and_data_variables() {
        let cases = [
            ("darner", "DARNER_CACHE_DIR", "DARNER_DATA_DIR"),
            ("mandy", "LEONIDA_CACHE_DIR", "LEONIDA_DATA_DIR"),
            ("victory-amd", "JAXE_CACHE_DIR", "JAXE_DATA_DIR"),
            ("revictory", "VICTORY_CACHE_DIR", "VICTORY_DATA_DIR"),
            ("foxhound", "VICTORY_CACHE_DIR", "VICTORY_DATA_DIR"),
            ("nvidia", "VICTORY_CACHE_DIR", "VICTORY_DATA_DIR"),
        ];

        for (id, cache_key, data_key) in cases {
            let mut env = BTreeMap::new();
            apply_branch_environment(id, r"C:\cache", r"C:\data", &mut env);
            assert_eq!(env.get(cache_key).map(String::as_str), Some(r"C:\cache"));
            assert_eq!(env.get(data_key).map(String::as_str), Some(r"C:\data"));
            assert_eq!(
                env.get("VIC_CACHE_DIR").map(String::as_str),
                Some(r"C:\cache")
            );
            assert_eq!(
                env.get("VIC_DATA_DIR").map(String::as_str),
                Some(r"C:\data")
            );
        }
    }

    #[test]
    fn clear_refuses_working_directory() {
        let root = temp_dir("protect");
        let error = clear_cache(&root, &root).unwrap_err();
        assert!(error.contains("工作目录"));
        fs::write(root.join("keep.txt"), b"keep").unwrap();
        assert!(root.join("keep.txt").is_file());
        let _ = fs::remove_dir_all(root);
    }
}
