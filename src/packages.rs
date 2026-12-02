//! Release package catalogue and controlled launch manifests.
//!
//! Every Victory fork is published as a release asset plus a JSON launch
//! manifest. Vic never invents command-line options: it only exposes the
//! parameters described by the manifest.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::update::proxy_url;

#[derive(Clone, Debug, Deserialize)]
pub struct PackageAsset {
    pub url: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub repo: String,
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub source_commit: String,
    #[serde(default)]
    pub source_branch: String,
    #[serde(default = "default_platform")]
    pub platform: String,
    #[serde(default)]
    pub license: String,
    pub version: String,
    #[serde(default)]
    pub channel: String,
    /// Whether this build has passed review. Legacy catalogue entries without
    /// the field are treated as reviewed.
    #[serde(default = "default_reviewed")]
    pub reviewed: bool,
    #[serde(default)]
    pub built_at: String,
    /// Small compatibility badges shown under the branch name.
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default = "default_source_available")]
    pub source_available: bool,
    #[serde(default)]
    pub note: String,
    pub asset: PackageAsset,
    pub launch: LaunchManifest,
}

fn default_source_available() -> bool {
    true
}

fn default_reviewed() -> bool {
    true
}

fn default_platform() -> String {
    "windows-x86_64".to_owned()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PackageConfig {
    #[serde(default)]
    pub schema: u32,
    #[serde(default)]
    pub values: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct LaunchManifest {
    #[serde(default = "default_executable")]
    pub executable: String,
    pub game: GameSpec,
    #[serde(default)]
    pub base_args: Vec<String>,
    /// Fixed environment variables, with {package}, {game_dir}, {working_dir},
    /// {data} and {localappdata} placeholders expanded at launch time.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub parameters: Vec<LaunchParameter>,
    #[serde(default)]
    pub notes: Vec<String>,
}

fn default_executable() -> String {
    if cfg!(windows) {
        "victory.exe".to_owned()
    } else {
        "victory".to_owned()
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct GameSpec {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub file_name: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct LaunchParameter {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub group: String,
    pub control: ParamControl,
    pub apply: ParamApply,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParamControl {
    Select {
        default: String,
        #[serde(default)]
        choices: Vec<ParamChoice>,
    },
    Toggle {
        default: bool,
    },
    Number {
        default: i64,
        #[serde(default)]
        min: i64,
        #[serde(default)]
        max: i64,
        #[serde(default = "default_step")]
        step: i64,
    },
    Decimal {
        default: f64,
        #[serde(default)]
        min: f64,
        #[serde(default)]
        max: f64,
        #[serde(default = "default_decimal_step")]
        step: f64,
    },
}

fn default_step() -> i64 {
    1
}

fn default_decimal_step() -> f64 {
    0.1
}

#[derive(Clone, Debug, Deserialize)]
pub struct ParamChoice {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParamApply {
    Flag {
        arg: String,
        #[serde(default = "default_true")]
        when: String,
    },
    Value {
        arg: String,
        #[serde(default)]
        omit: Vec<String>,
    },
    /// A Victory `--set NAME=VALUE` override, used for the VICTORY_* switches.
    Set { name: String },
    /// Set an environment variable from this parameter's value.
    Env { name: String },
    /// Map each selected value to a set of environment variables.
    EnvMap {
        values: BTreeMap<String, BTreeMap<String, String>>,
    },
}

fn default_true() -> String {
    "true".to_owned()
}

impl LaunchManifest {
    pub fn default_values(&self) -> BTreeMap<String, String> {
        self.parameters
            .iter()
            .map(|parameter| {
                let value = match &parameter.control {
                    ParamControl::Select { default, .. } => default.clone(),
                    ParamControl::Toggle { default } => default.to_string(),
                    ParamControl::Number { default, .. } => default.to_string(),
                    ParamControl::Decimal { default, .. } => default.to_string(),
                };
                (parameter.id.clone(), value)
            })
            .collect()
    }

    pub fn args(&self, values: &BTreeMap<String, String>) -> Vec<String> {
        let mut args = self.base_args.clone();
        for parameter in &self.parameters {
            let value = values
                .get(&parameter.id)
                .cloned()
                .unwrap_or_else(|| default_value(&parameter.control));
            match &parameter.apply {
                ParamApply::Flag { arg, when } if value == *when => args.push(arg.clone()),
                ParamApply::Value { arg, omit } if !omit.iter().any(|skip| skip == &value) => {
                    args.push(arg.clone());
                    args.push(value);
                }
                ParamApply::Set { name } if !value.is_empty() => {
                    args.push("--set".to_owned());
                    args.push(format!("{name}={}", env_value(&parameter.control, &value)));
                }
                _ => {}
            }
        }
        args
    }

    /// Expand the base environment and apply every Env/EnvMap parameter.
    pub fn environment(
        &self,
        package_dir: &Path,
        game_dir: &Path,
        working_dir: &Path,
        values: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        for (name, value) in &self.env {
            env.insert(
                name.clone(),
                expand_env(value, package_dir, game_dir, working_dir),
            );
        }
        for parameter in &self.parameters {
            let value = values
                .get(&parameter.id)
                .cloned()
                .unwrap_or_else(|| default_value(&parameter.control));
            match &parameter.apply {
                ParamApply::Env { name } => {
                    env.insert(name.clone(), env_value(&parameter.control, &value));
                }
                ParamApply::EnvMap { values: mapping } => {
                    if let Some(entries) = mapping.get(&value) {
                        for (name, entry) in entries {
                            env.insert(
                                name.clone(),
                                expand_env(entry, package_dir, game_dir, working_dir),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        env
    }

    pub fn note(&self) -> String {
        if self.notes.is_empty() {
            self.game.label.clone()
        } else {
            self.notes.join(" · ")
        }
    }

    pub fn game_label(&self) -> &str {
        if self.game.label.is_empty() {
            "游戏主程序"
        } else {
            &self.game.label
        }
    }
}

fn env_value(control: &ParamControl, value: &str) -> String {
    match (control, value) {
        (ParamControl::Toggle { .. }, "true") => "1".to_owned(),
        (ParamControl::Toggle { .. }, "false") => "0".to_owned(),
        _ => value.to_owned(),
    }
}

fn local_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    if let Some(path) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(path);
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join("Library/Application Support");
    }
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(path);
    }
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".local/share"))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn expand_env(value: &str, package_dir: &Path, game_dir: &Path, working_dir: &Path) -> String {
    let local = local_data_dir();
    value
        .replace("{package_dir}", &package_dir.to_string_lossy())
        .replace("{package}", &package_dir.to_string_lossy())
        .replace("{game_dir}", &game_dir.to_string_lossy())
        .replace("{working_dir}", &working_dir.to_string_lossy())
        .replace("{localappdata}", &local.to_string_lossy())
        .replace("{data}", &local.join("victory").to_string_lossy())
}

fn default_value(control: &ParamControl) -> String {
    match control {
        ParamControl::Select { default, .. } => default.clone(),
        ParamControl::Toggle { default } => default.to_string(),
        ParamControl::Number { default, .. } => default.to_string(),
        ParamControl::Decimal { default, .. } => default.to_string(),
    }
}

impl LaunchManifest {
    /// Drops persisted values that are no longer valid for this manifest
    /// (for example an old "off" DLSS choice that the fork now rejects).
    pub fn sanitize_values(&self, values: &mut BTreeMap<String, String>) {
        values.retain(|id, value| {
            let Some(parameter) = self.parameters.iter().find(|parameter| &parameter.id == id)
            else {
                return false;
            };
            match &parameter.control {
                ParamControl::Select { choices, .. } => {
                    choices.iter().any(|choice| &choice.value == value)
                }
                ParamControl::Toggle { .. } => value == "true" || value == "false",
                ParamControl::Number { min, max, .. } => value
                    .parse::<i64>()
                    .map(|number| (*min..=*max).contains(&number))
                    .unwrap_or(false),
                ParamControl::Decimal { min, max, .. } => value
                    .parse::<f64>()
                    .map(|number| (*min..=*max).contains(&number))
                    .unwrap_or(false),
            }
        });
    }
}

impl Package {
    pub fn is_windows_package(&self) -> bool {
        self.platform == "windows-x86_64"
    }

    pub fn install_dir(&self, working_dir: &Path) -> PathBuf {
        package_root(working_dir)
            .join(safe_component(&format!("{}_{}", self.owner, self.repo)))
            .join(safe_component(&self.version))
    }

    pub fn config_path(&self, working_dir: &Path) -> PathBuf {
        self.install_dir(working_dir).join("vic.config.json")
    }

    /// Each published version carries its own launch-parameter template. This
    /// lets a fork change its options without the launcher treating old saved
    /// values as still valid.
    pub fn template_path(&self, working_dir: &Path) -> PathBuf {
        self.install_dir(working_dir).join("vic.launch.json")
    }

    pub fn load_launch_template(&self, working_dir: &Path) -> Option<LaunchManifest> {
        let bytes = fs::read(self.template_path(working_dir)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn load_config(&self, working_dir: &Path) -> Option<PackageConfig> {
        let path = self.config_path(working_dir);
        let bytes = fs::read(&path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn save_config(
        &self,
        working_dir: &Path,
        values: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        let path = self.config_path(working_dir);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("无法创建配置目录 {}：{error}", parent.display()))?;
        }
        let config = PackageConfig {
            schema: 1,
            values: values.clone(),
        };
        let json = serde_json::to_vec_pretty(&config)
            .map_err(|error| format!("无法序列化构建配置：{error}"))?;
        fs::write(&path, json)
            .map_err(|error| format!("无法写入构建配置 {}：{error}", path.display()))
    }

    pub fn executable_path(&self, working_dir: &Path) -> PathBuf {
        self.install_dir(working_dir).join(&self.launch.executable)
    }

    pub fn installed(&self, working_dir: &Path) -> bool {
        self.is_windows_package() && self.executable_path(working_dir).is_file()
    }

    /// Downloads the package into its stable install directory. The file is
    /// written to a temporary sibling first, so a cancelled download never
    /// replaces a working package.
    pub fn download(
        &self,
        working_dir: &Path,
        cancel: &Arc<AtomicBool>,
        progress: &mut dyn FnMut(f32),
    ) -> Result<(), String> {
        if self.is_windows_package() && !cfg!(windows) {
            return Err("这个构建只支持 Windows".to_owned());
        }

        let dir = self.install_dir(working_dir);
        let parent = dir.parent().ok_or_else(|| "构建安装目录无效".to_owned())?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("无法创建构建目录 {}：{error}", parent.display()))?;
        let target = self.executable_path(working_dir);
        let part = parent.join(format!(".{}.download", safe_component(&self.version)));

        if part.exists() {
            let _ = fs::remove_file(&part);
        }

        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(900)))
            .build()
            .into();
        let url = proxy_url(&self.asset.url);
        let response = agent
            .get(&url)
            .header("User-Agent", crate::update::user_agent())
            .call()
            .map_err(|error| match error {
                ureq::Error::StatusCode(404) => "构建包不存在（404）".to_owned(),
                ureq::Error::StatusCode(status) => format!("构建包下载失败：HTTP {status}"),
                other => format!("构建包下载失败：{other}"),
            })?;

        let body = response.into_body();
        let total = body.content_length().or(self.asset.size);
        let mut reader = body.into_reader();
        let mut file = File::create(&part)
            .map_err(|error| format!("无法写入构建包 {}：{error}", part.display()))?;
        let mut hasher = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        let mut downloaded = 0_u64;
        let mut last_percent = 255_u8;
        progress(0.0);

        loop {
            if cancel.load(Ordering::Relaxed) {
                drop(file);
                let _ = fs::remove_file(&part);
                return Err("已取消下载".to_owned());
            }
            let count = match reader.read(&mut buffer) {
                Ok(count) => count,
                Err(error) => {
                    drop(file);
                    let _ = fs::remove_file(&part);
                    return Err(format!("读取构建包失败：{error}"));
                }
            };
            if count == 0 {
                break;
            }
            if let Err(error) = file.write_all(&buffer[..count]) {
                drop(file);
                let _ = fs::remove_file(&part);
                return Err(format!("写入构建包失败：{error}"));
            }
            hasher.update(&buffer[..count]);
            downloaded += count as u64;
            if let Some(total) = total.filter(|total| *total > 0) {
                let fraction = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
                let percent = (fraction * 100.0).floor().clamp(0.0, 100.0) as u8;
                if percent != last_percent {
                    last_percent = percent;
                    progress(fraction);
                }
            }
        }

        if let Some(expected) = self.asset.size {
            if downloaded != expected {
                drop(file);
                let _ = fs::remove_file(&part);
                return Err(format!(
                    "构建包大小不一致：期望 {expected} 字节，实际 {downloaded} 字节"
                ));
            }
        }

        drop(file);
        if let Some(expected) = &self.asset.sha256 {
            let actual = format!("{:x}", hasher.finalize());
            if !actual.eq_ignore_ascii_case(expected) {
                let _ = fs::remove_file(&part);
                return Err("构建包校验失败：SHA-256 不一致".to_owned());
            }
        }

        if is_zip_archive(&part) {
            let result = extract_package_zip(&part, &dir, &self.launch.executable, cancel);
            let _ = fs::remove_file(&part);
            result?;
        } else {
            if dir.exists() {
                fs::remove_dir_all(&dir).map_err(|error| format!("无法更新旧的构建包：{error}"))?;
            }
            fs::create_dir_all(&dir)
                .map_err(|error| format!("无法创建构建目录 {}：{error}", dir.display()))?;
            fs::rename(&part, &target).map_err(|error| format!("无法完成构建包安装：{error}"))?;
        }
        if !target.is_file() {
            return Err(format!("构建包中缺少启动程序 {}", self.launch.executable));
        }
        progress(1.0);
        Ok(())
    }
}

fn is_zip_archive(path: &Path) -> bool {
    let mut magic = [0_u8; 4];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .map(|_| matches!(&magic, b"PK\x03\x04" | b"PK\x05\x06"))
        .unwrap_or(false)
}

fn extract_package_zip(
    archive_path: &Path,
    install_dir: &Path,
    executable: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    let parent = install_dir
        .parent()
        .ok_or_else(|| "构建安装目录无效".to_owned())?;
    let staging = parent.join(format!(
        ".{}.extract",
        install_dir
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default()
    ));
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(|error| format!("无法清理旧的解压目录：{error}"))?;
    }
    fs::create_dir_all(&staging)
        .map_err(|error| format!("无法创建解压目录 {}：{error}", staging.display()))?;

    let result = (|| {
        let file = File::open(archive_path).map_err(|error| format!("无法打开构建包：{error}"))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|error| format!("构建包不是有效的 ZIP：{error}"))?;
        let mut total = 0_u64;
        for index in 0..archive.len() {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消安装".to_owned());
            }
            let mut entry = archive
                .by_index(index)
                .map_err(|error| format!("无法读取构建包条目：{error}"))?;
            let Some(relative) = entry.enclosed_name() else {
                return Err("构建包包含不安全的路径".to_owned());
            };
            if relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            {
                return Err("构建包包含不安全的路径".to_owned());
            }
            if entry.is_dir() {
                continue;
            }
            if let Some(mode) = entry.unix_mode() {
                if mode & 0o170000 == 0o120000 {
                    return Err("构建包包含符号链接".to_owned());
                }
            }
            total = total.saturating_add(entry.size());
            if total > 2 * 1024 * 1024 * 1024 {
                return Err("构建包解压后过大".to_owned());
            }
            let destination = staging.join(&relative);
            if !destination.starts_with(&staging) {
                return Err("构建包包含不安全的路径".to_owned());
            }
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("无法创建目录 {}：{error}", parent.display()))?;
            }
            let mut output = File::create(&destination)
                .map_err(|error| format!("无法写入文件 {}：{error}", destination.display()))?;
            std::io::copy(&mut entry, &mut output)
                .map_err(|error| format!("无法解压 {}：{error}", destination.display()))?;
        }

        let executable_path = staging.join(executable);
        if !executable_path.is_file() {
            return Err(format!("构建包中缺少启动程序 {executable}"));
        }
        let mut marker = [0_u8; 2];
        File::open(&executable_path)
            .and_then(|mut executable_file| executable_file.read_exact(&mut marker))
            .map_err(|error| format!("无法读取启动程序：{error}"))?;
        if &marker != b"MZ" {
            return Err("构建包中的启动程序不是 Windows 可执行文件".to_owned());
        }

        if install_dir.exists() {
            fs::remove_dir_all(install_dir)
                .map_err(|error| format!("无法更新旧的构建包：{error}"))?;
        }
        fs::rename(&staging, install_dir)
            .map_err(|error| format!("无法完成构建包安装：{error}"))?;
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

pub fn package_root(working_dir: &Path) -> PathBuf {
    working_dir.join("packages")
}

fn safe_component(value: &str) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

pub fn launch(
    package: &Package,
    working_dir: &Path,
    game: &Path,
    values: &BTreeMap<String, String>,
) -> Result<(PathBuf, Vec<String>, BTreeMap<String, String>), String> {
    let executable = package.executable_path(working_dir);
    if !executable.is_file() {
        return Err("当前构建尚未下载".to_owned());
    }
    if !game.is_file() {
        return Err("请先选择游戏主程序".to_owned());
    }

    let package_dir = executable.parent().unwrap_or(working_dir);
    let game_dir = game.parent().unwrap_or(Path::new(""));
    let mut env = package
        .launch
        .environment(package_dir, game_dir, working_dir, values);
    env.entry("VICTORY_GAME_DIR".to_owned())
        .or_insert_with(|| game_dir.to_string_lossy().into_owned());
    let mut args = package.launch.args(values);
    args.push(game.to_string_lossy().into_owned());
    Ok((executable, args, env))
}

pub fn human_size(bytes: u64) -> String {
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

    fn nvidia_manifest() -> LaunchManifest {
        serde_json::from_value(serde_json::json!({
            "executable": "victory.exe",
            "game": {"label": "GTA VI", "file_name": "game_scarlett_master.exe"},
            "base_args": ["play"],
            "parameters": [
                {
                    "id": "series",
                    "label": "主机模式",
                    "control": {"kind": "select", "default": "series-x", "choices": [
                        {"label": "Series X", "value": "series-x"},
                        {"label": "Series S", "value": "series-s"}
                    ]},
                    "apply": {"kind": "flag", "arg": "--series-s", "when": "series-s"}
                },
                {
                    "id": "resolution",
                    "label": "分辨率",
                    "control": {"kind": "select", "default": "1440", "choices": [
                        {"label": "1440p", "value": "1440"},
                        {"label": "4K", "value": "4k"}
                    ]},
                    "apply": {"kind": "value", "arg": "--res"}
                },
                {
                    "id": "framegen",
                    "label": "帧生成",
                    "control": {"kind": "number", "default": 0, "min": 0, "max": 6},
                    "apply": {"kind": "value", "arg": "--framegen", "omit": ["0"]}
                },
                {
                    "id": "preload",
                    "label": "预载",
                    "control": {"kind": "toggle", "default": false},
                    "apply": {"kind": "flag", "arg": "--preload", "when": "true"}
                }
            ],
            "notes": ["F1 菜单中的设置会覆盖这里的默认值。"]
        }))
        .unwrap()
    }

    #[test]
    fn defaults_are_derived_from_manifest() {
        let manifest = nvidia_manifest();
        let values = manifest.default_values();
        assert_eq!(values["series"], "series-x");
        assert_eq!(values["resolution"], "1440");
        assert_eq!(values["framegen"], "0");
        assert_eq!(values["preload"], "false");
    }

    #[test]
    fn selected_values_produce_controlled_args() {
        let manifest = nvidia_manifest();
        let mut values = manifest.default_values();
        values.insert("series".to_owned(), "series-s".to_owned());
        values.insert("resolution".to_owned(), "4k".to_owned());
        values.insert("framegen".to_owned(), "3".to_owned());
        values.insert("preload".to_owned(), "true".to_owned());
        assert_eq!(
            manifest.args(&values),
            vec![
                "play",
                "--series-s",
                "--res",
                "4k",
                "--framegen",
                "3",
                "--preload"
            ]
        );
    }

    #[test]
    fn empty_optional_number_is_omitted() {
        let manifest = nvidia_manifest();
        let values = manifest.default_values();
        assert_eq!(manifest.args(&values), vec!["play", "--res", "1440"]);
    }

    #[test]
    fn victory_env_switches_become_set_args() {
        let manifest: LaunchManifest = serde_json::from_value(serde_json::json!({
            "executable": "victory.exe",
            "game": {"label": "GTA VI", "file_name": "game_scarlett_master.exe"},
            "base_args": ["play"],
            "parameters": [{
                "id": "ambient",
                "label": "Ambient",
                "control": {"kind": "decimal", "default": 1.5, "min": 0.0, "max": 2.0, "step": 0.05},
                "apply": {"kind": "set", "name": "VICTORY_AMBIENT"}
            }, {
                "id": "thin",
                "label": "Thin",
                "control": {"kind": "toggle", "default": true},
                "apply": {"kind": "set", "name": "VICTORY_THIN"}
            }]
        }))
        .unwrap();
        let values = manifest.default_values();
        assert_eq!(
            manifest.args(&values),
            vec![
                "play",
                "--set",
                "VICTORY_AMBIENT=1.5",
                "--set",
                "VICTORY_THIN=1"
            ]
        );
    }

    #[test]
    fn package_install_paths_are_stable() {
        let package: Package = serde_json::from_value(serde_json::json!({
            "id": "nvidia",
            "name": "VIctory-NVIDIA",
            "owner": "trustno1-coder",
            "repo": "VIctory-NVIDIA",
            "version": "2026.12.1.0-dev.1",
            "asset": {"url": "https://github.com/Shaun-Fong/GETAI/releases/download/dev/victory.exe"},
            "launch": {
                "executable": "victory.exe",
                "game": {"label": "GTA VI", "file_name": "game_scarlett_master.exe"},
                "base_args": ["play"]
            }
        }))
        .unwrap();
        let base = Path::new("C:/Vic");
        assert!(package
            .install_dir(base)
            .ends_with("packages/trustno1-coder_VIctory-NVIDIA/2026.12.1.0-dev.1"));
        assert!(package.executable_path(base).ends_with("victory.exe"));
    }

    #[test]
    fn package_config_round_trips_from_the_install_directory() {
        let package: Package = serde_json::from_value(serde_json::json!({
            "id": "nvidia",
            "name": "VIctory-NVIDIA",
            "owner": "trustno1-coder",
            "repo": "VIctory-NVIDIA",
            "version": "2026.12.1.0-dev.1",
            "asset": {"url": "https://github.com/Shaun-Fong/GETAI/releases/download/dev/victory.exe"},
            "launch": {
                "executable": "victory.exe",
                "game": {"label": "GTA VI", "file_name": "game_scarlett_master.exe"},
                "base_args": ["play"]
            }
        }))
        .unwrap();
        let base = std::env::temp_dir().join(format!("vic-config-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(package.install_dir(&base)).unwrap();
        let mut values = BTreeMap::new();
        values.insert("series".to_string(), "series-s".to_string());
        package.save_config(&base, &values).unwrap();
        assert!(package.config_path(&base).is_file());
        assert_eq!(package.load_config(&base).unwrap().values, values);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn human_sizes_are_readable() {
        assert_eq!(human_size(1024), "1.0 KB");
        assert_eq!(human_size(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn zip_packages_extract_the_full_runtime_layout() {
        let base = std::env::temp_dir().join(format!("vic-zip-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let archive_path = base.join("runtime.zip");

        {
            let archive_file = File::create(&archive_path).unwrap();
            let mut writer = zip::ZipWriter::new(archive_file);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer
                .start_file("vic-nvidia-victory.exe", options)
                .unwrap();
            writer.write_all(b"MZfake-victory").unwrap();
            writer.add_directory("D3D12", options).unwrap();
            writer.start_file("D3D12/D3D12Core.dll", options).unwrap();
            writer.write_all(b"fake-d3d12").unwrap();
            writer
                .start_file("nvidia-sdk/Streamline/bin/x64/sl.dlss.dll", options)
                .unwrap();
            writer.write_all(b"fake-streamline").unwrap();
            writer.finish().unwrap();
        }

        let install_dir = base.join("install");
        let cancel = Arc::new(AtomicBool::new(false));
        extract_package_zip(
            &archive_path,
            &install_dir,
            "vic-nvidia-victory.exe",
            &cancel,
        )
        .unwrap();
        assert_eq!(
            fs::read(install_dir.join("vic-nvidia-victory.exe")).unwrap(),
            b"MZfake-victory"
        );
        assert!(install_dir.join("D3D12/D3D12Core.dll").is_file());
        assert!(install_dir
            .join("nvidia-sdk/Streamline/bin/x64/sl.dlss.dll")
            .is_file());
        let _ = fs::remove_dir_all(&base);
    }
}
