//! Release package catalogue and controlled launch manifests.
//!
//! Every Victory fork is published as a release asset plus a JSON launch
//! manifest. Vic never invents command-line options: it only exposes the
//! parameters described by the manifest.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use serde::Deserialize;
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
    #[serde(default)]
    pub built_at: String,
    pub asset: PackageAsset,
    pub launch: LaunchManifest,
}

fn default_platform() -> String {
    "windows-x86_64".to_owned()
}

#[derive(Clone, Debug, Deserialize)]
pub struct LaunchManifest {
    #[serde(default = "default_executable")]
    pub executable: String,
    pub game: GameSpec,
    #[serde(default)]
    pub base_args: Vec<String>,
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
                    let value = match (&parameter.control, value.as_str()) {
                        (ParamControl::Toggle { .. }, "true") => "1",
                        (ParamControl::Toggle { .. }, "false") => "0",
                        _ => value.as_str(),
                    };
                    args.push("--set".to_owned());
                    args.push(format!("{name}={value}"));
                }
                _ => {}
            }
        }
        args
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

fn default_value(control: &ParamControl) -> String {
    match control {
        ParamControl::Select { default, .. } => default.clone(),
        ParamControl::Toggle { default } => default.to_string(),
        ParamControl::Number { default, .. } => default.to_string(),
        ParamControl::Decimal { default, .. } => default.to_string(),
    }
}

impl Package {
    pub fn is_windows_package(&self) -> bool {
        self.platform == "windows-x86_64"
    }

    pub fn install_dir(&self, working_dir: &Path) -> PathBuf {
        package_root(working_dir)
            .join(safe_component(&self.id))
            .join(safe_component(&self.version))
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
        fs::create_dir_all(&dir)
            .map_err(|error| format!("无法创建构建目录 {}：{error}", dir.display()))?;
        let target = self.executable_path(working_dir);
        let part = target.with_extension("download");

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

        if target.exists() {
            fs::remove_file(&target).map_err(|error| format!("无法更新旧的构建包：{error}"))?;
        }
        fs::rename(&part, &target).map_err(|error| format!("无法完成构建包安装：{error}"))?;
        progress(1.0);
        Ok(())
    }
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
) -> Result<(PathBuf, Vec<String>), String> {
    let executable = package.executable_path(working_dir);
    if !executable.is_file() {
        return Err("当前构建尚未下载".to_owned());
    }
    if !game.is_file() {
        return Err("请先选择游戏主程序".to_owned());
    }

    let mut args = package.launch.args(values);
    args.push(game.to_string_lossy().into_owned());
    Ok((executable, args))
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
            .ends_with("packages/nvidia/2026.12.1.0-dev.1"));
        assert!(package.executable_path(base).ends_with("victory.exe"));
    }

    #[test]
    fn human_sizes_are_readable() {
        assert_eq!(human_size(1024), "1.0 KB");
        assert_eq!(human_size(3 * 1024 * 1024), "3.0 MB");
    }
}
