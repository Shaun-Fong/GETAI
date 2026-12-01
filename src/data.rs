//! Data shown by the launcher. Everything here is built from the release
//! catalogue; no demo branches or fake builds live in the UI anymore.

use std::{collections::BTreeMap, path::Path};

use egui::Color32;

use crate::packages::{human_size, LaunchManifest, Package};

#[derive(Clone, Debug)]
pub struct Build {
    pub date: String,
    pub time: String,
    pub version: String,
    pub commit: String,
    pub size: String,
    pub downloaded: bool,
    pub package: Package,
    /// Executable found by the local scanner. `None` means use the package's
    /// regular install location.
    pub local_exe: Option<std::path::PathBuf>,
}

#[derive(Clone, Debug)]
pub struct LaunchSpec {
    pub manifest: LaunchManifest,
    pub values: BTreeMap<String, String>,
}

impl LaunchSpec {
    pub fn new(manifest: LaunchManifest) -> Self {
        let values = manifest.default_values();
        Self { manifest, values }
    }

    pub fn args_line(&self) -> String {
        self.manifest.args(&self.values).join(" ")
    }

    pub fn has_args(&self) -> bool {
        !self.manifest.args(&self.values).is_empty()
    }

    pub fn note(&self) -> String {
        self.manifest.note()
    }
}

#[derive(Clone, Debug)]
pub struct Branch {
    pub owner: String,
    pub name: String,
    pub updated: String,
    pub updated_time: String,
    pub builds: Vec<Build>,
    pub launch: LaunchSpec,
    pub accent: Color32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveBuild {
    pub branch: usize,
    pub build: usize,
}

impl ActiveBuild {
    pub fn resolve<'a>(&self, branches: &'a [Branch]) -> Option<(&'a Branch, &'a Build)> {
        let branch = branches.get(self.branch)?;
        Some((branch, branch.builds.get(self.build)?))
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub check_updates: bool,
    pub auto_activate: bool,
    pub minimize_to_tray: bool,
    pub verbose_logs: bool,
    pub game_dir: String,
    pub working_dir: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            check_updates: true,
            auto_activate: true,
            minimize_to_tray: false,
            verbose_logs: false,
            game_dir: String::new(),
            working_dir: default_working_dir(),
        }
    }
}

fn default_working_dir() -> String {
    #[cfg(target_os = "windows")]
    {
        r"C:\Vic".to_owned()
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var("HOME")
            .map(|home| format!("{home}/Vic"))
            .unwrap_or_else(|_| "Vic".to_owned())
    }
}

const ACCENTS: [Color32; 5] = [
    Color32::from_rgb(0xF2, 0x55, 0x5F),
    Color32::from_rgb(0xD3, 0xAB, 0x68),
    Color32::from_rgb(0x62, 0xAB, 0xE8),
    Color32::from_rgb(0x99, 0x83, 0xEE),
    Color32::from_rgb(0x63, 0xC9, 0x8C),
];

fn accent_for(id: &str) -> Color32 {
    let hash = id.bytes().fold(0_usize, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(byte as usize)
    });
    ACCENTS[hash % ACCENTS.len()]
}

fn split_timestamp(value: &str) -> (String, String) {
    let date = value
        .split_once('T')
        .map(|(date, _)| date)
        .unwrap_or(value)
        .to_owned();
    let time = value
        .split_once('T')
        .and_then(|(_, rest)| rest.get(0..5))
        .unwrap_or("--:--")
        .to_owned();
    (date, time)
}

pub fn branches_from_packages(packages: &[Package], working_dir: &Path) -> Vec<Branch> {
    packages
        .iter()
        .filter(|package| package.is_windows_package())
        .map(|package| {
            let (date, time) = split_timestamp(&package.built_at);
            let commit = package.source_commit.chars().take(7).collect::<String>();
            let size = package
                .asset
                .size
                .map(human_size)
                .unwrap_or_else(|| "—".to_owned());
            let downloaded = package.installed(working_dir);
            let build = Build {
                date: date.clone(),
                time: time.clone(),
                version: format!("v{}", package.version),
                commit,
                size,
                downloaded,
                package: package.clone(),
                local_exe: None,
            };
            Branch {
                owner: package.owner.clone(),
                name: package.name.clone(),
                updated: date,
                updated_time: time,
                builds: vec![build],
                launch: LaunchSpec::new(package.launch.clone()),
                accent: accent_for(&package.id),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package() -> Package {
        serde_json::from_value(serde_json::json!({
            "id": "nvidia",
            "name": "VIctory-NVIDIA",
            "owner": "trustno1-coder",
            "repo": "VIctory-NVIDIA",
            "source_commit": "63b902fe1720a5188ee79d94a88c8de0470f6349",
            "platform": "windows-x86_64",
            "version": "2026.12.1.0-dev.1",
            "built_at": "2026-12-01T15:00:00Z",
            "asset": {
                "url": "https://github.com/Shaun-Fong/GETAI/releases/download/dev/victory.exe",
                "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "size": 14499032
            },
            "launch": {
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
                    }
                ],
                "notes": ["F1 菜单可覆盖设置。"]
            }
        }))
        .unwrap()
    }

    #[test]
    fn catalogue_builds_branch_and_build_rows() {
        let branches = branches_from_packages(&[package()], Path::new("C:/Vic"));
        assert_eq!(branches.len(), 1);
        let branch = &branches[0];
        assert_eq!(branch.owner, "trustno1-coder");
        assert_eq!(branch.name, "VIctory-NVIDIA");
        assert_eq!(branch.updated, "2026-12-01");
        assert_eq!(branch.updated_time, "15:00");
        assert_eq!(branch.builds.len(), 1);
        assert_eq!(branch.builds[0].version, "v2026.12.1.0-dev.1");
        assert_eq!(branch.builds[0].commit, "63b902f");
        assert_eq!(branch.builds[0].size, "13.8 MB");
        assert_eq!(branch.launch.args_line(), "play");
    }

    #[test]
    fn launch_values_change_command_line() {
        let branches = branches_from_packages(&[package()], Path::new("C:/Vic"));
        let mut branch = branches[0].clone();
        branch
            .launch
            .values
            .insert("series".to_owned(), "series-s".to_owned());
        assert_eq!(branch.launch.args_line(), "play --series-s");
    }
}
