//! Mock data for the UI preview. This module is intentionally free of any
//! network or release logic; it only describes the shape the real data will
//! eventually have.

use egui::Color32;

#[derive(Clone, Debug)]
pub struct Build {
    pub date: &'static str,
    pub time: &'static str,
    pub version: &'static str,
    pub commit: &'static str,
    pub size: &'static str,
    pub downloaded: bool,
}

#[derive(Clone, Debug)]
pub struct LaunchSpec {
    pub args: &'static [&'static str],
    pub note: &'static str,
}

impl LaunchSpec {
    pub fn args_line(&self) -> String {
        self.args.join("  ")
    }

    pub fn has_args(&self) -> bool {
        !self.args.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct Branch {
    pub owner: &'static str,
    pub name: &'static str,
    pub updated: &'static str,
    pub updated_time: &'static str,
    pub builds: Vec<Build>,
    pub launch: LaunchSpec,
    pub accent: Color32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveBuild {
    pub branch: usize,
    pub build: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub check_updates: bool,
    pub auto_activate: bool,
    pub minimize_to_tray: bool,
    pub verbose_logs: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            check_updates: true,
            auto_activate: true,
            minimize_to_tray: false,
            verbose_logs: false,
        }
    }
}

pub fn branches() -> Vec<Branch> {
    vec![
        Branch {
            owner: "ShaunFong",
            name: "Victory",
            updated: "2026-11-30",
            updated_time: "14:22",
            accent: Color32::from_rgb(0xF2, 0x55, 0x5F),
            builds: vec![
                Build {
                    date: "2026-11-30",
                    time: "14:22",
                    version: "v2.8.1",
                    commit: "9f3c1a7",
                    size: "48.6 MB",
                    downloaded: true,
                },
                Build {
                    date: "2026-11-24",
                    time: "09:10",
                    version: "v2.8.0",
                    commit: "428be02",
                    size: "48.2 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-11-12",
                    time: "21:36",
                    version: "v2.7.9",
                    commit: "d13c55e",
                    size: "47.9 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-10-30",
                    time: "18:05",
                    version: "v2.7.8",
                    commit: "6ab04f1",
                    size: "47.4 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-10-18",
                    time: "11:42",
                    version: "v2.7.7",
                    commit: "c9e1270",
                    size: "47.1 MB",
                    downloaded: false,
                },
            ],
            launch: LaunchSpec {
                args: &["--renderer=vulkan", "--skip-intro"],
                note: "需要可用的 Vulkan 驱动；否则请改用 dx12。",
            },
        },
        Branch {
            owner: "AureliaDev",
            name: "Victory",
            updated: "2026-11-29",
            updated_time: "20:48",
            accent: Color32::from_rgb(0xD3, 0xAB, 0x68),
            builds: vec![
                Build {
                    date: "2026-11-29",
                    time: "20:48",
                    version: "v3.0.0-rc2",
                    commit: "be901c4",
                    size: "51.8 MB",
                    downloaded: true,
                },
                Build {
                    date: "2026-11-21",
                    time: "16:30",
                    version: "v3.0.0-rc1",
                    commit: "07cd2a9",
                    size: "51.5 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-11-09",
                    time: "12:04",
                    version: "v3.0.0-beta3",
                    commit: "a51b7dd",
                    size: "50.9 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-10-27",
                    time: "22:15",
                    version: "v3.0.0-beta2",
                    commit: "31f0b8e",
                    size: "50.7 MB",
                    downloaded: false,
                },
            ],
            launch: LaunchSpec {
                args: &["--experimental-ui", "--log-level=info"],
                note: "实验分支，首次运行会生成默认配置。",
            },
        },
        Branch {
            owner: "Kiteworks",
            name: "Victory",
            updated: "2026-11-28",
            updated_time: "08:15",
            accent: Color32::from_rgb(0x62, 0xAB, 0xE8),
            builds: vec![
                Build {
                    date: "2026-11-28",
                    time: "08:15",
                    version: "v2.6.4-hotfix",
                    commit: "10d7ba5",
                    size: "45.3 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-11-19",
                    time: "17:40",
                    version: "v2.6.3",
                    commit: "6e02ac1",
                    size: "45.0 MB",
                    downloaded: true,
                },
                Build {
                    date: "2026-11-03",
                    time: "10:22",
                    version: "v2.6.2",
                    commit: "fa41c80",
                    size: "44.8 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-10-21",
                    time: "19:58",
                    version: "v2.6.1",
                    commit: "bc3a917",
                    size: "44.6 MB",
                    downloaded: false,
                },
            ],
            launch: LaunchSpec {
                args: &[],
                note: "无需额外参数，可直接启动。",
            },
        },
        Branch {
            owner: "NekoForge",
            name: "Victory",
            updated: "2026-11-26",
            updated_time: "23:07",
            accent: Color32::from_rgb(0x99, 0x83, 0xEE),
            builds: vec![
                Build {
                    date: "2026-11-26",
                    time: "23:07",
                    version: "v2.5.9-x64",
                    commit: "c7241df",
                    size: "46.1 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-11-14",
                    time: "13:51",
                    version: "v2.5.8-x64",
                    commit: "82f3a06",
                    size: "46.0 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-10-29",
                    time: "07:44",
                    version: "v2.5.7-x64",
                    commit: "5d0b2ee",
                    size: "45.7 MB",
                    downloaded: true,
                },
            ],
            launch: LaunchSpec {
                args: &["--portable", "--no-updater"],
                note: "便携模式，数据保存在程序目录。",
            },
        },
        Branch {
            owner: "ninefold",
            name: "Victory",
            updated: "2026-11-22",
            updated_time: "11:38",
            accent: Color32::from_rgb(0x63, 0xC9, 0x8C),
            builds: vec![
                Build {
                    date: "2026-11-22",
                    time: "11:38",
                    version: "v2.8.0-ninefold.2",
                    commit: "e90c6f4",
                    size: "49.0 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-11-08",
                    time: "15:20",
                    version: "v2.8.0-ninefold.1",
                    commit: "4b83e5a",
                    size: "48.8 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-10-24",
                    time: "09:12",
                    version: "v2.7.9-ninefold.3",
                    commit: "2fd7c18",
                    size: "48.3 MB",
                    downloaded: false,
                },
                Build {
                    date: "2026-10-11",
                    time: "20:33",
                    version: "v2.7.9-ninefold.2",
                    commit: "91a0d5c",
                    size: "48.1 MB",
                    downloaded: false,
                },
            ],
            launch: LaunchSpec {
                args: &["--renderer=opengl", "--safe-mode"],
                note: "兼容旧显卡，固定使用 OpenGL 渲染器。",
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn demo_branches_are_complete_and_unique() {
        let branches = branches();
        assert!(branches.len() >= 3);

        let mut names = HashSet::new();
        for branch in &branches {
            assert!(!branch.owner.is_empty());
            assert!(!branch.name.is_empty());
            assert!(names.insert((branch.owner, branch.name)));
            assert!(!branch.updated.is_empty());
            assert_time(&branch.updated_time);
            assert!(branch.builds.len() >= 3);
            assert!(!branch.launch.note.is_empty());
            assert!(branch.accent.a() > 0);

            let mut versions = HashSet::new();
            for build in &branch.builds {
                assert!(build.version.starts_with('v'));
                assert!(versions.insert(build.version));
                assert_eq!(build.commit.len(), 7);
                assert!(build.commit.chars().all(|c| c.is_ascii_hexdigit()));
                assert!(build.size.ends_with(" MB"));
                assert_time(&build.time);
            }
        }

        assert_eq!(branches[0].builds[0].version, "v2.8.1");
        assert!(branches[0].builds[0].downloaded);
        assert!(branches
            .iter()
            .flat_map(|branch| &branch.builds)
            .any(|build| build.downloaded));
    }

    #[test]
    fn launch_specs_report_args_consistently() {
        for branch in branches() {
            let args = &branch.launch.args;
            if args.is_empty() {
                assert_eq!(branch.launch.args_line(), "");
                assert!(!branch.launch.has_args());
            } else {
                assert_eq!(branch.launch.args_line(), args.join("  "));
                assert!(branch.launch.has_args());
            }
        }
    }

    #[test]
    fn default_settings_match_the_ui_defaults() {
        let settings = Settings::default();
        assert!(settings.check_updates);
        assert!(settings.auto_activate);
        assert!(!settings.minimize_to_tray);
        assert!(!settings.verbose_logs);
    }

    fn assert_time(value: &str) {
        let parts: Vec<_> = value.split(':').collect();
        assert_eq!(parts.len(), 2, "invalid time: {value}");
        assert_eq!(parts[0].len(), 2, "invalid hour: {value}");
        assert_eq!(parts[1].len(), 2, "invalid minute: {value}");
        assert!(parts[0].parse::<u8>().unwrap() < 24);
        assert!(parts[1].parse::<u8>().unwrap() < 60);
    }
}
