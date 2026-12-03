//! Read-only integrity checking for a GTA VI game directory.
//!
//! The reference covers the game executable, `MicrosoftGame.Config`, every
//! DLL in the game root, and all files below the `data/` and `pack/`
//! directories. Extra files are reported as warnings but do not block
//! launching.

use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

const BASELINE_JSON: &str = include_str!("../assets/game-known-good.json");

#[derive(Clone, Debug, Deserialize)]
pub struct Baseline {
    #[serde(default)]
    pub title: String,
    #[serde(rename = "titleId", default)]
    pub title_id: String,
    pub version: String,
    pub files: Vec<ReferenceFile>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ReferenceFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// Hash of a sparse sample, used by the fast checker for huge archives.
    #[serde(default)]
    pub quick_sha256: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowResult {
    Ok,
    Different,
    Missing,
    Extra,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CheckMode {
    /// Full SHA-256 for small files, sparse sampling for large archives.
    #[default]
    Quick,
    /// Full SHA-256 for every file. Correct, but slow for data/pack.
    Full,
}

impl CheckMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Quick => "极速检测",
            Self::Full => "完整校验",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Quick => "关键文件完整校验；大型 data/pack 文件按 256 MB 间隔抽样校验",
            Self::Full => "逐字节校验全部文件，首次速度取决于磁盘读取速度",
        }
    }
}

impl RowResult {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "正常",
            Self::Different => "不一致",
            Self::Missing => "缺失",
            Self::Extra => "多余",
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileRow {
    pub path: String,
    pub expected_size: u64,
    pub actual_size: Option<u64>,
    pub expected_sha256: String,
    pub actual_sha256: Option<String>,
    pub result: RowResult,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct IntegrityReport {
    pub game_dir: PathBuf,
    pub version: String,
    pub title_id: String,
    pub fingerprint: String,
    pub mode: CheckMode,
    pub rows: Vec<FileRow>,
    pub ok: usize,
    pub different: usize,
    pub missing: usize,
    pub extra: usize,
    pub passed: bool,
}

impl IntegrityReport {
    pub fn summary(&self) -> String {
        if self.passed {
            format!(
                "{}通过：已校验 {} 个文件，参考版本 {}",
                self.mode.label(),
                self.rows.len() - self.extra,
                self.version
            )
        } else {
            format!(
                "校验未通过：{} 个不一致，{} 个缺失",
                self.different, self.missing
            )
        }
    }
}

pub enum CheckEvent {
    Progress {
        done: usize,
        total: usize,
        current: String,
    },
    Finished(Result<IntegrityReport, String>),
}

impl Baseline {
    pub fn bundled() -> Result<Self, String> {
        let baseline: Self = serde_json::from_str(BASELINE_JSON)
            .map_err(|error| format!("内置游戏基准无效：{error}"))?;
        baseline.validate()?;
        Ok(baseline)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version.trim().is_empty() {
            return Err("游戏基准缺少版本号".to_owned());
        }
        if self.files.is_empty() {
            return Err("游戏基准没有文件".to_owned());
        }
        let mut seen = BTreeMap::new();
        for file in &self.files {
            let invalid_component = file
                .path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..");
            if file.path.is_empty()
                || file.path.starts_with('/')
                || file.path.contains(['\\', ':'])
                || invalid_component
            {
                return Err(format!("无效的基准文件名：{}", file.path));
            }
            if file.sha256.len() != 64 || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(format!("无效的 SHA-256：{}", file.path));
            }
            if let Some(quick) = &file.quick_sha256 {
                if quick.len() != 64 || !quick.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err(format!("无效的快速 SHA-256：{}", file.path));
                }
            }
            let key = file.path.to_ascii_lowercase();
            if seen.insert(key, ()).is_some() {
                return Err(format!("基准文件重复：{}", file.path));
            }
        }
        Ok(())
    }

    pub fn fingerprint(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.version.as_bytes());
        hasher.update(b"\n");
        for file in &self.files {
            hasher.update(file.path.to_ascii_lowercase().as_bytes());
            hasher.update(b"|");
            hasher.update(file.size.to_string().as_bytes());
            hasher.update(b"|");
            hasher.update(file.sha256.to_ascii_lowercase().as_bytes());
            hasher.update(b"\n");
        }
        hex(hasher.finalize().as_slice())
    }
}

pub fn check_dir(
    game_dir: &Path,
    mode: CheckMode,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<IntegrityReport, String> {
    let baseline = Baseline::bundled()?;
    check_with_baseline(game_dir, &baseline, mode, progress)
}

fn collect_files(game_dir: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    if !game_dir.is_dir() {
        return Err(format!("游戏目录不存在：{}", game_dir.display()));
    }

    let mut files = BTreeMap::<String, PathBuf>::new();
    let entries = fs::read_dir(game_dir)
        .map_err(|error| format!("无法读取游戏目录 {}：{error}", game_dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                files.insert(name.to_ascii_lowercase(), path);
            }
        }
    }

    // Junctions and symlinks can point back up the tree. Track canonical
    // directories so an unexpected cycle cannot turn the check into a stack
    // overflow; cap the depth as a second line of defence.
    let mut visited = HashSet::new();
    if let Ok(canonical) = game_dir.canonicalize() {
        visited.insert(canonical);
    }
    for folder in ["data", "pack"] {
        let root = game_dir.join(folder);
        if root.is_dir() {
            collect_dir(&root, folder, &mut files, &mut visited, 0)?;
        }
    }
    Ok(files)
}

const MAX_SCAN_DEPTH: usize = 24;

fn collect_dir(
    dir: &Path,
    relative: &str,
    files: &mut BTreeMap<String, PathBuf>,
    visited: &mut HashSet<PathBuf>,
    depth: usize,
) -> Result<(), String> {
    if depth >= MAX_SCAN_DEPTH {
        return Ok(());
    }
    if let Ok(canonical) = dir.canonicalize() {
        if !visited.insert(canonical) {
            return Ok(());
        }
    }
    let entries =
        fs::read_dir(dir).map_err(|error| format!("无法读取目录 {}：{error}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let child_relative = format!("{relative}/{name}");
        if path.is_dir() {
            collect_dir(&path, &child_relative, files, visited, depth + 1)?;
        } else if path.is_file() {
            files.insert(child_relative.to_ascii_lowercase(), path);
        }
    }
    Ok(())
}

pub fn start_check(game_dir: PathBuf, mode: CheckMode) -> Result<Receiver<CheckEvent>, String> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("vic-integrity-check".to_owned())
        // The hashing buffers live on the heap, but leave generous stack for
        // filesystem metadata and SHA-256 internals.
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            let report = check_dir(&game_dir, mode, &mut |done, total, current| {
                let _ = tx.send(CheckEvent::Progress {
                    done,
                    total,
                    current: current.to_owned(),
                });
            });
            let _ = tx.send(CheckEvent::Finished(report));
        })
        .map_err(|error| format!("无法启动完整性检测：{error}"))?;
    Ok(rx)
}

fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    // Keep the 1 MiB I/O buffer off the worker stack.
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hex(hasher.finalize().as_slice()))
}

const QUICK_BLOCK: u64 = 1024 * 1024;
const QUICK_STRIDE: u64 = 256 * 1024 * 1024;

/// A sparse SHA-256 sample: one MiB every 256 MiB plus the final MiB.
/// This is deliberately much faster than reading multi-gigabyte RPF files,
/// while still covering the header, tail, and regularly spaced regions.
fn quick_sha256_file(path: &Path, size: u64) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut offsets = Vec::new();
    let mut offset = 0_u64;
    while offset < size {
        offsets.push(offset);
        offset = offset.saturating_add(QUICK_STRIDE);
    }
    if size > QUICK_BLOCK {
        offsets.push(size - QUICK_BLOCK);
    }
    offsets.sort_unstable();
    offsets.dedup();

    let mut hasher = Sha256::new();
    hasher.update(size.to_le_bytes());
    let mut buffer = vec![0_u8; QUICK_BLOCK as usize];
    for offset in offsets {
        let take = QUICK_BLOCK.min(size.saturating_sub(offset)) as usize;
        if take == 0 {
            continue;
        }
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut buffer[..take])?;
        hasher.update(offset.to_le_bytes());
        hasher.update(&buffer[..take]);
    }
    Ok(hex(hasher.finalize().as_slice()))
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(text, "{byte:02x}");
    }
    text
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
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

    fn temp_dir() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("vic-gamecheck-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn hash(bytes: &[u8]) -> String {
        hex(Sha256::digest(bytes).as_slice())
    }

    fn custom_baseline(files: Vec<ReferenceFile>) -> Baseline {
        Baseline {
            title: String::new(),
            title_id: "TEST".to_owned(),
            version: "1.0".to_owned(),
            files,
        }
    }

    #[test]
    fn bundled_baseline_is_valid_and_complete() {
        let baseline = Baseline::bundled().unwrap();
        assert_eq!(baseline.version, "1.0.2.1");
        assert_eq!(baseline.title_id, "7952987A");
        assert!(baseline.files.len() >= 18);
        assert!(baseline
            .files
            .iter()
            .any(|file| file.path == "game_scarlett_master.exe"));
        assert!(baseline
            .files
            .iter()
            .any(|file| file.path.starts_with("data/")));
        assert!(baseline
            .files
            .iter()
            .any(|file| file.path.starts_with("pack/")));
    }

    #[test]
    fn local_gta_quick_baseline_passes_when_configured() {
        let Ok(dir) = std::env::var("VIC_TEST_GAME_DIR") else {
            return;
        };
        let report = check_dir(Path::new(&dir), CheckMode::Quick, &mut |_, _, _| {})
            .expect("local baseline check should run");
        let expected = Baseline::bundled().unwrap().files.len();
        assert_eq!(
            report.ok, expected,
            "all bundled reference files should match"
        );
        assert!(
            report.passed,
            "baseline check failed: different={} missing={}",
            report.different, report.missing
        );
    }

    #[test]
    fn fingerprint_is_stable_and_changes_with_hash() {
        let baseline = Baseline::bundled().unwrap();
        assert_eq!(baseline.fingerprint(), baseline.fingerprint());
        let mut modified = baseline.clone();
        modified.files[0].sha256 = "0".repeat(64);
        assert_ne!(baseline.fingerprint(), modified.fingerprint());
    }

    #[test]
    fn reports_ok_and_extra_without_blocking() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("data")).unwrap();
        fs::create_dir_all(dir.join("pack")).unwrap();
        fs::write(dir.join("game.exe"), b"hello").unwrap();
        fs::write(dir.join("MicrosoftGame.Config"), b"cfg").unwrap();
        fs::write(dir.join("extra.dll"), b"extra").unwrap();
        fs::write(dir.join("data/keep.ttpf"), b"data").unwrap();
        let baseline = custom_baseline(vec![
            ReferenceFile {
                path: "game.exe".to_owned(),
                size: 5,
                sha256: hash(b"hello"),
                quick_sha256: None,
            },
            ReferenceFile {
                path: "MicrosoftGame.Config".to_owned(),
                size: 3,
                sha256: hash(b"cfg"),
                quick_sha256: None,
            },
            ReferenceFile {
                path: "data/keep.ttpf".to_owned(),
                size: 4,
                sha256: hash(b"data"),
                quick_sha256: None,
            },
        ]);

        // check_dir uses the bundled baseline, so exercise the row builder
        // through a minimal clone of its result semantics.
        let report =
            super::check_with_baseline(&dir, &baseline, CheckMode::Quick, &mut |_, _, _| {})
                .unwrap();
        assert!(report.passed);
        assert!(report.rows.iter().any(|row| row.result == RowResult::Extra));
        assert!(report.rows.iter().any(|row| row.path == "data/keep.ttpf"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn detects_missing_and_changed_files() {
        let dir = temp_dir();
        fs::write(dir.join("game.exe"), b"tampered").unwrap();
        fs::write(dir.join("MicrosoftGame.Config"), b"cfg").unwrap();
        let baseline = custom_baseline(vec![
            ReferenceFile {
                path: "game.exe".to_owned(),
                size: 5,
                sha256: hash(b"hello"),
                quick_sha256: None,
            },
            ReferenceFile {
                path: "MicrosoftGame.Config".to_owned(),
                size: 3,
                sha256: hash(b"cfg"),
                quick_sha256: None,
            },
            ReferenceFile {
                path: "missing.dll".to_owned(),
                size: 1,
                sha256: hash(b"x"),
                quick_sha256: None,
            },
        ]);

        let report =
            super::check_with_baseline(&dir, &baseline, CheckMode::Quick, &mut |_, _, _| {})
                .unwrap();
        assert!(!report.passed);
        assert_eq!(report.different, 1);
        assert_eq!(report.missing, 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_unsafe_or_invalid_baseline_entries() {
        let mut baseline = Baseline::bundled().unwrap();
        baseline.files[0].path = "../game.exe".to_owned();
        assert!(baseline.validate().is_err());

        let mut baseline = Baseline::bundled().unwrap();
        baseline.files[0].sha256 = "xyz".to_owned();
        assert!(baseline.validate().is_err());
    }
}

fn check_with_baseline(
    game_dir: &Path,
    baseline: &Baseline,
    mode: CheckMode,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<IntegrityReport, String> {
    let files = collect_files(game_dir)?;

    let total = baseline.files.len();
    let mut rows = Vec::new();
    for (index, reference) in baseline.files.iter().enumerate() {
        let key = reference.path.to_ascii_lowercase();
        progress(index, total, &reference.path);
        let Some(path) = files.get(&key) else {
            rows.push(FileRow {
                path: reference.path.clone(),
                expected_size: reference.size,
                actual_size: None,
                expected_sha256: reference.sha256.clone(),
                actual_sha256: None,
                result: RowResult::Missing,
                note: "文件不存在".to_owned(),
            });
            continue;
        };
        let actual_size = fs::metadata(path).ok().map(|meta| meta.len());
        if actual_size != Some(reference.size) {
            rows.push(FileRow {
                path: reference.path.clone(),
                expected_size: reference.size,
                actual_size,
                expected_sha256: reference.sha256.clone(),
                actual_sha256: None,
                result: RowResult::Different,
                note: "大小不一致".to_owned(),
            });
            continue;
        }
        let is_large_archive = reference.size >= 64 * 1024 * 1024
            && (reference.path.starts_with("data/") || reference.path.starts_with("pack/"));
        let quick = matches!(mode, CheckMode::Quick)
            && reference.quick_sha256.is_some()
            && is_large_archive;
        let expected = if quick {
            reference.quick_sha256.as_deref().unwrap_or_default()
        } else {
            reference.sha256.as_str()
        };
        let actual = if quick {
            quick_sha256_file(path, reference.size)
        } else {
            sha256_file(path)
        };
        match actual {
            Ok(actual) => {
                let ok = actual.eq_ignore_ascii_case(expected);
                rows.push(FileRow {
                    path: reference.path.clone(),
                    expected_size: reference.size,
                    actual_size,
                    expected_sha256: reference.sha256.clone(),
                    actual_sha256: Some(actual),
                    result: if ok {
                        RowResult::Ok
                    } else {
                        RowResult::Different
                    },
                    note: if quick {
                        if ok {
                            "极速抽样匹配"
                        } else {
                            "极速抽样不一致"
                        }
                    } else if ok {
                        "SHA-256 匹配"
                    } else {
                        "SHA-256 不一致"
                    }
                    .to_owned(),
                });
            }
            Err(error) => rows.push(FileRow {
                path: reference.path.clone(),
                expected_size: reference.size,
                actual_size,
                expected_sha256: reference.sha256.clone(),
                actual_sha256: None,
                result: RowResult::Different,
                note: error.to_string(),
            }),
        }
    }
    let known: BTreeMap<String, ()> = baseline
        .files
        .iter()
        .map(|file| (file.path.to_ascii_lowercase(), ()))
        .collect();
    for (key, path) in &files {
        // Keep the old warning behaviour for extra root DLLs, and warn about
        // any untracked file inside data/ or pack/.
        let is_nested = key.contains('/');
        if known.contains_key(key) || (!is_nested && !key.ends_with(".dll")) {
            continue;
        }
        rows.push(FileRow {
            path: if is_nested {
                key.clone()
            } else {
                path.file_name().unwrap().to_string_lossy().into_owned()
            },
            expected_size: 0,
            actual_size: fs::metadata(path).ok().map(|meta| meta.len()),
            expected_sha256: String::new(),
            actual_sha256: None,
            result: RowResult::Extra,
            note: if is_nested {
                "参考清单外，仅作提示".to_owned()
            } else {
                "参考清单外的 DLL，仅作提示".to_owned()
            },
        });
    }
    let count = |result| rows.iter().filter(|row| row.result == result).count();
    let (ok, different, missing, extra) = (
        count(RowResult::Ok),
        count(RowResult::Different),
        count(RowResult::Missing),
        count(RowResult::Extra),
    );
    Ok(IntegrityReport {
        game_dir: game_dir.to_path_buf(),
        version: baseline.version.clone(),
        title_id: baseline.title_id.clone(),
        fingerprint: baseline.fingerprint(),
        mode,
        rows,
        ok,
        different,
        missing,
        extra,
        passed: different == 0 && missing == 0,
    })
}
