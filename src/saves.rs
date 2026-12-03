//! Shared 7952987A save archives used by the Tools page.
//!
//! The archive layout is deliberately fixed:
//!
//! ```text
//! 7952987A/
//! 7952987A/saves/
//! 7952987A/saves/...
//! ```
//!
//! Import only accepts a real saves directory, extracts it into staging first, and
//! swaps it in with a backup so a failed import cannot destroy the current save.

use std::{
    fs::{self, File},
    io,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

pub const SAVE_FOLDER: &str = "7952987A";
pub const SAVES_DIR: &str = "saves";
const IMPORT_LIMIT: u64 = 32 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct SaveSummary {
    pub files: u64,
    pub bytes: u64,
    pub path: PathBuf,
}

pub fn saves_dir(data_root: &Path) -> PathBuf {
    data_root.join(SAVE_FOLDER).join(SAVES_DIR)
}

pub fn export_zip(data_root: &Path, destination: &Path) -> Result<SaveSummary, String> {
    let source = saves_dir(data_root);
    if !source.is_dir() {
        return Err(format!("共享存档目录不存在：{}", source.display()));
    }
    if is_symlink(&source) {
        return Err("共享存档目录不能是符号链接".to_owned());
    }
    let Some(parent) = destination.parent() else {
        return Err("导出路径无效".to_owned());
    };
    fs::create_dir_all(parent)
        .map_err(|error| format!("无法创建导出目录 {}：{error}", parent.display()))?;

    let unique = unique_suffix();
    let partial = parent.join(format!(".vic-saves-export-{unique}.zip"));
    let result = (|| {
        let file = File::create(&partial)
            .map_err(|error| format!("无法创建导出文件 {}：{error}", partial.display()))?;
        let mut writer = ZipWriter::new(file);
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(0o644);
        writer
            .add_directory(format!("{SAVE_FOLDER}/"), options)
            .map_err(|error| format!("无法写入压缩包目录：{error}"))?;
        writer
            .add_directory(format!("{SAVE_FOLDER}/{SAVES_DIR}/"), options)
            .map_err(|error| format!("无法写入压缩包目录：{error}"))?;

        let mut summary = SaveSummary {
            path: destination.to_path_buf(),
            ..SaveSummary::default()
        };
        write_tree(&mut writer, &source, &source, &mut summary, options)?;
        writer
            .finish()
            .map_err(|error| format!("无法完成压缩包：{error}"))?;
        Ok::<_, String>(summary)
    })();

    let mut summary = match result {
        Ok(summary) => summary,
        Err(error) => {
            let _ = fs::remove_file(&partial);
            return Err(error);
        }
    };

    if destination.exists() {
        if destination.is_dir() {
            let _ = fs::remove_file(&partial);
            return Err("导出位置是一个文件夹".to_owned());
        }
        fs::remove_file(destination).map_err(|error| format!("无法覆盖已有导出文件：{error}"))?;
    }
    if let Err(error) = fs::rename(&partial, destination) {
        let _ = fs::remove_file(&partial);
        return Err(format!("无法保存导出文件：{error}"));
    }
    summary.path = destination.to_path_buf();
    Ok(summary)
}

fn write_tree(
    writer: &mut ZipWriter<File>,
    directory: &Path,
    base: &Path,
    summary: &mut SaveSummary,
    options: SimpleFileOptions,
) -> Result<(), String> {
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("无法读取存档目录 {}：{error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("无法读取存档条目：{error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("无法读取存档条目类型：{error}"))?;
        if file_type.is_symlink() {
            return Err(format!("存档目录包含符号链接：{}", entry.path().display()));
        }
        let relative = entry
            .path()
            .strip_prefix(base)
            .map_err(|_| "无法计算存档相对路径".to_owned())?
            .to_path_buf();
        let archive_name = archive_path(&relative)?;
        if file_type.is_dir() {
            let name = format!("{SAVE_FOLDER}/{SAVES_DIR}/{archive_name}/");
            writer
                .add_directory(name, options)
                .map_err(|error| format!("无法写入目录 {archive_name}：{error}"))?;
            write_tree(writer, &entry.path(), base, summary, options)?;
        } else if file_type.is_file() {
            let name = format!("{SAVE_FOLDER}/{SAVES_DIR}/{archive_name}");
            writer
                .start_file(name, options)
                .map_err(|error| format!("无法写入存档文件 {archive_name}：{error}"))?;
            let mut input = File::open(entry.path())
                .map_err(|error| format!("无法读取 {}：{error}", entry.path().display()))?;
            let bytes = io::copy(&mut input, writer)
                .map_err(|error| format!("无法压缩 {}：{error}", entry.path().display()))?;
            summary.files = summary.files.saturating_add(1);
            summary.bytes = summary.bytes.saturating_add(bytes);
        } else {
            return Err(format!(
                "存档目录包含不支持的文件：{}",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

pub fn import_zip(archive_path: &Path, data_root: &Path) -> Result<SaveSummary, String> {
    let data_root = if data_root.is_absolute() {
        data_root.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(data_root)
    };
    let saves = saves_dir(&data_root);
    if let Some(parent) = saves.parent() {
        if let Ok(metadata) = fs::symlink_metadata(parent) {
            if metadata.file_type().is_symlink() {
                return Err("存档目录不能是符号链接".to_owned());
            }
        }
    }
    if let Ok(metadata) = fs::symlink_metadata(&saves) {
        if metadata.file_type().is_symlink() {
            return Err("存档目录不能是符号链接".to_owned());
        }
        if !saves.is_dir() {
            return Err(format!("存档路径不是文件夹：{}", saves.display()));
        }
    }

    let staging = data_root.join(format!(".vic-saves-import-{}", unique_suffix()));
    let staging_saves = saves_dir(&staging);
    fs::create_dir_all(&staging_saves).map_err(|error| format!("无法创建临时解压目录：{error}"))?;

    let result = (|| {
        let file =
            File::open(archive_path).map_err(|error| format!("无法打开存档压缩包：{error}"))?;
        let mut archive =
            ZipArchive::new(file).map_err(|error| format!("不是有效的 ZIP 压缩包：{error}"))?;
        let mut found = false;
        let mut total = 0_u64;
        let mut summary = SaveSummary {
            path: saves.clone(),
            ..SaveSummary::default()
        };

        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|error| format!("无法读取压缩包条目：{error}"))?;
            let Some(relative) = entry.enclosed_name() else {
                return Err("压缩包包含不安全的路径".to_owned());
            };
            if relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            {
                return Err("压缩包包含不安全的路径".to_owned());
            }
            let Some(inner) = save_relative(&relative) else {
                continue;
            };
            if entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
            {
                return Err("压缩包包含符号链接".to_owned());
            }
            found = true;
            let destination = staging_saves.join(&inner);
            if !destination.starts_with(&staging_saves) {
                return Err("压缩包包含不安全的路径".to_owned());
            }
            if entry.is_dir() {
                fs::create_dir_all(&destination)
                    .map_err(|error| format!("无法创建存档目录：{error}"))?;
                continue;
            }
            total = total.saturating_add(entry.size());
            if total > IMPORT_LIMIT {
                return Err("存档解压后过大".to_owned());
            }
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(|error| format!("无法创建存档目录：{error}"))?;
            }
            let mut output =
                File::create(&destination).map_err(|error| format!("无法写入存档文件：{error}"))?;
            io::copy(&mut entry, &mut output)
                .map_err(|error| format!("无法解压存档文件：{error}"))?;
            summary.files = summary.files.saturating_add(1);
            summary.bytes = summary.bytes.saturating_add(entry.size());
        }

        if !found || !staging_saves.is_dir() {
            return Err("压缩包内没有 7952987A/saves 目录".to_owned());
        }
        Ok::<_, String>(summary)
    })();

    let mut summary = match result {
        Ok(summary) => summary,
        Err(error) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
    };

    let Some(archive_root) = saves.parent() else {
        let _ = fs::remove_dir_all(&staging);
        return Err("共享存档目录无效".to_owned());
    };
    if let Err(error) = fs::create_dir_all(archive_root) {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("无法创建共享存档目录：{error}"));
    }

    let backup = data_root.join(format!(".vic-saves-backup-{}", unique_suffix()));
    let had_existing = saves.exists();
    if had_existing {
        if let Err(error) = fs::rename(&saves, &backup) {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("无法备份原存档：{error}"));
        }
    }
    if let Err(error) = fs::rename(&staging_saves, &saves) {
        if had_existing {
            let _ = fs::rename(&backup, &saves);
        }
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("无法替换存档目录：{error}"));
    }
    let _ = fs::remove_dir_all(&staging);
    if had_existing {
        let _ = fs::remove_dir_all(&backup);
    }
    summary.path = saves;
    Ok(summary)
}

pub fn import_dir(source: &Path, data_root: &Path) -> Result<SaveSummary, String> {
    import_dir_with_progress(source, data_root, |_| {})
}

/// Import a real saves directory (for example one of the per-fork
/// LocalAppData folders) over the shared saves directory.
///
/// The source is fully copied into staging before the current shared saves are
/// swapped out, so a failed copy never leaves the shared slot half-written.
pub fn import_dir_with_progress(
    source: &Path,
    data_root: &Path,
    mut progress: impl FnMut(f32),
) -> Result<SaveSummary, String> {
    let data_root = if data_root.is_absolute() {
        data_root.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(data_root)
    };
    if !source.is_dir() {
        return Err(format!("本地存档目录不存在：{}", source.display()));
    }
    if is_symlink(source) {
        return Err("本地存档目录不能是符号链接".to_owned());
    }

    let saves = saves_dir(&data_root);
    if let Some(parent) = saves.parent() {
        if let Ok(metadata) = fs::symlink_metadata(parent) {
            if metadata.file_type().is_symlink() {
                return Err("存档目录不能是符号链接".to_owned());
            }
        }
    }
    if let Ok(metadata) = fs::symlink_metadata(&saves) {
        if metadata.file_type().is_symlink() {
            return Err("存档目录不能是符号链接".to_owned());
        }
        if !saves.is_dir() {
            return Err(format!("存档路径不是文件夹：{}", saves.display()));
        }
    }

    if let (Ok(source_path), Ok(saves_path)) = (fs::canonicalize(source), fs::canonicalize(&saves))
    {
        if source_path == saves_path
            || source_path.starts_with(&saves_path)
            || saves_path.starts_with(&source_path)
        {
            return Err("源目录不能与当前共享存档目录重叠".to_owned());
        }
    }

    let total = measure_tree(source, 0)?;
    if total > IMPORT_LIMIT {
        return Err("存档目录过大".to_owned());
    }

    let staging = data_root.join(format!(".vic-saves-import-{}", unique_suffix()));
    let staging_saves = saves_dir(&staging);
    fs::create_dir_all(&staging_saves).map_err(|error| format!("无法创建临时解压目录：{error}"))?;
    progress(0.0);

    let result = (|| {
        let mut summary = SaveSummary {
            path: saves.clone(),
            ..SaveSummary::default()
        };
        let mut copied = 0_u64;
        copy_tree(
            source,
            &staging_saves,
            &mut summary,
            &mut copied,
            total,
            &mut progress,
        )?;
        progress(1.0);
        Ok::<_, String>(summary)
    })();

    let mut summary = match result {
        Ok(summary) => summary,
        Err(error) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
    };

    let Some(archive_root) = saves.parent() else {
        let _ = fs::remove_dir_all(&staging);
        return Err("共享存档目录无效".to_owned());
    };
    if let Err(error) = fs::create_dir_all(archive_root) {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("无法创建共享存档目录：{error}"));
    }

    let backup = data_root.join(format!(".vic-saves-backup-{}", unique_suffix()));
    let had_existing = saves.exists();
    if had_existing {
        if let Err(error) = fs::rename(&saves, &backup) {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("无法备份原存档：{error}"));
        }
    }
    if let Err(error) = fs::rename(&staging_saves, &saves) {
        if had_existing {
            let _ = fs::rename(&backup, &saves);
        }
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("无法替换存档目录：{error}"));
    }
    let _ = fs::remove_dir_all(&staging);
    if had_existing {
        let _ = fs::remove_dir_all(&backup);
    }
    summary.path = saves;
    Ok(summary)
}

fn measure_tree(directory: &Path, depth: usize) -> Result<u64, String> {
    if depth > 48 {
        return Err("存档目录层级过深".to_owned());
    }
    let mut total = 0_u64;
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("无法读取存档目录 {}：{error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("无法读取存档条目：{error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("无法读取存档条目类型：{error}"))?;
        if file_type.is_symlink() {
            return Err(format!("存档目录包含符号链接：{}", entry.path().display()));
        }
        if file_type.is_dir() {
            total = total.saturating_add(measure_tree(&entry.path(), depth + 1)?);
        } else if file_type.is_file() {
            total = total.saturating_add(
                entry
                    .metadata()
                    .map_err(|error| format!("无法读取存档文件信息：{error}"))?
                    .len(),
            );
        } else {
            return Err(format!(
                "存档目录包含不支持的文件：{}",
                entry.path().display()
            ));
        }
    }
    Ok(total)
}

fn copy_tree(
    source: &Path,
    destination: &Path,
    summary: &mut SaveSummary,
    copied: &mut u64,
    total: u64,
    progress: &mut impl FnMut(f32),
) -> Result<(), String> {
    fs::create_dir_all(destination)
        .map_err(|error| format!("无法创建存档目录 {}：{error}", destination.display()))?;
    let entries = fs::read_dir(source)
        .map_err(|error| format!("无法读取存档目录 {}：{error}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("无法读取存档条目：{error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("无法读取存档条目类型：{error}"))?;
        if file_type.is_symlink() {
            return Err(format!("存档目录包含符号链接：{}", entry.path().display()));
        }
        let target = destination.join(entry.file_name());
        if file_type.is_dir() {
            copy_tree(&entry.path(), &target, summary, copied, total, progress)?;
        } else if file_type.is_file() {
            let size = entry
                .metadata()
                .map_err(|error| format!("无法读取存档文件信息：{error}"))?
                .len();
            fs::copy(entry.path(), &target)
                .map_err(|error| format!("无法复制存档文件 {}：{error}", entry.path().display()))?;
            summary.files = summary.files.saturating_add(1);
            summary.bytes = summary.bytes.saturating_add(size);
            *copied = copied.saturating_add(size);
            if total > 0 {
                progress((*copied as f64 / total as f64).clamp(0.0, 1.0) as f32);
            }
        } else {
            return Err(format!(
                "存档目录包含不支持的文件：{}",
                entry.path().display()
            ));
        }
    }
    Ok(())
}

fn save_relative(path: &Path) -> Option<PathBuf> {
    let base = Path::new(SAVE_FOLDER).join(SAVES_DIR);
    if path == base {
        return Some(PathBuf::new());
    }
    path.strip_prefix(&base).ok().map(Path::to_path_buf)
}

fn archive_path(path: &Path) -> Result<String, String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(
                part.to_str()
                    .ok_or_else(|| "存档文件名不是有效的 UTF-8".to_owned())?,
            ),
            _ => return Err("存档目录包含不安全的路径".to_owned()),
        }
    }
    if parts.is_empty() {
        return Err("存档目录包含空路径".to_owned());
    }
    Ok(parts.join("/"))
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{}-{nanos}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn temp_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "vic-saves-{name}-{}-{}",
            std::process::id(),
            unique_suffix()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn seed_saves(data_root: &Path) {
        let saves = saves_dir(data_root);
        fs::create_dir_all(saves.join("slot-1")).unwrap();
        fs::write(saves.join("slot-1").join("save.dat"), b"victory-save").unwrap();
        fs::write(saves.join("settings.dat"), b"settings").unwrap();
    }

    #[test]
    fn export_and_import_round_trip() {
        let root = temp_dir("roundtrip");
        let source = root.join("source");
        seed_saves(&source);
        let archive = root.join("7952987A.zip");
        let exported = export_zip(&source, &archive).unwrap();
        assert_eq!(exported.files, 2);
        assert!(archive.is_file());

        let file = File::open(&archive).unwrap();
        let mut zip = ZipArchive::new(file).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|index| zip.by_index(index).unwrap().name().to_owned())
            .collect();
        assert!(names.contains(&"7952987A/".to_owned()));
        assert!(names.contains(&"7952987A/saves/".to_owned()));
        assert!(names.contains(&"7952987A/saves/slot-1/save.dat".to_owned()));

        let target = root.join("target");
        seed_saves(&target);
        let imported = import_zip(&archive, &target).unwrap();
        assert_eq!(imported.files, 2);
        assert_eq!(
            fs::read(saves_dir(&target).join("slot-1/save.dat")).unwrap(),
            b"victory-save"
        );
        assert_eq!(
            fs::read(saves_dir(&target).join("settings.dat")).unwrap(),
            b"settings"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn import_rejects_archive_without_saves() {
        let root = temp_dir("invalid");
        let archive = root.join("bad.zip");
        let file = File::create(&archive).unwrap();
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        zip.add_directory("7952987A/", options).unwrap();
        zip.start_file("7952987A/other.txt", options).unwrap();
        zip.write_all(b"no").unwrap();
        zip.finish().unwrap();

        let target = root.join("target");
        seed_saves(&target);
        let error = import_zip(&archive, &target).unwrap_err();
        assert!(error.contains("7952987A/saves"));
        assert_eq!(
            fs::read(saves_dir(&target).join("settings.dat")).unwrap(),
            b"settings"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn imports_and_re_exports_repository_sample() {
        let archive = Path::new(env!("CARGO_MANIFEST_DIR")).join("7952987A.zip");
        if !archive.is_file() {
            return;
        }
        let root = temp_dir("sample");
        let data = root.join("data");
        let imported = import_zip(&archive, &data).unwrap();
        assert!(imported.files > 0);
        assert!(saves_dir(&data).join("0009000000000001").is_dir());

        let exported = root.join("roundtrip.zip");
        export_zip(&data, &exported).unwrap();
        let file = File::open(&exported).unwrap();
        let mut zip = ZipArchive::new(file).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|index| zip.by_index(index).unwrap().name().to_owned())
            .collect();
        assert!(names.contains(&"7952987A/saves/".to_owned()));
        assert!(names
            .iter()
            .any(|name| name.starts_with("7952987A/saves/0009000000000001/")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn import_replaces_existing_saves() {
        let root = temp_dir("replace");
        let source = root.join("source");
        seed_saves(&source);
        let archive = root.join("saves.zip");
        export_zip(&source, &archive).unwrap();

        let target = root.join("target");
        fs::create_dir_all(saves_dir(&target).join("old-slot")).unwrap();
        fs::write(saves_dir(&target).join("old-slot/old.sav"), b"old").unwrap();
        import_zip(&archive, &target).unwrap();
        assert!(!saves_dir(&target).join("old-slot").exists());
        assert!(saves_dir(&target).join("slot-1/save.dat").is_file());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn import_directory_replaces_existing_saves_and_reports_progress() {
        let root = temp_dir("dir-replace");
        let seeded = root.join("local-saves");
        seed_saves(&seeded);
        let source = saves_dir(&seeded);
        let target = root.join("target");
        fs::create_dir_all(saves_dir(&target).join("old-slot")).unwrap();
        fs::write(saves_dir(&target).join("old-slot/old.sav"), b"old").unwrap();

        let mut reported = Vec::new();
        let imported =
            import_dir_with_progress(&source, &target, |value| reported.push(value)).unwrap();
        assert_eq!(imported.files, 2);
        assert!(!saves_dir(&target).join("old-slot").exists());
        assert_eq!(
            fs::read(saves_dir(&target).join("slot-1/save.dat")).unwrap(),
            b"victory-save"
        );
        assert_eq!(reported.first().copied(), Some(0.0));
        assert_eq!(reported.last().copied(), Some(1.0));
        let _ = fs::remove_dir_all(root);
    }
}
