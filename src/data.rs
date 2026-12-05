//! Data shown by the launcher. Everything here is built from the release
//! catalogue; no demo branches or fake builds live in the UI anymore.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use chrono::{DateTime, FixedOffset};
use egui::Color32;
use serde::{Deserialize, Serialize};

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
    /// Parameter values saved for this exact package version.
    pub values: BTreeMap<String, String>,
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

impl Build {
    /// Canonical URL for the exact source commit this build was produced from.
    pub fn commit_url(&self) -> Option<String> {
        let sha = self.package.source_commit.trim();
        if sha.is_empty() {
            return None;
        }
        let base = self.package.source_url.trim().trim_end_matches('/');
        if !base.is_empty() {
            return Some(format!("{base}/commit/{sha}"));
        }
        Some(format!(
            "https://github.com/{}/{}/commit/{sha}",
            self.package.owner, self.package.repo
        ))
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
    pub tags: Vec<String>,
    pub archived: bool,
    pub source_available: bool,
}

impl Branch {
    /// Stable identity of this branch. Owner/repo are part of the key because
    /// several Victory forks ship the same package id (notably Darner).
    pub fn key(&self) -> String {
        match self.builds.first() {
            Some(build) => format!(
                "{}|{}|{}",
                build.package.id.to_ascii_lowercase(),
                build.package.owner.to_ascii_lowercase(),
                build.package.repo.to_ascii_lowercase()
            ),
            None => format!("{}/{}", self.owner, self.name).to_ascii_lowercase(),
        }
    }

    /// Link to the repository this branch was built from.
    pub fn repository_url(&self) -> String {
        if let Some(build) = self.builds.first() {
            let source = build.package.source_url.trim().trim_end_matches('/');
            if !source.is_empty() {
                return source.to_owned();
            }
            return format!(
                "https://github.com/{}/{}",
                build.package.owner, build.package.repo
            );
        }
        format!("https://github.com/{}/{}", self.owner, self.name)
    }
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub check_updates: bool,
    pub auto_activate: bool,
    pub minimize_to_tray: bool,
    pub verbose_logs: bool,
    /// Show unreviewed builds in the version list.
    pub show_all_versions: bool,
    /// Skip the pre-launch Windows Firewall check and rule installation.
    pub disable_firewall_check: bool,
    pub game_dir: String,
    pub working_dir: String,
    pub background: String,
    /// Transparency of the single-color mask drawn over the background art.
    /// 0.0 is a solid color, 1.0 leaves the art fully visible.
    pub background_mask: f32,
    pub font_scale: f32,
    /// Per-branch cache overrides, keyed by package id. Empty/missing means
    /// the default `packages/<owner_repo>/cache` directory.
    pub cache_paths: BTreeMap<String, String>,
}

impl Settings {
    pub fn load() -> Self {
        let path = settings_path();
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = settings_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
        }
    }
}

fn settings_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(base).join("Vic").join("vic-settings.json");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("Vic")
                .join("vic-settings.json");
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(base) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(base).join("vic").join("vic-settings.json");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join(".config")
                .join("vic")
                .join("vic-settings.json");
        }
    }
    PathBuf::from("vic-settings.json")
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            check_updates: true,
            auto_activate: true,
            minimize_to_tray: false,
            verbose_logs: false,
            show_all_versions: false,
            disable_firewall_check: false,
            game_dir: String::new(),
            working_dir: default_working_dir(),
            background: String::new(),
            background_mask: 0.05,
            font_scale: 1.2,
            cache_paths: BTreeMap::new(),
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
    let beijing = FixedOffset::east_opt(8 * 3600).expect("valid offset");
    if let Ok(parsed) = DateTime::parse_from_rfc3339(value) {
        let local = parsed.with_timezone(&beijing);
        return (
            local.format("%Y-%m-%d").to_string(),
            local.format("%H:%M").to_string(),
        );
    }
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
    let mut order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<Package>> = BTreeMap::new();
    for package in packages
        .iter()
        .filter(|package| package.is_windows_package())
    {
        let mut package = package.clone();
        if package.installed(working_dir) {
            if let Some(template) = package.load_launch_template(working_dir) {
                package.launch = template;
            }
        }
        // A package id alone is not a branch identity: Darner has both the
        // archived TrustNo1-Coder fork and the current TrustNo1 repository,
        // and their builds must never be mixed into one version list.
        let key = format!(
            "{}|{}|{}",
            package.id.to_ascii_lowercase(),
            package.owner.to_ascii_lowercase(),
            package.repo.to_ascii_lowercase()
        );
        if !grouped.contains_key(&key) {
            order.push(key.clone());
        }
        grouped.entry(key).or_default().push(package);
    }

    let mut branches = Vec::new();
    for key in order {
        let Some(mut group) = grouped.remove(&key) else {
            continue;
        };
        group.sort_by(|a, b| {
            b.built_at
                .cmp(&a.built_at)
                .then_with(|| b.version.cmp(&a.version))
        });
        let mut seen_versions = std::collections::HashSet::new();
        group.retain(|package| seen_versions.insert(package.version.clone()));

        let latest = &group[0];
        let id = latest.id.clone();
        let (latest_date, latest_time) = split_timestamp(&latest.built_at);
        let mut tags = if latest.tags.is_empty() {
            default_tags(&id)
        } else {
            latest.tags.clone()
        };
        // The old TrustNo1-Coder fork is gone; keep its builds for people who
        // still have them installed, but never present it as active. The
        // TrustNo1 fork is maintained again on git.gtahub.st and stays active.
        // Mandy's ProjectLeonida source was removed by a DMCA takedown. Its
        // historical builds remain visible, but the branch is archived.
        // Foxhound and victory-amd are no longer maintained as build sources;
        // keep their history available and mark both archived.
        let upstream_archived = (id.eq_ignore_ascii_case("darner")
            && latest.owner.eq_ignore_ascii_case("TrustNo1-Coder"))
            || (id.eq_ignore_ascii_case("mandy")
                && latest.owner.eq_ignore_ascii_case("ProjectLeonida")
                && latest.repo.eq_ignore_ascii_case("mandy"))
            || id.eq_ignore_ascii_case("foxhound")
            || id.eq_ignore_ascii_case("victory-amd");
        let archived = latest.archived || upstream_archived;
        let source_available = latest.source_available && !upstream_archived;
        if archived {
            tags.push("已归档".to_owned());
        } else if !source_available {
            tags.push("源不可用".to_owned());
        }
        let accent = accent_for(&key);
        let owner = latest.owner.clone();
        let name = latest.name.clone();

        let mut builds = Vec::new();
        let mut latest_launch = None;
        for package in group {
            let (date, time) = split_timestamp(&package.built_at);
            let commit = package.source_commit.chars().take(7).collect::<String>();
            let size = package
                .asset
                .size
                .map(human_size)
                .unwrap_or_else(|| "—".to_owned());
            let downloaded = package.installed(working_dir);
            let mut package = package;
            if downloaded {
                if let Some(template) = package.load_launch_template(working_dir) {
                    package.launch = template;
                }
            }
            let mut launch = LaunchSpec::new(package.launch.clone());
            if downloaded {
                if let Some(config) = package.load_config(working_dir) {
                    launch.values = config.values;
                    launch.manifest.sanitize_values(&mut launch.values);
                }
            }
            if latest_launch.is_none() {
                latest_launch = Some(launch.clone());
            }
            builds.push(Build {
                date,
                time,
                version: format!("v{}", package.version),
                commit,
                size,
                downloaded,
                package,
                values: launch.values,
                local_exe: None,
            });
        }

        branches.push(Branch {
            owner,
            name,
            updated: latest_date,
            updated_time: latest_time,
            builds,
            launch: latest_launch.expect("group is non-empty"),
            accent,
            tags,
            archived,
            source_available,
        });
    }
    branches
}

fn default_tags(id: &str) -> Vec<String> {
    let tags: &[&str] = match id {
        "revictory" | "victory-amd" => &["Win10", "Win11", "A卡"],
        "mandy" => &["Win10", "Win11", "N卡"],
        "arbor" => &["Win10", "Win11", "N卡"],
        _ => &["Win10", "Win11", "N卡", "A卡"],
    };
    tags.iter().map(|tag| (*tag).to_owned()).collect()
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
        assert_eq!(branch.updated_time, "23:00");
        assert_eq!(branch.builds.len(), 1);
        assert_eq!(branch.builds[0].version, "v2026.12.1.0-dev.1");
        assert_eq!(branch.builds[0].commit, "63b902f");
        assert_eq!(branch.builds[0].size, "13.8 MB");
        assert_eq!(branch.launch.args_line(), "play");
    }

    #[test]
    fn darner_forks_are_separate_and_only_the_old_fork_is_archived() {
        let mut old = package();
        old.id = "darner".to_owned();
        old.name = "Darner".to_owned();
        old.owner = "TrustNo1-Coder".to_owned();
        old.repo = "Darner".to_owned();
        old.version = "2026.12.2.21".to_owned();
        old.source_url = "https://codeberg.org/TrustNo1-Coder/Darner".to_owned();
        old.source_commit = "0f8f872aa4d2b75c4a7705ff9926acef9024f285".to_owned();

        let mut current = package();
        current.id = "darner".to_owned();
        current.name = "Darner".to_owned();
        current.owner = "TrustNo1".to_owned();
        current.repo = "Darner".to_owned();
        current.version = "2026.12.3.29".to_owned();
        current.source_url = "https://git.gtahub.st/TrustNo1/Darner".to_owned();
        current.source_commit = "ad070f073168c893a0afb00e0cd5d2ad35309ae0".to_owned();

        let branches = branches_from_packages(&[old, current], Path::new("C:/Vic"));
        assert_eq!(branches.len(), 2);
        let archived = branches
            .iter()
            .find(|branch| branch.owner == "TrustNo1-Coder")
            .unwrap();
        assert!(archived.archived);
        assert!(!archived.source_available);
        assert_eq!(archived.builds.len(), 1);
        assert_eq!(archived.builds[0].version, "v2026.12.2.21");
        assert!(archived.repository_url().contains("codeberg.org"));

        let current = branches
            .iter()
            .find(|branch| branch.owner == "TrustNo1")
            .unwrap();
        assert!(!current.archived);
        assert!(current.source_available);
        assert_eq!(current.builds.len(), 1);
        assert_eq!(current.builds[0].version, "v2026.12.3.29");
        assert_eq!(
            current.builds[0].commit_url().as_deref(),
            Some("https://git.gtahub.st/TrustNo1/Darner/commit/ad070f073168c893a0afb00e0cd5d2ad35309ae0")
        );
    }

    #[test]
    fn mandy_is_archived_after_source_takedown() {
        let mut mandy = package();
        mandy.id = "mandy".to_owned();
        mandy.name = "Mandy".to_owned();
        mandy.owner = "ProjectLeonida".to_owned();
        mandy.repo = "mandy".to_owned();
        mandy.source_url = "https://github.com/ProjectLeonida/mandy".to_owned();
        mandy.version = "2026.12.4.37".to_owned();

        let branches = branches_from_packages(&[mandy], Path::new("C:/Vic"));
        assert_eq!(branches.len(), 1);
        let branch = &branches[0];
        assert!(branch.archived);
        assert!(!branch.source_available);
        assert!(branch.tags.iter().any(|tag| tag == "已归档"));
        assert_eq!(
            branch.repository_url(),
            "https://github.com/ProjectLeonida/mandy"
        );
    }

    #[test]
    fn foxhound_and_amd_are_archived_but_keep_history() {
        let mut foxhound = package();
        foxhound.id = "foxhound".to_owned();
        foxhound.name = "Foxhound".to_owned();
        foxhound.owner = "readmet3xt-lab".to_owned();
        foxhound.repo = "foxhound".to_owned();
        foxhound.version = "2026.12.4.41".to_owned();

        let mut amd = package();
        amd.id = "victory-amd".to_owned();
        amd.name = "victory-amd".to_owned();
        amd.owner = "eikkapine".to_owned();
        amd.repo = "victory-amd".to_owned();
        amd.version = "2026.12.4.41".to_owned();

        let branches = branches_from_packages(&[foxhound, amd], Path::new("C:/Vic"));
        assert_eq!(branches.len(), 2);
        for branch in &branches {
            assert!(branch.archived, "{} should be archived", branch.key());
            assert!(!branch.source_available);
            assert!(branch.tags.iter().any(|tag| tag == "已归档"));
            assert_eq!(branch.builds.len(), 1);
        }
    }

    #[test]
    fn arbor_defaults_to_nvidia_tag() {
        assert_eq!(
            default_tags("arbor"),
            vec!["Win10".to_owned(), "Win11".to_owned(), "N卡".to_owned()]
        );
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
