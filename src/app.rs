//! The main Vic window: a custom title bar, branch rail, detail pages and a
//! persistent launch footer. Everything here is presentation-only for now.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
        Arc,
    },
    time::{Duration, Instant, SystemTime},
};

use egui::{
    Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, TextFormat, Ui,
    UiBuilder, Vec2, ViewportCommand,
};

use crate::data::{ActiveBuild, Branch, Settings};
use crate::firewall;
use crate::gamecheck::{self, CheckEvent, CheckMode, IntegrityReport};
use crate::local;
use crate::logs::{LogBook, LogLevel};
use crate::packages::{self, Package};
use crate::saves;
use crate::settings;
use crate::storage::{self, CacheStats};
use crate::theme;
use crate::update::{self, CheckOutcome, CheckResult, Release};
use crate::widgets::{self, ActionVariant, WindowControl};

const BRANCH_ROW_H: f32 = 118.0;
const BUILD_ROW_H: f32 = 56.0;
const PARAM_CONTROL_W: f32 = 260.0;
const PARAM_GAP: f32 = 18.0;
const LAUNCH_STARTUP_SECS: u64 = 30;
const LAUNCH_DOTS_MS: u128 = 450;
const CATALOG_REFRESH_SECS: f64 = 20.0 * 60.0;
const CATALOG_RETRY_SECS: f64 = 30.0;

fn launch_status(elapsed: Duration) -> String {
    if elapsed.as_secs() < LAUNCH_STARTUP_SECS {
        let dots = 1 + (elapsed.as_millis() / LAUNCH_DOTS_MS) % 3;
        format!("正在启动{}", ".".repeat(dots as usize))
    } else {
        "运行中".to_owned()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChecklistIcon {
    Ok,
    Fail,
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Versions,
    Settings,
    Integrity,
    Cache,
    Tools,
    Logs,
}

#[derive(Clone, Debug)]
struct DownloadJob {
    branch: usize,
    build: usize,
    progress: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
}

enum DownloadMessage {
    Finished {
        branch: usize,
        build: usize,
        result: Result<(), String>,
    },
}

#[derive(Clone, Debug)]
enum UpdateState {
    Idle,
    Checking,
    Available(Release),
    Downloading {
        release: Release,
        progress: u32,
        cancel: Arc<AtomicBool>,
    },
    Installing,
    Failed,
}

impl UpdateState {
    fn fill(&self) -> Option<f32> {
        match self {
            Self::Downloading { progress, .. } => Some(*progress as f32 / 100.0),
            Self::Installing => Some(1.0),
            _ => None,
        }
    }
}

enum UpdateMessage {
    Checked(Result<CheckResult, String>),
    Progress(f32),
    Downloaded(Result<PathBuf, String>),
}

enum IntegrityState {
    Unchecked,
    Checking {
        rx: Receiver<crate::gamecheck::CheckEvent>,
        done: usize,
        total: usize,
        current: String,
    },
    Complete(crate::gamecheck::IntegrityReport),
    Failed(String),
}

struct RunningGame {
    child: Child,
    pid: u32,
    label: String,
    started: Instant,
}

struct CacheStatsJob {
    branch: usize,
    path: PathBuf,
    rx: Receiver<CacheStats>,
}

struct CacheClearJob {
    branch: usize,
    path: PathBuf,
    rx: Receiver<Result<storage::ClearSummary, String>>,
}

struct CacheNotice {
    branch: usize,
    ok: bool,
    text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalTaskKind {
    ImportSaves,
    RemoveSaves,
    ClearCache,
}

struct LocalTaskJob {
    kind: LocalTaskKind,
    label: String,
    path: PathBuf,
    progress: Arc<AtomicU8>,
    rx: Receiver<Result<local::LocalSummary, String>>,
}

struct LocalCacheScanJob {
    rx: Receiver<Vec<(PathBuf, Result<local::LocalSummary, String>)>>,
}

enum LocalUiAction {
    ImportSave(local::LocalLocation),
    RemoveSave(local::LocalLocation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SaveJobKind {
    Import,
    Export,
}

struct SaveJob {
    kind: SaveJobKind,
    rx: Receiver<Result<saves::SaveSummary, String>>,
}

struct ToolsNotice {
    ok: bool,
    text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FirewallAction {
    Check,
    Repair,
}

enum FirewallMessage {
    Checked {
        target: PathBuf,
        result: Result<firewall::Status, String>,
    },
    Repaired {
        target: PathBuf,
        result: Result<firewall::Status, String>,
    },
}

struct FirewallJob {
    target: PathBuf,
    action: FirewallAction,
    rx: Receiver<FirewallMessage>,
}

struct VictoryOutput {
    line: String,
    stderr: bool,
}

#[derive(Clone, Copy, Debug)]
enum TableAction {
    Download { branch: usize, build: usize },
    Cancel { branch: usize, build: usize },
    Activate { branch: usize, build: usize },
    Remove { branch: usize, build: usize },
}

pub struct VicApp {
    packages: Vec<Package>,
    branches: Vec<Branch>,
    selected: usize,
    tab: Tab,
    active: Option<ActiveBuild>,
    running_game: Option<RunningGame>,
    launch_output_rx: Option<Receiver<VictoryOutput>>,
    last_victory_error: String,
    launch_error: Option<String>,
    downloads: Vec<DownloadJob>,
    download_tx: Sender<DownloadMessage>,
    download_rx: Receiver<DownloadMessage>,
    update_state: UpdateState,
    update_rx: Option<Receiver<UpdateMessage>>,
    next_catalog_refresh: f64,
    refresh_cooldown_until: f64,
    settings_open: bool,
    settings_page: settings::Page,
    settings: Settings,
    integrity: IntegrityState,
    integrity_mode: CheckMode,
    remove_confirm: Option<(usize, usize)>,
    announcement_open: bool,
    announcement_seen: bool,
    announcement_text: String,
    light_theme: bool,
    background_texture: Option<egui::TextureHandle>,
    splash_texture: Option<egui::TextureHandle>,
    brand_icon: egui::TextureHandle,
    logs: LogBook,
    cache_input: String,
    cache_input_id: Option<String>,
    cache_stats_job: Option<CacheStatsJob>,
    cache_stats: Option<(usize, PathBuf, CacheStats)>,
    cache_clear: Option<CacheClearJob>,
    cache_notice: Option<CacheNotice>,
    save_job: Option<SaveJob>,
    local_task: Option<LocalTaskJob>,
    local_cache_scan: Option<LocalCacheScanJob>,
    local_cache_usage: Option<Vec<(PathBuf, Result<local::LocalSummary, String>)>>,
    tools_notice: Option<ToolsNotice>,
    firewall_target: Option<PathBuf>,
    firewall_status: Option<firewall::Status>,
    firewall_job: Option<FirewallJob>,
    firewall_error: Option<String>,
}

impl VicApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        cc.egui_ctx.set_zoom_factor(theme::UI_SCALE);

        let logs = LogBook::demo(update::CURRENT_VERSION, 0);
        let (download_tx, download_rx) = mpsc::channel();
        let app_icon = crate::icon::app_icon();
        let brand_icon = cc.egui_ctx.load_texture(
            "vic-brand-icon",
            egui::ColorImage::from_rgba_unmultiplied(
                [app_icon.width as usize, app_icon.height as usize],
                &app_icon.rgba,
            ),
            egui::TextureOptions::LINEAR,
        );

        let mut app = Self {
            packages: Vec::new(),
            branches: Vec::new(),
            selected: 0,
            tab: Tab::Versions,
            active: None,
            running_game: None,
            launch_output_rx: None,
            last_victory_error: String::new(),
            launch_error: None,
            downloads: Vec::new(),
            download_tx,
            download_rx,
            update_state: UpdateState::Idle,
            update_rx: None,
            next_catalog_refresh: 0.0,
            refresh_cooldown_until: 0.0,
            settings_open: false,
            settings_page: settings::Page::General,
            settings: Settings::load(),
            integrity: IntegrityState::Unchecked,
            integrity_mode: CheckMode::Quick,
            remove_confirm: None,
            announcement_open: false,
            announcement_seen: false,
            announcement_text: String::new(),
            light_theme: false,
            background_texture: None,
            splash_texture: load_splash(&cc.egui_ctx),
            brand_icon,
            logs,
            cache_input: String::new(),
            cache_input_id: None,
            cache_stats_job: None,
            cache_stats: None,
            cache_clear: None,
            cache_notice: None,
            save_job: None,
            local_task: None,
            local_cache_scan: None,
            local_cache_usage: None,
            tools_notice: None,
            firewall_target: None,
            firewall_status: None,
            firewall_job: None,
            firewall_error: None,
        };
        theme::set_font_scale(app.settings.font_scale);
        app.background_texture = load_background(&cc.egui_ctx, &app.settings.background);
        app.begin_update_check(&cc.egui_ctx);
        app
    }

    fn tick_downloads(&mut self, ctx: &egui::Context) {
        loop {
            match self.download_rx.try_recv() {
                Ok(DownloadMessage::Finished {
                    branch,
                    build,
                    result,
                }) => {
                    let label = self.build_label(branch, build);
                    self.downloads
                        .retain(|job| job.branch != branch || job.build != build);
                    match result {
                        Ok(()) => {
                            if let Some(branch) = self.branches.get_mut(branch) {
                                if let Some(build) = branch.builds.get_mut(build) {
                                    build.downloaded = true;
                                }
                            }
                            if self.settings.auto_activate && self.active.is_none() {
                                self.active = Some(ActiveBuild { branch, build });
                                self.sync_active_launch();
                            }
                            self.logs.push(
                                LogLevel::Success,
                                "BUILD",
                                format!("下载并安装完成：{label}"),
                            );
                        }
                        Err(error) => {
                            self.logs.push(
                                LogLevel::Error,
                                "BUILD",
                                format!("下载失败：{label} · {error}"),
                            );
                        }
                    }
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }

        if !self.downloads.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn tick_cache(&mut self, ctx: &egui::Context) {
        let clear_done = self
            .cache_clear
            .as_ref()
            .and_then(|job| match job.rx.try_recv() {
                Ok(result) => Some((job.branch, job.path.clone(), result)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some((
                    job.branch,
                    job.path.clone(),
                    Err("缓存清理线程意外退出".to_owned()),
                )),
            });
        if let Some((branch, path, result)) = clear_done {
            self.cache_clear = None;
            self.cache_stats = None;
            self.cache_stats_job = None;
            let branch_label = self
                .branches
                .get(branch)
                .map(|branch| format!("{}/{}", branch.owner, branch.name))
                .unwrap_or_else(|| "当前分支".to_owned());
            match result {
                Ok(summary) => {
                    self.logs.push(
                        LogLevel::Success,
                        "CACHE",
                        format!(
                            "已清空 {branch_label} 缓存：{} · {} 个文件 · {}",
                            path.display(),
                            summary.files,
                            storage::format_bytes(summary.bytes)
                        ),
                    );
                    self.cache_notice = Some(CacheNotice {
                        branch,
                        ok: true,
                        text: format!(
                            "缓存已清空 · {} 个文件 · {}",
                            summary.files,
                            storage::format_bytes(summary.bytes)
                        ),
                    });
                }
                Err(error) => {
                    self.logs.push(
                        LogLevel::Error,
                        "CACHE",
                        format!("清空 {branch_label} 缓存失败：{error}"),
                    );
                    self.cache_notice = Some(CacheNotice {
                        branch,
                        ok: false,
                        text: error,
                    });
                }
            }
            ctx.request_repaint();
        }

        let stats_done = self
            .cache_stats_job
            .as_ref()
            .and_then(|job| match job.rx.try_recv() {
                Ok(stats) => Some((job.branch, job.path.clone(), stats)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => None,
            });
        if let Some((branch, path, stats)) = stats_done {
            self.cache_stats_job = None;
            self.cache_stats = Some((branch, path, stats));
            ctx.request_repaint();
        }

        if self.cache_clear.is_some() || self.cache_stats_job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    fn tick_saves(&mut self, ctx: &egui::Context) {
        let done = self
            .save_job
            .as_ref()
            .and_then(|job| match job.rx.try_recv() {
                Ok(result) => Some((job.kind, result)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some((job.kind, Err("存档操作线程意外退出".to_owned())))
                }
            });
        if let Some((kind, result)) = done {
            self.save_job = None;
            match result {
                Ok(summary) => {
                    let action = match kind {
                        SaveJobKind::Import => "导入",
                        SaveJobKind::Export => "导出",
                    };
                    self.logs.push(
                        LogLevel::Success,
                        "SAVES",
                        format!(
                            "{action}存档完成：{} · {} 个文件 · {}",
                            summary.path.display(),
                            summary.files,
                            storage::format_bytes(summary.bytes)
                        ),
                    );
                    self.tools_notice = Some(ToolsNotice {
                        ok: true,
                        text: format!(
                            "存档{action}完成 · {} 个文件 · {}",
                            summary.files,
                            storage::format_bytes(summary.bytes)
                        ),
                    });
                }
                Err(error) => {
                    let action = match kind {
                        SaveJobKind::Import => "导入",
                        SaveJobKind::Export => "导出",
                    };
                    self.logs.push(
                        LogLevel::Error,
                        "SAVES",
                        format!("{action}存档失败：{error}"),
                    );
                    self.tools_notice = Some(ToolsNotice {
                        ok: false,
                        text: error,
                    });
                }
            }
            ctx.request_repaint();
        }
        if self.save_job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }

    fn tick_local_task(&mut self, ctx: &egui::Context) {
        let done = self
            .local_task
            .as_ref()
            .and_then(|job| match job.rx.try_recv() {
                Ok(result) => Some((job.kind, job.path.clone(), result)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some((
                    job.kind,
                    job.path.clone(),
                    Err("本地任务线程意外退出".to_owned()),
                )),
            });
        if let Some((kind, path, result)) = done {
            self.local_task = None;
            if matches!(kind, LocalTaskKind::ClearCache) {
                self.local_cache_scan = None;
                self.local_cache_usage = None;
            }
            let (source, action) = match kind {
                LocalTaskKind::ImportSaves => ("SAVES", "本地存档导入完成"),
                LocalTaskKind::RemoveSaves => ("SAVES", "本地存档已移除"),
                LocalTaskKind::ClearCache => ("CACHE", "本地缓存已清空"),
            };
            match result {
                Ok(summary) => {
                    self.logs.push(
                        LogLevel::Success,
                        source,
                        format!(
                            "{action}：{} · {} 个文件 · {}",
                            path.display(),
                            summary.files,
                            storage::format_bytes(summary.bytes)
                        ),
                    );
                    self.tools_notice = Some(ToolsNotice {
                        ok: true,
                        text: format!(
                            "{action} · {} 个文件 · {}",
                            summary.files,
                            storage::format_bytes(summary.bytes)
                        ),
                    });
                }
                Err(error) => {
                    self.logs.push(
                        LogLevel::Error,
                        source,
                        format!("{action}失败：{} · {error}", path.display()),
                    );
                    self.tools_notice = Some(ToolsNotice {
                        ok: false,
                        text: error,
                    });
                }
            }
            ctx.request_repaint();
        }
        if self.local_task.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn start_local_cache_scan(&mut self, ctx: &egui::Context) {
        if self.local_cache_scan.is_some() || self.local_task.is_some() {
            return;
        }
        let locations: Vec<_> = local::cache_locations()
            .into_iter()
            .filter(local::LocalLocation::exists)
            .collect();
        if locations.is_empty() {
            self.local_cache_usage = Some(Vec::new());
            return;
        }
        let (tx, rx) = mpsc::channel();
        let thread_ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-local-cache-usage".to_owned())
            .spawn(move || {
                let result = locations
                    .into_iter()
                    .map(|location| {
                        let usage = local::cache_usage(&location.path);
                        (location.path, usage)
                    })
                    .collect();
                let _ = tx.send(result);
                thread_ctx.request_repaint();
            });
        match spawn {
            Ok(_) => {
                self.local_cache_scan = Some(LocalCacheScanJob { rx });
                self.local_cache_usage = None;
            }
            Err(error) => {
                self.local_cache_usage = Some(Vec::new());
                self.logs.push(
                    LogLevel::Error,
                    "CACHE",
                    format!("无法统计本地缓存大小：{error}"),
                );
            }
        }
    }

    fn tick_local_cache_scan(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.local_cache_scan else {
            return;
        };
        match job.rx.try_recv() {
            Ok(usage) => {
                self.local_cache_scan = None;
                self.local_cache_usage = Some(usage);
                ctx.request_repaint();
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
            Err(TryRecvError::Disconnected) => {
                self.local_cache_scan = None;
                self.local_cache_usage = Some(Vec::new());
                self.logs.push(
                    LogLevel::Error,
                    "CACHE",
                    "本地缓存大小统计线程意外退出".to_owned(),
                );
                ctx.request_repaint();
            }
        }
    }

    fn background_busy(&self) -> bool {
        self.local_task.is_some()
            || self.save_job.is_some()
            || self.cache_clear.is_some()
            || !self.downloads.is_empty()
            || matches!(
                &self.update_state,
                UpdateState::Downloading { .. } | UpdateState::Installing
            )
    }

    fn task_progress(&self) -> Option<f32> {
        if let Some(job) = &self.local_task {
            return Some((job.progress.load(Ordering::Relaxed) as f32 / 100.0).clamp(0.04, 1.0));
        }
        if let Some(job) = self.downloads.first() {
            return Some((job.progress.load(Ordering::Relaxed) as f32 / 100.0).clamp(0.04, 1.0));
        }
        if self.save_job.is_some() || self.cache_clear.is_some() {
            return Some(0.35);
        }
        self.update_state.fill().map(|value| value.clamp(0.02, 1.0))
    }

    fn start_local_import(&mut self, ctx: &egui::Context, location: &local::LocalLocation) {
        if self.background_busy() || self.running_game.is_some() {
            return;
        }
        let data_root = self.save_data_root();
        let source = location.path.clone();
        let path = location.path.clone();
        let label = format!("{} 本地存档", local_flavor_name(location.name));
        let progress = Arc::new(AtomicU8::new(4));
        let worker_progress = progress.clone();
        let (tx, rx) = mpsc::channel();
        let thread_ctx = ctx.clone();
        let thread_source = source.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-local-save-import".to_owned())
            .spawn(move || {
                let result = saves::import_dir_with_progress(&thread_source, &data_root, |value| {
                    let percent = (value * 100.0).round().clamp(4.0, 99.0) as u8;
                    worker_progress.store(percent, Ordering::Relaxed);
                })
                .map(|summary| local::LocalSummary {
                    files: summary.files,
                    bytes: summary.bytes,
                });
                worker_progress.store(100, Ordering::Relaxed);
                let _ = tx.send(result);
                thread_ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.tools_notice = Some(ToolsNotice {
                ok: false,
                text: format!("无法启动本地存档导入：{error}"),
            });
            return;
        }
        self.tools_notice = None;
        self.local_task = Some(LocalTaskJob {
            kind: LocalTaskKind::ImportSaves,
            label: label.clone(),
            path,
            progress,
            rx,
        });
        self.logs.push(
            LogLevel::Info,
            "SAVES",
            format!("开始导入{label}：{}", source.display()),
        );
        ctx.request_repaint();
    }

    fn start_local_remove(&mut self, ctx: &egui::Context, location: &local::LocalLocation) {
        if self.background_busy() || self.running_game.is_some() {
            return;
        }
        let path = location.path.clone();
        let label = format!("{} 本地存档", local_flavor_name(location.name));
        let progress = Arc::new(AtomicU8::new(24));
        let worker_progress = progress.clone();
        let (tx, rx) = mpsc::channel();
        let thread_ctx = ctx.clone();
        let thread_path = path.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-local-save-remove".to_owned())
            .spawn(move || {
                let result = local::remove_saves(&thread_path);
                worker_progress.store(100, Ordering::Relaxed);
                let _ = tx.send(result);
                thread_ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.tools_notice = Some(ToolsNotice {
                ok: false,
                text: format!("无法启动本地存档移除：{error}"),
            });
            return;
        }
        self.tools_notice = None;
        self.local_task = Some(LocalTaskJob {
            kind: LocalTaskKind::RemoveSaves,
            label: label.clone(),
            path,
            progress,
            rx,
        });
        self.logs.push(
            LogLevel::Info,
            "SAVES",
            format!("开始移除{label}：{}", location.path.display()),
        );
        ctx.request_repaint();
    }

    fn start_local_cache_clear(&mut self, ctx: &egui::Context, location: &local::LocalLocation) {
        if self.background_busy() || self.running_game.is_some() {
            return;
        }
        let working_dir = PathBuf::from(self.settings.working_dir.trim());
        let path = location.path.clone();
        let label = format!("{} 本地缓存", local_flavor_name(location.name));
        let progress = Arc::new(AtomicU8::new(24));
        let worker_progress = progress.clone();
        let (tx, rx) = mpsc::channel();
        let thread_ctx = ctx.clone();
        let thread_path = path.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-local-cache-clear".to_owned())
            .spawn(move || {
                let result = local::clear_cache(&thread_path, &working_dir);
                worker_progress.store(100, Ordering::Relaxed);
                let _ = tx.send(result);
                thread_ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.tools_notice = Some(ToolsNotice {
                ok: false,
                text: format!("无法启动本地缓存清空：{error}"),
            });
            return;
        }
        self.tools_notice = None;
        self.local_task = Some(LocalTaskJob {
            kind: LocalTaskKind::ClearCache,
            label: label.clone(),
            path,
            progress,
            rx,
        });
        self.logs.push(
            LogLevel::Info,
            "CACHE",
            format!("开始清空{label}：{}", location.path.display()),
        );
        ctx.request_repaint();
    }

    fn active_launch_exe(&self) -> Option<PathBuf> {
        let active = self.active?;
        let branch = self.branches.get(active.branch)?;
        let build = branch.builds.get(active.build)?;
        if let Some(local) = build.local_exe.as_ref() {
            if local.is_file() {
                return Some(firewall::normalized_executable(local));
            }
        }
        let working = PathBuf::from(self.settings.working_dir.trim());
        let candidate = build.package.executable_path(&working);
        candidate
            .is_file()
            .then(|| firewall::normalized_executable(&candidate))
    }

    fn firewall_launch_ok(&self) -> bool {
        if !firewall::supported() || self.settings.disable_firewall_check {
            return true;
        }
        let Some(target) = self.active_launch_exe() else {
            return true;
        };
        self.firewall_target.as_deref() == Some(target.as_path())
            && self
                .firewall_status
                .as_ref()
                .is_some_and(firewall::Status::protected)
    }

    fn firewall_needs_attention(&self) -> bool {
        firewall::supported()
            && !self.settings.disable_firewall_check
            && self.active_launch_exe().is_some()
            && !self.firewall_launch_ok()
    }

    fn start_firewall_check(&mut self, ctx: &egui::Context) {
        if !firewall::supported()
            || self.settings.disable_firewall_check
            || self.firewall_job.is_some()
        {
            return;
        }
        let Some(target) = self.active_launch_exe() else {
            return;
        };
        self.firewall_error = None;
        let (tx, rx) = mpsc::channel();
        let worker_target = target.clone();
        let worker_ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-firewall-check".to_owned())
            .spawn(move || {
                let result = firewall::check(&worker_target);
                let _ = tx.send(FirewallMessage::Checked {
                    target: worker_target,
                    result,
                });
                worker_ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.firewall_error = Some(format!("无法启动防火墙检查：{error}"));
            return;
        }
        self.firewall_job = Some(FirewallJob {
            target,
            action: FirewallAction::Check,
            rx,
        });
    }

    fn start_firewall_repair(&mut self, ctx: &egui::Context) {
        if !firewall::supported() || self.firewall_job.is_some() {
            return;
        }
        let Some(target) = self.active_launch_exe() else {
            return;
        };
        self.firewall_error = None;
        let (tx, rx) = mpsc::channel();
        let worker_target = target.clone();
        let worker_ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-firewall-repair".to_owned())
            .spawn(move || {
                let result =
                    firewall::repair(&worker_target).and_then(|()| firewall::check(&worker_target));
                let _ = tx.send(FirewallMessage::Repaired {
                    target: worker_target,
                    result,
                });
                worker_ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.firewall_error = Some(format!("无法启动防火墙修复：{error}"));
            self.logs.push(
                LogLevel::Error,
                "FIREWALL",
                format!("无法启动防火墙修复线程：{error}"),
            );
            return;
        }
        self.firewall_job = Some(FirewallJob {
            target: target.clone(),
            action: FirewallAction::Repair,
            rx,
        });
        self.logs.push(
            LogLevel::Info,
            "FIREWALL",
            format!(
                "正在请求管理员权限，为 {} 开启防火墙并添加阻止规则",
                target.display()
            ),
        );
    }

    fn tick_firewall(&mut self, ctx: &egui::Context) {
        if !firewall::supported() || self.settings.disable_firewall_check {
            return;
        }

        let desired = self.active_launch_exe();
        if desired != self.firewall_target {
            self.firewall_target = desired;
            self.firewall_status = None;
            self.firewall_error = None;
            self.firewall_job = None;
            if self.firewall_target.is_some() {
                self.start_firewall_check(ctx);
            }
        }

        let done = self
            .firewall_job
            .as_ref()
            .and_then(|job| match job.rx.try_recv() {
                Ok(FirewallMessage::Checked { target, result })
                | Ok(FirewallMessage::Repaired { target, result }) => {
                    Some((job.action, target, result))
                }
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some((
                    job.action,
                    job.target.clone(),
                    Err("防火墙操作线程意外退出".to_owned()),
                )),
            });
        if let Some((action, target, result)) = done {
            self.firewall_job = None;
            if self.firewall_target.as_deref() != Some(target.as_path()) {
                return;
            }
            match result {
                Ok(status) => {
                    let was_protected = self
                        .firewall_status
                        .as_ref()
                        .is_some_and(firewall::Status::protected);
                    self.firewall_status = Some(status.clone());
                    self.firewall_error = None;
                    if status.protected() && !was_protected {
                        self.logs.push(
                            LogLevel::Success,
                            "FIREWALL",
                            format!(
                                "防火墙保护已启用：{} 已禁止入站与出站联网",
                                target.file_name().unwrap_or_default().to_string_lossy()
                            ),
                        );
                    } else if action == FirewallAction::Repair {
                        self.logs
                            .push(LogLevel::Success, "FIREWALL", "防火墙与阻止规则已更新");
                    }
                }
                Err(error) => {
                    self.firewall_status = None;
                    self.firewall_error = Some(error.clone());
                    self.logs.push(
                        LogLevel::Error,
                        "FIREWALL",
                        format!("防火墙保护未完成：{error}"),
                    );
                }
            }
            ctx.request_repaint();
        }

        if self.firewall_job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
    }

    fn save_data_root(&self) -> PathBuf {
        storage::data_dir(Path::new(self.settings.working_dir.trim()))
    }

    fn start_save_import(&mut self, ctx: &egui::Context, archive: PathBuf) {
        if self.save_job.is_some() || self.running_game.is_some() {
            return;
        }
        let data_root = self.save_data_root();
        let (tx, rx) = mpsc::channel();
        let thread_archive = archive.clone();
        let thread_ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-saves-import".to_owned())
            .spawn(move || {
                let result = saves::import_zip(&thread_archive, &data_root);
                let _ = tx.send(result);
                thread_ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.tools_notice = Some(ToolsNotice {
                ok: false,
                text: format!("无法启动存档导入：{error}"),
            });
            return;
        }
        self.tools_notice = None;
        self.save_job = Some(SaveJob {
            kind: SaveJobKind::Import,
            rx,
        });
        self.logs.push(
            LogLevel::Info,
            "SAVES",
            format!("开始导入存档：{}", archive.display()),
        );
        ctx.request_repaint();
    }

    fn start_save_export(&mut self, ctx: &egui::Context, destination: PathBuf) {
        if self.save_job.is_some() || self.running_game.is_some() {
            return;
        }
        let data_root = self.save_data_root();
        let (tx, rx) = mpsc::channel();
        let thread_destination = destination.clone();
        let thread_ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-saves-export".to_owned())
            .spawn(move || {
                let result = saves::export_zip(&data_root, &thread_destination);
                let _ = tx.send(result);
                thread_ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.tools_notice = Some(ToolsNotice {
                ok: false,
                text: format!("无法启动存档导出：{error}"),
            });
            return;
        }
        self.tools_notice = None;
        self.save_job = Some(SaveJob {
            kind: SaveJobKind::Export,
            rx,
        });
        self.logs.push(
            LogLevel::Info,
            "SAVES",
            format!("开始导出存档：{}", destination.display()),
        );
        ctx.request_repaint();
    }

    fn start_cache_stats(&mut self, ctx: &egui::Context, branch: usize, path: PathBuf) {
        if self.cache_stats_job.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let thread_path = path.clone();
        let thread_ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-cache-stats".to_owned())
            .spawn(move || {
                let stats = storage::cache_stats(&thread_path);
                let _ = tx.send(stats);
                thread_ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.logs.push(
                LogLevel::Error,
                "CACHE",
                format!("无法统计缓存目录：{error}"),
            );
            self.cache_stats = Some((
                branch,
                path,
                CacheStats {
                    error: Some(format!("无法启动统计线程：{error}")),
                    ..CacheStats::default()
                },
            ));
            return;
        }
        self.cache_stats_job = Some(CacheStatsJob { branch, path, rx });
        ctx.request_repaint();
    }

    fn start_cache_clear(
        &mut self,
        ctx: &egui::Context,
        branch: usize,
        path: PathBuf,
        branch_label: String,
    ) {
        if self.cache_clear.is_some() || self.running_game.is_some() {
            return;
        }
        let working_dir = PathBuf::from(self.settings.working_dir.trim());
        let (tx, rx) = mpsc::channel();
        let thread_path = path.clone();
        let thread_ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-cache-clear".to_owned())
            .spawn(move || {
                let result = storage::clear_cache(&thread_path, &working_dir);
                let _ = tx.send(result);
                thread_ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.logs.push(
                LogLevel::Error,
                "CACHE",
                format!("无法启动缓存清理：{error}"),
            );
            self.cache_notice = Some(CacheNotice {
                branch,
                ok: false,
                text: format!("无法启动缓存清理：{error}"),
            });
            return;
        }
        self.cache_stats = None;
        self.cache_stats_job = None;
        self.cache_notice = None;
        self.cache_clear = Some(CacheClearJob { branch, path, rx });
        self.logs.push(
            LogLevel::Info,
            "CACHE",
            format!("开始清空缓存：{branch_label}"),
        );
        ctx.request_repaint();
    }

    fn commit_cache_path(&mut self, package_id: &str, input: &str) {
        let value = input.trim().trim_matches('"').to_owned();
        let old = self
            .settings
            .cache_paths
            .get(package_id)
            .cloned()
            .unwrap_or_default();
        if old == value {
            return;
        }
        if value.is_empty() {
            self.settings.cache_paths.remove(package_id);
        } else {
            self.settings
                .cache_paths
                .insert(package_id.to_owned(), value);
        }
        self.cache_stats = None;
        self.cache_stats_job = None;
        self.cache_notice = None;
    }

    fn start_download(&mut self, ctx: &egui::Context, branch: usize, build: usize) {
        if self
            .downloads
            .iter()
            .any(|job| job.branch == branch && job.build == build)
        {
            return;
        }

        let Some(package) = self
            .branches
            .get(branch)
            .and_then(|branch| branch.builds.get(build))
            .map(|build| build.package.clone())
        else {
            return;
        };

        let progress = Arc::new(AtomicU8::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let working_dir = PathBuf::from(self.settings.working_dir.trim());
        self.downloads.push(DownloadJob {
            branch,
            build,
            progress: Arc::clone(&progress),
            cancel: Arc::clone(&cancel),
        });

        let label = self.build_label(branch, build);
        self.logs
            .push(LogLevel::Info, "BUILD", format!("开始下载：{label}"));

        let tx = self.download_tx.clone();
        let thread_ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-package-download".to_owned())
            .spawn(move || {
                let mut last_percent = 255_u8;
                let result = package.download(&working_dir, &cancel, &mut |fraction| {
                    let percent = (fraction * 100.0).round().clamp(0.0, 100.0) as u8;
                    if percent != last_percent {
                        last_percent = percent;
                        progress.store(percent, Ordering::Relaxed);
                        thread_ctx.request_repaint();
                    }
                });
                let _ = tx.send(DownloadMessage::Finished {
                    branch,
                    build,
                    result,
                });
                thread_ctx.request_repaint();
            });

        if let Err(error) = spawn {
            self.downloads
                .retain(|job| job.branch != branch || job.build != build);
            self.logs.push(
                LogLevel::Error,
                "BUILD",
                format!("无法启动构建下载：{error}"),
            );
        }
        ctx.request_repaint();
    }

    fn cancel_download(&mut self, ctx: &egui::Context, branch: usize, build: usize) {
        if let Some(job) = self
            .downloads
            .iter()
            .find(|job| job.branch == branch && job.build == build)
        {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.downloads
            .retain(|job| job.branch != branch || job.build != build);
        let label = self.build_label(branch, build);
        self.logs
            .push(LogLevel::Warn, "BUILD", format!("已取消下载：{label}"));
        ctx.request_repaint();
    }

    fn apply_catalogue(&mut self, packages: &[Package]) {
        let old_selected = self.branches.get(self.selected).map(Branch::key);
        let old_active = self.active.and_then(|active| {
            let branch = self.branches.get(active.branch)?;
            let build = branch.builds.get(active.build)?;
            Some((branch.key(), build.package.version.clone()))
        });
        let old_values: Vec<(String, BTreeMap<String, String>)> = self
            .branches
            .iter()
            .map(|branch| (branch.key(), branch.launch.values.clone()))
            .collect();

        let visible_packages: Vec<Package> = packages
            .iter()
            .filter(|package| self.settings.show_all_versions || package.reviewed)
            .cloned()
            .collect();
        let mut branches = crate::data::branches_from_packages(
            &visible_packages,
            Path::new(self.settings.working_dir.trim()),
        );

        // Keep the user's parameter choices across the periodic catalogue
        // refresh. New parameters always start from their manifest defaults.
        for branch in &mut branches {
            if branch.builds.is_empty() {
                continue;
            }
            let Some((_, values)) = old_values.iter().find(|(id, _)| id == &branch.key()) else {
                continue;
            };
            for parameter in &branch.launch.manifest.parameters {
                if let Some(value) = values.get(&parameter.id) {
                    branch
                        .launch
                        .values
                        .insert(parameter.id.clone(), value.clone());
                }
            }
        }

        self.branches = branches;
        if self.branches.is_empty() {
            self.selected = 0;
            self.active = None;
        } else {
            if let Some(id) = old_selected {
                if let Some(index) = self.branches.iter().position(|branch| branch.key() == id) {
                    self.selected = index;
                }
            }
            if self.selected >= self.branches.len() {
                self.selected = 0;
            }

            self.active = old_active.and_then(|(id, version)| {
                self.branches
                    .iter()
                    .enumerate()
                    .find_map(|(branch_index, branch)| {
                        let key = branch.key();
                        branch
                            .builds
                            .iter()
                            .position(|build| key == id && build.package.version == version)
                            .map(|build_index| ActiveBuild {
                                branch: branch_index,
                                build: build_index,
                            })
                    })
            });
        }

        self.sync_active_launch();
        self.logs.push(
            LogLevel::Info,
            "CORE",
            format!("已加载 {} 个可用构建包", self.branches.len()),
        );
    }

    /// Keep the branch-level launch view in sync with the exact activated
    /// build. Parameter templates/configs are per version, never per branch.
    fn sync_active_launch(&mut self) {
        let Some(active) = self.active else {
            return;
        };
        let Some(build) = self
            .branches
            .get(active.branch)
            .and_then(|branch| branch.builds.get(active.build))
        else {
            return;
        };
        let manifest = build.package.launch.clone();
        let values = build.values.clone();
        if let Some(branch) = self.branches.get_mut(active.branch) {
            branch.launch.manifest = manifest;
            branch.launch.values = values;
        }
    }

    fn integrity_passed(&self) -> bool {
        matches!(&self.integrity, IntegrityState::Complete(report) if report.passed)
    }

    fn start_integrity_check(&mut self, ctx: &egui::Context) {
        if matches!(self.integrity, IntegrityState::Checking { .. }) {
            return;
        }
        let game_dir = self.settings.game_dir.trim();
        if game_dir.is_empty() {
            self.integrity = IntegrityState::Unchecked;
            self.settings_open = true;
            self.settings_page = settings::Page::Game;
            self.logs.push(
                LogLevel::Warn,
                "GAME",
                "请先在“游戏设置”中选择 GTA VI 游戏目录",
            );
            ctx.request_repaint();
            return;
        }

        match gamecheck::start_check(PathBuf::from(game_dir), self.integrity_mode) {
            Ok(rx) => {
                self.integrity = IntegrityState::Checking {
                    rx,
                    done: 0,
                    total: gamecheck::Baseline::bundled()
                        .map(|baseline| baseline.files.len())
                        .unwrap_or(0),
                    current: String::new(),
                };
                self.logs.push(
                    LogLevel::Info,
                    "GAME",
                    format!(
                        "开始{}：{}",
                        self.integrity_mode.label(),
                        self.settings.game_dir
                    ),
                );
            }
            Err(error) => {
                self.integrity = IntegrityState::Failed(error.clone());
                self.logs
                    .push(LogLevel::Error, "GAME", format!("完整性检测失败：{error}"));
            }
        }
        ctx.request_repaint();
    }

    fn tick_integrity(&mut self, ctx: &egui::Context) {
        let mut finished = None;
        if let IntegrityState::Checking {
            rx,
            done,
            total,
            current,
        } = &mut self.integrity
        {
            loop {
                match rx.try_recv() {
                    Ok(CheckEvent::Progress {
                        done: d,
                        total: t,
                        current: path,
                    }) => {
                        *done = d;
                        *total = t;
                        *current = path;
                    }
                    Ok(CheckEvent::Finished(result)) => {
                        finished = Some(result);
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = Some(Err("检测线程意外结束".to_owned()));
                        break;
                    }
                }
            }
        }

        if let Some(result) = finished {
            match result {
                Ok(report) => {
                    if report.passed {
                        self.logs.push(
                            LogLevel::Success,
                            "GAME",
                            format!(
                                "{}通过：{} 个文件，参考版本 {}",
                                report.mode.label(),
                                report.rows.len(),
                                report.version
                            ),
                        );
                    } else {
                        self.logs.push(
                            LogLevel::Error,
                            "GAME",
                            format!(
                                "{}未通过：{} 个不一致，{} 个缺失",
                                report.mode.label(),
                                report.different,
                                report.missing
                            ),
                        );
                    }
                    self.integrity = IntegrityState::Complete(report);
                }
                Err(error) => {
                    self.integrity = IntegrityState::Failed(error.clone());
                    self.logs
                        .push(LogLevel::Error, "GAME", format!("完整性检测失败：{error}"));
                }
            }
            ctx.request_repaint();
        } else if matches!(self.integrity, IntegrityState::Checking { .. }) {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn tick_game(&mut self, ctx: &egui::Context) {
        self.drain_victory_output(ctx);

        let Some(running) = self.running_game.as_mut() else {
            if self.launch_output_rx.is_some() {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            return;
        };

        let exit = match running.child.try_wait() {
            Ok(Some(status)) => Ok(status),
            Ok(None) => {
                ctx.request_repaint_after(Duration::from_millis(200));
                return;
            }
            Err(error) => Err(error),
        };

        self.drain_victory_output(ctx);
        let running = self.running_game.take().expect("running game");
        match exit {
            Ok(status) => {
                let elapsed = running.started.elapsed().as_secs();
                let detail = match status.code() {
                    Some(code) => format!("退出码 {code}"),
                    None => "已被终止".to_owned(),
                };
                let level = if status.success() {
                    LogLevel::Success
                } else {
                    LogLevel::Warn
                };
                self.logs.push(
                    level,
                    "LAUNCH",
                    format!(
                        "{} 已退出（PID {}，运行 {} 秒，{}）",
                        running.label, running.pid, elapsed, detail
                    ),
                );
                if !status.success() {
                    let message = if self.last_victory_error.trim().is_empty() {
                        format!("Victory 已退出（{detail}）。")
                    } else {
                        self.last_victory_error.clone()
                    };
                    self.launch_error = Some(message);
                }
            }
            Err(error) => {
                self.logs.push(
                    LogLevel::Error,
                    "LAUNCH",
                    format!("无法监听 Victory 进程：{error}"),
                );
                self.launch_error = Some(format!("无法监听 Victory 进程：{error}"));
            }
        }
        if self.launch_output_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        ctx.request_repaint();
    }

    fn drain_victory_output(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.launch_output_rx.take() else {
            return;
        };
        let mut received = 0usize;
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(output) => {
                    let (level, source) = if output.stderr {
                        (LogLevel::Warn, "VICTORY ERR")
                    } else {
                        (LogLevel::Info, "VICTORY")
                    };
                    if output.stderr {
                        self.last_victory_error = output.line.clone();
                    }
                    self.logs.push(level, source, output.line);
                    received += 1;
                    if received >= 120 {
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if !disconnected {
            self.launch_output_rx = Some(rx);
        }
        if received > 0 {
            ctx.request_repaint();
        }
    }

    fn remove_build(&mut self, ctx: &egui::Context, branch: usize, build: usize) {
        let Some(item) = self
            .branches
            .get(branch)
            .and_then(|branch| branch.builds.get(build))
            .cloned()
        else {
            return;
        };
        let dir = item
            .package
            .install_dir(Path::new(self.settings.working_dir.trim()));
        let label = format!("{} {}", item.package.name, item.version);
        if dir.exists() {
            if let Err(error) = std::fs::remove_dir_all(&dir) {
                self.logs.push(
                    LogLevel::Error,
                    "BUILD",
                    format!("移除失败：{label} · {error}"),
                );
                ctx.request_repaint();
                return;
            }
        }
        if let Some(branch) = self.branches.get_mut(branch) {
            if let Some(build) = branch.builds.get_mut(build) {
                build.downloaded = false;
            }
        }
        if self.active == Some(ActiveBuild { branch, build }) {
            self.active = None;
        }
        self.logs.push(
            LogLevel::Success,
            "BUILD",
            format!("已移除本地构建：{label}"),
        );
        ctx.request_repaint();
    }

    fn refresh_catalogue(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        if now < self.refresh_cooldown_until
            || self.update_rx.is_some()
            || matches!(
                self.update_state,
                UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing
            )
        {
            return;
        }

        self.refresh_cooldown_until = now + 30.0;
        self.begin_update_check(ctx);
        if self.update_rx.is_none() {
            self.refresh_cooldown_until = 0.0;
        }
        ctx.request_repaint();
    }

    fn begin_update_check(&mut self, ctx: &egui::Context) {
        if self.update_rx.is_some()
            || matches!(
                &self.update_state,
                UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing
            )
        {
            return;
        }

        self.schedule_catalog_refresh(ctx, CATALOG_REFRESH_SECS);
        self.update_state = UpdateState::Checking;
        self.logs
            .push(LogLevel::Info, "UPDATE", "正在检查启动器更新…");

        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        let ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-update-check".to_owned())
            .spawn(move || {
                let _ = tx.send(UpdateMessage::Checked(update::check_latest()));
                ctx.request_repaint();
            });

        if let Err(error) = spawn {
            self.update_rx = None;
            self.update_state = UpdateState::Failed;
            self.logs.push(
                LogLevel::Error,
                "UPDATE",
                format!("无法启动更新检查：{error}"),
            );
        }
    }

    fn schedule_catalog_refresh(&mut self, ctx: &egui::Context, delay: f64) {
        self.next_catalog_refresh = ctx.input(|input| input.time) + delay;
        ctx.request_repaint_after(Duration::from_secs_f64(delay.max(0.1)));
    }

    fn tick_catalog_refresh(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        if self.next_catalog_refresh <= 0.0 {
            self.schedule_catalog_refresh(ctx, CATALOG_REFRESH_SECS);
            return;
        }
        if now < self.next_catalog_refresh {
            let wait = self.next_catalog_refresh - now;
            ctx.request_repaint_after(Duration::from_secs_f64(wait.max(0.1)));
            return;
        }

        let busy = self.update_rx.is_some()
            || !self.downloads.is_empty()
            || self.running_game.is_some()
            || self.remove_confirm.is_some()
            || matches!(
                self.update_state,
                UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing
            );
        if busy {
            self.schedule_catalog_refresh(ctx, CATALOG_RETRY_SECS);
            return;
        }

        self.begin_update_check(ctx);
    }

    fn tick_update(&mut self, ctx: &egui::Context) {
        let mut messages = Vec::new();
        if let Some(receiver) = &self.update_rx {
            loop {
                match receiver.try_recv() {
                    Ok(message) => messages.push(message),
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                }
            }
        }

        for message in messages {
            self.handle_update_message(ctx, message);
        }
    }

    fn handle_update_message(&mut self, ctx: &egui::Context, message: UpdateMessage) {
        match message {
            UpdateMessage::Checked(result) => {
                self.update_rx = None;
                match result {
                    Ok(result) => {
                        let CheckResult {
                            outcome,
                            announcement,
                            packages,
                        } = result;
                        if !matches!(&outcome, CheckOutcome::NoRelease) {
                            self.packages = packages.clone();
                            self.apply_catalogue(&packages);
                        }
                        match outcome {
                            CheckOutcome::NoRelease => {
                                self.update_state = UpdateState::Idle;
                                self.logs.push(
                                    LogLevel::Info,
                                    "UPDATE",
                                    "暂未发现已发布的启动器版本",
                                );
                            }
                            CheckOutcome::UpToDate => {
                                self.update_state = UpdateState::Idle;
                                self.logs.push(
                                    LogLevel::Success,
                                    "UPDATE",
                                    format!("启动器已是最新版本 v{}", update::CURRENT_VERSION),
                                );
                            }
                            CheckOutcome::Available(release) => {
                                let version = release.version.to_string();
                                self.update_state = UpdateState::Available(release);
                                self.logs.push(
                                    LogLevel::Info,
                                    "UPDATE",
                                    format!("发现启动器新版本 v{version}"),
                                );
                            }
                        }
                        self.present_announcement(announcement);
                    }
                    Err(error) => {
                        self.refresh_cooldown_until = 0.0;
                        self.update_state = UpdateState::Failed;
                        self.logs
                            .push(LogLevel::Error, "UPDATE", format!("更新检查失败：{error}"));
                    }
                }
            }
            UpdateMessage::Progress(fraction) => {
                if let UpdateState::Downloading { progress, .. } = &mut self.update_state {
                    *progress = (fraction * 100.0).round().clamp(0.0, 100.0) as u32;
                }
            }
            UpdateMessage::Downloaded(result) => {
                self.update_rx = None;
                match result {
                    Ok(path) => {
                        self.update_state = UpdateState::Installing;
                        self.logs
                            .push(LogLevel::Info, "UPDATE", "更新包下载完成，正在安装…");
                        match update::install_and_restart(&path) {
                            Ok(()) => {
                                self.logs.push(
                                    LogLevel::Success,
                                    "UPDATE",
                                    "更新安装器已启动，正在重启 Vic",
                                );
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                            Err(error) => {
                                self.update_state = UpdateState::Failed;
                                self.logs.push(
                                    LogLevel::Error,
                                    "UPDATE",
                                    format!("安装更新失败：{error}"),
                                );
                            }
                        }
                    }
                    Err(error) => {
                        let release =
                            match std::mem::replace(&mut self.update_state, UpdateState::Idle) {
                                UpdateState::Downloading { release, .. } => Some(release),
                                _ => None,
                            };
                        if let Some(release) = release {
                            self.update_state = UpdateState::Available(release);
                        }
                        if error == "已取消更新" {
                            self.logs.push(LogLevel::Warn, "UPDATE", "已取消启动器更新");
                        } else {
                            self.logs.push(
                                LogLevel::Error,
                                "UPDATE",
                                format!("下载更新失败：{error}"),
                            );
                        }
                    }
                }
            }
        }
    }

    fn start_update(&mut self, ctx: &egui::Context, release: Release) {
        if matches!(
            &self.update_state,
            UpdateState::Downloading { .. } | UpdateState::Installing
        ) {
            return;
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let version = release.version.to_string();
        self.update_state = UpdateState::Downloading {
            release: release.clone(),
            progress: 0,
            cancel: Arc::clone(&cancel),
        };
        self.logs.push(
            LogLevel::Info,
            "UPDATE",
            format!("开始下载启动器更新 v{version}"),
        );

        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        let thread_release = release.clone();
        let thread_cancel = Arc::clone(&cancel);
        let ctx = ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("vic-update-download".to_owned())
            .spawn(move || {
                let mut last_percent = -1i32;
                let result = update::download(&thread_release, &thread_cancel, &mut |fraction| {
                    let percent = (fraction * 100.0).round().clamp(0.0, 100.0) as i32;
                    if percent != last_percent {
                        last_percent = percent;
                        let _ = tx.send(UpdateMessage::Progress(fraction));
                        ctx.request_repaint();
                    }
                });
                let _ = tx.send(UpdateMessage::Downloaded(result));
                ctx.request_repaint();
            });

        if let Err(error) = spawn {
            self.update_rx = None;
            self.update_state = UpdateState::Available(release);
            self.logs.push(
                LogLevel::Error,
                "UPDATE",
                format!("无法启动更新下载：{error}"),
            );
        }
    }

    fn cancel_update(&mut self, ctx: &egui::Context) {
        let release = match std::mem::replace(&mut self.update_state, UpdateState::Idle) {
            UpdateState::Downloading {
                release, cancel, ..
            } => {
                cancel.store(true, Ordering::Relaxed);
                release
            }
            other => {
                self.update_state = other;
                return;
            }
        };

        self.update_rx = None;
        self.update_state = UpdateState::Available(release);
        self.logs.push(LogLevel::Warn, "UPDATE", "已取消启动器更新");
        ctx.request_repaint();
    }

    fn present_announcement(&mut self, announcement: Option<String>) {
        if self.announcement_seen {
            return;
        }
        let Some(text) = announcement else {
            return;
        };
        let text = text.trim();
        if text.is_empty() {
            return;
        }

        self.announcement_seen = true;
        self.announcement_text = text.to_owned();
        self.announcement_open = true;
        self.logs.push(LogLevel::Info, "UPDATE", "已收到发布公告");
    }

    fn handle_update_button(&mut self, ctx: &egui::Context) {
        match self.update_state.clone() {
            UpdateState::Downloading { .. } => self.cancel_update(ctx),
            UpdateState::Available(release) => self.start_update(ctx, release),
            UpdateState::Failed => self.begin_update_check(ctx),
            UpdateState::Idle | UpdateState::Checking | UpdateState::Installing => {}
        }
    }

    fn is_active(&self, branch: usize, build: usize) -> bool {
        self.active == Some(ActiveBuild { branch, build })
    }

    fn build_label(&self, branch: usize, build: usize) -> String {
        self.branches
            .get(branch)
            .and_then(|branch| {
                branch
                    .builds
                    .get(build)
                    .map(|build| format!("{}/{} {}", branch.owner, branch.name, build.version))
            })
            .unwrap_or_else(|| format!("构建 #{build}"))
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter().with_clip_rect(rect);

        self.paint_brand(ui, rect);

        // Hairline under the masthead and the rail heading.
        painter.line_segment(
            [
                Pos2::new(rect.left(), rect.top() + theme::HEADER_H),
                Pos2::new(rect.right(), rect.top() + theme::HEADER_H),
            ],
            Stroke::new(1.0, theme::border_soft()),
        );

        let heading_y = rect.top() + theme::HEADER_H + 27.0;
        spaced_text(
            &painter,
            Pos2::new(rect.left() + 24.0, heading_y),
            Align2::LEFT_CENTER,
            "可用分支",
            theme::strong(10.0),
            theme::text_muted(),
            1.15,
        );
        painter.text(
            Pos2::new(rect.right() - 24.0, heading_y),
            Align2::RIGHT_CENTER,
            format!("{} 个分支", self.branches.len()),
            theme::regular(10.5),
            theme::text_faint(),
        );

        self.branch_list(ui, rect);
    }

    fn paint_brand(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().with_clip_rect(rect);
        let header = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.right(), rect.top() + theme::HEADER_H),
        );
        let progress = self.update_state.fill();

        // The whole masthead becomes the updater's progress track.
        if let Some(progress) = progress {
            painter.rect_filled(header, 0.0, theme::surface());
            let filled = Rect::from_min_size(
                header.min,
                Vec2::new(header.width() * progress, header.height()),
            );
            if filled.width() > 0.0 {
                painter.rect_filled(
                    filled,
                    0.0,
                    theme::mix(theme::surface(), theme::accent(), 0.22),
                );
            }
        }

        let icon_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 24.0, rect.top() + 14.0),
            Vec2::splat(42.0),
        );
        egui::Image::from_texture(&self.brand_icon)
            .corner_radius(8.0)
            .paint_at(ui, icon_rect);
        let text_x = icon_rect.right() + 12.0;
        let version_y = rect.top() + 26.0;
        let version_rect = painter.text(
            Pos2::new(text_x, version_y),
            Align2::LEFT_CENTER,
            format!("v{}", update::display_version()),
            theme::regular(10.5),
            theme::text_faint(),
        );
        let _ = version_rect;
        painter.text(
            Pos2::new(text_x, rect.top() + 46.0),
            Align2::LEFT_CENTER,
            "By ShaunFong",
            theme::regular(10.5),
            theme::text_muted(),
        );

        let status: Option<(String, Color32)> = match &self.update_state {
            UpdateState::Checking => Some(("正在检查更新…".to_owned(), theme::text_muted())),
            UpdateState::Downloading { progress, .. } => {
                Some((format!("正在更新 Vic · {progress}%"), theme::accent()))
            }
            UpdateState::Installing => Some(("正在安装更新…".to_owned(), theme::accent())),
            UpdateState::Failed => Some(("更新检查失败，可点击重试".to_owned(), theme::accent())),
            UpdateState::Idle | UpdateState::Available(_) => None,
        };

        if let Some((status, color)) = status {
            painter.text(
                Pos2::new(rect.left() + 24.0, rect.top() + 82.0),
                Align2::LEFT_CENTER,
                status,
                theme::strong(9.0),
                color,
            );
        }

        let button = match &self.update_state {
            UpdateState::Available(release) => {
                Some((format!("更新至 v{}", release.version), false))
            }
            UpdateState::Downloading { .. } => Some(("取消".to_owned(), true)),
            UpdateState::Failed => Some(("重试".to_owned(), false)),
            UpdateState::Idle | UpdateState::Checking | UpdateState::Installing => None,
        };

        if let Some((label, updating)) = button {
            let response = widgets::update_button(
                ui,
                update_button_rect(rect),
                Id::new("vic-self-update"),
                updating,
                &label,
            );
            if response.clicked() {
                let ctx = ui.ctx().clone();
                self.handle_update_button(&ctx);
            }
        }
    }

    fn branch_list(&mut self, ui: &mut Ui, rect: Rect) {
        let list_top = rect.top() + theme::HEADER_H + 44.0;
        let list_rect = Rect::from_min_max(
            Pos2::new(rect.left(), list_top),
            Pos2::new(rect.right(), rect.bottom() - 14.0),
        );
        if list_rect.height() <= 24.0 {
            return;
        }

        let mut selected_request = None;
        let active_branch = self.active.map(|active| active.branch);
        let current = self.selected;
        let branches = &self.branches;

        let mut list_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(list_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        egui::ScrollArea::vertical()
            .id_salt("vic-branch-list")
            .auto_shrink([false, false])
            .show(&mut list_ui, |ui| {
                ui.set_width(list_rect.width());
                for (index, branch) in branches.iter().enumerate() {
                    let (row_rect, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), BRANCH_ROW_H),
                        Sense::hover(),
                    );
                    let row_id = Id::new(("vic-branch-row", index));
                    let response = ui.interact(row_rect, row_id, Sense::click());
                    let hovered = response.hovered();
                    let is_selected = index == current;
                    let is_active = active_branch == Some(index);

                    if is_selected {
                        ui.painter()
                            .rect_filled(row_rect, 0.0, theme::surface_selected());
                    } else if hovered {
                        ui.painter()
                            .rect_filled(row_rect, 0.0, theme::surface_hover());
                    }

                    if is_active {
                        ui.painter().rect_filled(
                            Rect::from_min_size(row_rect.min, Vec2::new(2.0, row_rect.height())),
                            0.0,
                            theme::accent(),
                        );
                    }

                    ui.painter().line_segment(
                        [
                            Pos2::new(row_rect.left() + 24.0, row_rect.bottom() - 0.5),
                            Pos2::new(row_rect.right() - 24.0, row_rect.bottom() - 0.5),
                        ],
                        Stroke::new(1.0, theme::tint(theme::border_soft(), 165)),
                    );

                    let dot_center = Pos2::new(row_rect.left() + 29.0, row_rect.top() + 30.0);
                    if is_active {
                        ui.painter()
                            .circle_filled(dot_center, 5.5, theme::tint(branch.accent, 44));
                    }
                    ui.painter().circle_filled(dot_center, 2.7, branch.accent);

                    let pill_rect = Rect::from_min_size(
                        Pos2::new(row_rect.right() - 24.0 - 48.0, row_rect.top() + 77.0),
                        Vec2::new(48.0, 22.0),
                    );
                    let name_max_x = row_rect.right() - 24.0;
                    let tag_max_x = if is_active {
                        pill_rect.left() - 8.0
                    } else {
                        row_rect.right() - 24.0
                    };

                    let title_painter = ui.painter().with_clip_rect(Rect::from_min_max(
                        Pos2::new(row_rect.left() + 42.0, row_rect.top()),
                        Pos2::new(name_max_x, row_rect.bottom()),
                    ));
                    let title_text = format!("{}/{}", branch.owner, branch.name);
                    let title_color = if is_selected || hovered {
                        theme::text()
                    } else {
                        theme::text_soft()
                    };
                    let title_galley =
                        title_painter.layout_no_wrap(title_text, theme::strong(17.0), title_color);
                    let title_pos = Pos2::new(
                        row_rect.left() + 42.0,
                        row_rect.top() + 29.0 - title_galley.size().y * 0.5,
                    );
                    let title_rect = Rect::from_min_size(title_pos, title_galley.size());
                    let title_link = ui.interact(
                        title_rect,
                        Id::new(("vic-branch-repository", index)),
                        Sense::click(),
                    );
                    let painted_title_color = if title_link.hovered() {
                        theme::accent()
                    } else {
                        title_color
                    };
                    title_painter.galley(title_pos, title_galley, painted_title_color);
                    if title_link.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        title_painter.line_segment(
                            [
                                Pos2::new(title_rect.left(), title_rect.bottom() + 1.0),
                                Pos2::new(title_rect.right(), title_rect.bottom() + 1.0),
                            ],
                            Stroke::new(1.0, theme::accent()),
                        );
                    }
                    if title_link.clicked() {
                        ui.ctx()
                            .open_url(egui::OpenUrl::new_tab(branch.repository_url()));
                    }
                    ui.painter().text(
                        Pos2::new(row_rect.left() + 42.0, row_rect.top() + 56.0),
                        Align2::LEFT_CENTER,
                        format!("更新于 {} {}", branch.updated, branch.updated_time),
                        theme::regular(12.0),
                        theme::text_muted(),
                    );
                    draw_branch_tags(
                        ui.painter(),
                        Pos2::new(row_rect.left() + 42.0, row_rect.top() + 88.0),
                        tag_max_x,
                        &branch.tags,
                    );

                    if is_active {
                        widgets::pill(
                            ui.painter(),
                            pill_rect,
                            "使用中",
                            theme::accent(),
                            theme::accent_dim(),
                            theme::strong(10.0),
                        );
                    }

                    if hovered {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if response.clicked() && !title_link.clicked() {
                        selected_request = Some(index);
                    }
                }
            });

        if let Some(index) = selected_request {
            if index != self.selected {
                self.selected = index;
                let branch = &self.branches[index];
                self.logs.push(
                    LogLevel::Info,
                    "BRANCH",
                    format!("切换分支：{}/{}", branch.owner, branch.name),
                );
            }
        }
    }

    fn detail(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().with_clip_rect(rect);

        if self.branches.is_empty() {
            let checking = matches!(self.update_state, UpdateState::Checking);
            painter.text(
                rect.center() - Vec2::new(0.0, 14.0),
                Align2::CENTER_CENTER,
                if checking {
                    "正在加载中…"
                } else {
                    "暂无可用的 Victory 构建"
                },
                theme::strong(15.0),
                theme::text_soft(),
            );
            painter.text(
                rect.center() + Vec2::new(0.0, 12.0),
                Align2::CENTER_CENTER,
                if checking {
                    "正在从发布频道同步构建目录…"
                } else {
                    "请检查网络，或在设置中确认更新频道。"
                },
                theme::regular(9.5),
                theme::text_muted(),
            );
            return;
        }

        let branch = &self.branches[self.selected];
        let x = rect.left() + theme::CONTENT_PAD;
        let title_y = rect.top() + 42.0;

        let owner_rect = painter.text(
            Pos2::new(x, title_y),
            Align2::LEFT_CENTER,
            &branch.owner,
            theme::regular(13.0),
            theme::text_muted(),
        );
        let slash_rect = painter.text(
            Pos2::new(owner_rect.right() + 7.0, title_y),
            Align2::LEFT_CENTER,
            "/",
            theme::regular(13.0),
            theme::text_faint(),
        );
        let name_rect = painter.text(
            Pos2::new(slash_rect.right() + 7.0, title_y),
            Align2::LEFT_CENTER,
            &branch.name,
            theme::strong(20.0),
            theme::text(),
        );
        if branch.archived {
            let archived_rect = Rect::from_min_size(
                Pos2::new(name_rect.right() + 10.0, title_y - 10.0),
                Vec2::new(48.0, 20.0),
            );
            widgets::pill(
                ui.painter(),
                archived_rect,
                "已归档",
                Color32::from_rgb(180, 160, 90),
                Color32::from_rgb(40, 36, 24),
                theme::strong(9.5),
            );
        }
        let repository_rect = Rect::from_min_max(
            Pos2::new(x, title_y - 20.0),
            Pos2::new(name_rect.right() + 2.0, title_y + 20.0),
        );
        let repository_link = ui
            .interact(
                repository_rect,
                Id::new(("vic-detail-repository", self.selected)),
                Sense::click(),
            )
            .on_hover_text("打开仓库");
        if repository_link.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            painter.line_segment(
                [
                    Pos2::new(x, title_y + 17.0),
                    Pos2::new(name_rect.right(), title_y + 17.0),
                ],
                Stroke::new(1.0, theme::accent()),
            );
        }
        if repository_link.clicked() {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(branch.repository_url()));
        }

        painter.circle_filled(Pos2::new(x + 3.0, rect.top() + 70.0), 2.6, branch.accent);
        let downloaded = branch
            .builds
            .iter()
            .filter(|build| build.downloaded)
            .count();
        // Parameters belong to the activated build, so they are only available
        // while the currently selected branch is the active one.
        let parameters_enabled = self.active.map(|active| active.branch) == Some(self.selected);
        painter.text(
            Pos2::new(x + 12.0, rect.top() + 70.0),
            Align2::LEFT_CENTER,
            format!(
                "更新于 {} {}   ·   {} 个构建   ·   {} 个已下载",
                branch.updated,
                branch.updated_time,
                branch.builds.len(),
                downloaded
            ),
            theme::regular(9.5),
            theme::text_muted(),
        );

        painter.line_segment(
            [
                Pos2::new(x, rect.top() + 124.0),
                Pos2::new(rect.right() - theme::CONTENT_PAD, rect.top() + 124.0),
            ],
            Stroke::new(1.0, theme::border_soft()),
        );

        let mut tab_request = None;
        let versions_rect =
            Rect::from_min_size(Pos2::new(x, rect.top() + 126.0), Vec2::new(46.0, 46.0));
        if widgets::tab(ui, versions_rect, "版本", self.tab == Tab::Versions).clicked() {
            tab_request = Some(Tab::Versions);
        }
        let settings_rect = Rect::from_min_size(
            Pos2::new(x + 46.0 + 30.0, rect.top() + 126.0),
            Vec2::new(104.0, 46.0),
        );
        if parameters_enabled {
            if widgets::tab(ui, settings_rect, "参数设置", self.tab == Tab::Settings).clicked()
            {
                tab_request = Some(Tab::Settings);
            }
        } else {
            let response = ui.interact(
                settings_rect,
                Id::new("vic-params-tab-disabled"),
                Sense::hover(),
            );
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
            }
            painter.text(
                settings_rect.center(),
                Align2::CENTER_CENTER,
                "参数设置",
                theme::regular(10.0),
                theme::text_faint(),
            );
        }
        let integrity_rect = Rect::from_min_size(
            Pos2::new(settings_rect.right() + 30.0, rect.top() + 126.0),
            Vec2::new(118.0, 46.0),
        );
        if widgets::tab(
            ui,
            integrity_rect,
            "游戏完整性检测",
            self.tab == Tab::Integrity,
        )
        .clicked()
        {
            tab_request = Some(Tab::Integrity);
        }
        let cache_rect = Rect::from_min_size(
            Pos2::new(integrity_rect.right() + 30.0, rect.top() + 126.0),
            Vec2::new(46.0, 46.0),
        );
        if widgets::tab(ui, cache_rect, "缓存", self.tab == Tab::Cache).clicked() {
            tab_request = Some(Tab::Cache);
        }
        let tools_rect = Rect::from_min_size(
            Pos2::new(cache_rect.right() + 30.0, rect.top() + 126.0),
            Vec2::new(46.0, 46.0),
        );
        if widgets::tab(ui, tools_rect, "工具", self.tab == Tab::Tools).clicked() {
            tab_request = Some(Tab::Tools);
        }
        let logs_rect = Rect::from_min_size(
            Pos2::new(tools_rect.right() + 30.0, rect.top() + 126.0),
            Vec2::new(46.0, 46.0),
        );
        if widgets::tab(ui, logs_rect, "日志", self.tab == Tab::Logs).clicked() {
            tab_request = Some(Tab::Logs);
        }
        if let Some(tab) = tab_request {
            self.tab = tab;
        }

        let content = Rect::from_min_max(
            Pos2::new(x, rect.top() + 172.0),
            Pos2::new(rect.right() - theme::CONTENT_PAD, rect.bottom()),
        );
        match self.tab {
            Tab::Versions => self.versions_tab(ui, content),
            Tab::Settings => self.settings_tab(ui, content),
            Tab::Integrity => self.integrity_tab(ui, content),
            Tab::Cache => self.cache_tab(ui, content),
            Tab::Tools => self.tools_tab(ui, content),
            Tab::Logs => self.logs_tab(ui, content),
        }
    }

    fn versions_tab(&mut self, ui: &mut Ui, rect: Rect) {
        if rect.height() < 40.0 {
            return;
        }
        let painter = ui.painter().with_clip_rect(rect);
        painter.text(
            Pos2::new(rect.left(), rect.top() + 18.0),
            Align2::LEFT_CENTER,
            "构建版本",
            theme::strong(12.0),
            theme::text_soft(),
        );
        let now = ui.input(|input| input.time);
        let remaining = (self.refresh_cooldown_until - now).max(0.0);
        let checking = self.update_rx.is_some()
            || matches!(
                self.update_state,
                UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing
            );
        let refresh_enabled = remaining <= 0.0 && !checking;
        let refresh_label = if checking {
            "刷新中".to_owned()
        } else if remaining > 0.0 {
            format!("刷新 {}s", remaining.ceil() as u64)
        } else {
            "刷新".to_owned()
        };
        if remaining > 0.0 {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }

        let scan_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 104.0, rect.top() + 4.0),
            Vec2::new(104.0, 28.0),
        );
        let scan = ui.interact(scan_rect, Id::new("vic-refresh-info"), Sense::click());
        painter.rect_filled(
            scan_rect,
            5.0,
            if refresh_enabled && scan.hovered() {
                theme::surface_hover()
            } else {
                theme::surface()
            },
        );
        painter.rect_stroke(
            scan_rect,
            5.0,
            Stroke::new(
                1.0,
                if refresh_enabled && scan.hovered() {
                    theme::accent_line()
                } else {
                    theme::border()
                },
            ),
            StrokeKind::Inside,
        );
        painter.text(
            scan_rect.center(),
            Align2::CENTER_CENTER,
            &refresh_label,
            theme::strong(9.0),
            if refresh_enabled && scan.hovered() {
                theme::accent()
            } else if refresh_enabled {
                theme::text_secondary()
            } else {
                theme::text_faint()
            },
        );
        if refresh_enabled && scan.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let tooltip = if checking {
            "正在重新获取 info.json"
        } else if remaining > 0.0 {
            "刷新成功后需要等待 30 秒才能再次刷新"
        } else {
            "重新获取最新 info.json"
        };
        if scan.on_hover_text(tooltip).clicked() && refresh_enabled {
            self.refresh_catalogue(&ui.ctx().clone());
        }

        painter.text(
            Pos2::new(scan_rect.left() - 14.0, rect.top() + 18.0),
            Align2::RIGHT_CENTER,
            "下载后即可激活",
            theme::regular(10.0),
            theme::text_faint(),
        );

        let header = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + 40.0),
            Pos2::new(rect.right(), rect.top() + 72.0),
        );
        painter.line_segment(
            [
                Pos2::new(header.left(), header.bottom() - 0.5),
                Pos2::new(header.right(), header.bottom() - 0.5),
            ],
            Stroke::new(1.0, theme::border_soft()),
        );

        let columns = TableColumns::new(rect);
        let header_color = theme::text_faint();
        let header_font = theme::regular(9.5);
        painter.text(
            Pos2::new(columns.name, header.center().y),
            Align2::LEFT_CENTER,
            "构建",
            header_font.clone(),
            header_color,
        );
        painter.text(
            Pos2::new(columns.date, header.center().y),
            Align2::LEFT_CENTER,
            "发布日期",
            header_font.clone(),
            header_color,
        );
        painter.text(
            Pos2::new(columns.size, header.center().y),
            Align2::LEFT_CENTER,
            "大小",
            header_font.clone(),
            header_color,
        );
        painter.text(
            Pos2::new(columns.status, header.center().y),
            Align2::LEFT_CENTER,
            "状态",
            header_font,
            header_color,
        );

        let list_rect = Rect::from_min_max(
            Pos2::new(rect.left(), header.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        );
        if list_rect.height() <= 10.0 {
            return;
        }

        let mut action = None;
        let active = self.active;
        let selected = self.selected;
        let downloads = self.downloads.clone();
        let branch = &self.branches[selected];

        let mut list_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(list_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        egui::ScrollArea::vertical()
            .id_salt(("vic-build-list", selected))
            .auto_shrink([false, false])
            .show(&mut list_ui, |ui| {
                ui.set_width(list_rect.width());
                for (index, build) in branch.builds.iter().enumerate() {
                    let (row_rect, row_response) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), BUILD_ROW_H),
                        Sense::hover(),
                    );
                    let is_active = active
                        == Some(ActiveBuild {
                            branch: selected,
                            build: index,
                        });
                    let job = downloads
                        .iter()
                        .find(|job| job.branch == selected && job.build == index);
                    let is_downloading = job.is_some();
                    let progress = job
                        .map(|job| job.progress.load(Ordering::Relaxed) as f32 / 100.0)
                        .unwrap_or(0.0);

                    if is_downloading {
                        // The whole row is the progress track: the surface is
                        // the remaining part, and the tinted fill is the part
                        // already downloaded.
                        ui.painter().rect_filled(row_rect, 5.0, theme::surface());
                        let filled = Rect::from_min_size(
                            row_rect.min,
                            Vec2::new(row_rect.width() * progress, row_rect.height()),
                        );
                        if filled.width() > 0.0 {
                            ui.painter().rect_filled(
                                filled,
                                5.0,
                                theme::mix(theme::surface(), theme::accent(), 0.22),
                            );
                        }
                    } else if is_active {
                        ui.painter()
                            .rect_filled(row_rect, 5.0, theme::surface_active_row());
                    } else if row_response.hovered() {
                        ui.painter()
                            .rect_filled(row_rect, 5.0, theme::surface_hover());
                    }

                    ui.painter().line_segment(
                        [
                            Pos2::new(row_rect.left() + 10.0, row_rect.bottom() - 0.5),
                            Pos2::new(row_rect.right(), row_rect.bottom() - 0.5),
                        ],
                        Stroke::new(1.0, theme::tint(theme::border_soft(), 155)),
                    );

                    let text_color = if is_active {
                        theme::text()
                    } else {
                        theme::text_soft()
                    };
                    ui.painter().text(
                        Pos2::new(columns.name, row_rect.top() + 22.0),
                        Align2::LEFT_CENTER,
                        &build.version,
                        theme::strong(15.0),
                        text_color,
                    );
                    let commit_text = format!("#{}", build.commit);
                    let commit_pos = Pos2::new(columns.name, row_rect.top() + 39.0);
                    let commit_galley = ui.painter().layout_no_wrap(
                        commit_text,
                        theme::mono(10.0),
                        theme::text_faint(),
                    );
                    let commit_rect = Rect::from_min_size(
                        Pos2::new(commit_pos.x, commit_pos.y - commit_galley.size().y * 0.5),
                        commit_galley.size(),
                    );
                    if let Some(url) = build.commit_url() {
                        let commit_link = ui.interact(
                            commit_rect,
                            Id::new(("vic-build-commit", selected, index)),
                            Sense::click(),
                        );
                        let color = if commit_link.hovered() {
                            theme::accent()
                        } else {
                            theme::text_faint()
                        };
                        ui.painter().galley(commit_rect.min, commit_galley, color);
                        if commit_link.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            ui.painter().line_segment(
                                [
                                    Pos2::new(commit_rect.left(), commit_rect.bottom() + 1.0),
                                    Pos2::new(commit_rect.right(), commit_rect.bottom() + 1.0),
                                ],
                                Stroke::new(1.0, theme::accent()),
                            );
                        }
                        if commit_link.clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                        }
                    } else {
                        ui.painter()
                            .galley(commit_rect.min, commit_galley, theme::text_faint());
                    }

                    ui.painter().text(
                        Pos2::new(columns.date, row_rect.top() + 21.0),
                        Align2::LEFT_CENTER,
                        &build.date,
                        theme::regular(12.0),
                        theme::text_secondary(),
                    );
                    ui.painter().text(
                        Pos2::new(columns.date, row_rect.top() + 38.0),
                        Align2::LEFT_CENTER,
                        &build.time,
                        theme::regular(10.0),
                        theme::text_faint(),
                    );

                    ui.painter().text(
                        Pos2::new(columns.size, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        &build.size,
                        theme::mono(10.5),
                        theme::text_muted(),
                    );

                    let status = if is_active {
                        ("使用中".to_owned(), theme::accent(), theme::accent())
                    } else if is_downloading {
                        (
                            format!("下载中 {}%", (progress * 100.0).round() as u32),
                            theme::text(),
                            theme::accent(),
                        )
                    } else if build.downloaded {
                        ("已下载".to_owned(), theme::success(), theme::success())
                    } else {
                        (
                            "未下载".to_owned(),
                            theme::text_faint(),
                            theme::text_faint(),
                        )
                    };
                    ui.painter().circle_filled(
                        Pos2::new(columns.status + 3.0, row_rect.center().y),
                        2.2,
                        status.2,
                    );
                    ui.painter().text(
                        Pos2::new(columns.status + 12.0, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        status.0,
                        theme::regular(10.5),
                        status.1,
                    );

                    let button_rect = Rect::from_center_size(
                        Pos2::new(columns.action_center, row_rect.center().y),
                        Vec2::new(72.0, 29.0),
                    );
                    let remove_rect = Rect::from_center_size(
                        Pos2::new(columns.remove_center, row_rect.center().y),
                        Vec2::new(58.0, 29.0),
                    );
                    if is_active {
                        paint_active_chip(ui.painter(), button_rect);
                    } else if is_downloading {
                        let response = widgets::table_action(
                            ui,
                            button_rect,
                            Id::new(("vic-build-action", selected, index)),
                            ActionVariant::Cancel,
                            true,
                            "取消",
                        );
                        if response.clicked() {
                            action = Some(TableAction::Cancel {
                                branch: selected,
                                build: index,
                            });
                        }
                    } else if build.downloaded {
                        let response = widgets::table_action(
                            ui,
                            button_rect,
                            Id::new(("vic-build-action", selected, index)),
                            ActionVariant::Activate,
                            true,
                            "激活",
                        );
                        if response.clicked() {
                            action = Some(TableAction::Activate {
                                branch: selected,
                                build: index,
                            });
                        }
                    } else {
                        let response = widgets::table_action(
                            ui,
                            button_rect,
                            Id::new(("vic-build-action", selected, index)),
                            ActionVariant::Download,
                            true,
                            "下载",
                        );
                        if response.clicked() {
                            action = Some(TableAction::Download {
                                branch: selected,
                                build: index,
                            });
                        }
                    }

                    let remove = widgets::table_action(
                        ui,
                        remove_rect,
                        Id::new(("vic-build-remove", selected, index)),
                        ActionVariant::Remove,
                        !is_downloading,
                        "移除",
                    );
                    if remove.clicked() {
                        action = Some(TableAction::Remove {
                            branch: selected,
                            build: index,
                        });
                    }

                    if is_active {
                        ui.painter().rect_stroke(
                            row_rect.shrink(0.5),
                            5.0,
                            Stroke::new(1.0, theme::accent()),
                            StrokeKind::Inside,
                        );
                    }
                }
                ui.allocate_space(Vec2::new(ui.available_width(), 8.0));
            });

        match action {
            Some(TableAction::Activate { branch, build }) => {
                let label = self.build_label(branch, build);
                self.active = Some(ActiveBuild { branch, build });
                self.sync_active_launch();
                self.logs
                    .push(LogLevel::Success, "BUILD", format!("已激活：{label}"));
            }
            Some(TableAction::Download { branch, build }) => {
                self.start_download(&ui.ctx().clone(), branch, build);
            }
            Some(TableAction::Cancel { branch, build }) => {
                self.cancel_download(&ui.ctx().clone(), branch, build);
            }
            Some(TableAction::Remove { branch, build }) => {
                self.remove_confirm = Some((branch, build));
            }
            None => {}
        }
    }

    fn settings_tab(&mut self, ui: &mut Ui, rect: Rect) {
        if self.branches.is_empty() || rect.height() < 80.0 {
            return;
        }
        let Some(active) = self.active.filter(|active| active.branch == self.selected) else {
            let response = ui.interact(rect, Id::new("vic-params-disabled"), Sense::hover());
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
            }
            let painter = ui.painter().with_clip_rect(rect);
            let card = Rect::from_center_size(rect.center(), Vec2::new(360.0, 104.0));
            painter.rect_stroke(
                card,
                8.0,
                Stroke::new(1.0, theme::border_soft()),
                StrokeKind::Inside,
            );
            painter.text(
                card.center() - Vec2::new(0.0, 12.0),
                Align2::CENTER_CENTER,
                "参数设置不可用",
                theme::strong(15.0),
                theme::text_faint(),
            );
            painter.text(
                card.center() + Vec2::new(0.0, 18.0),
                Align2::CENTER_CENTER,
                "请先在版本列表中激活当前分支",
                theme::regular(10.5),
                theme::text_faint(),
            );
            return;
        };
        let Some(build) = self.branches[self.selected].builds.get(active.build) else {
            return;
        };
        if !build.downloaded {
            return;
        }
        let build_index = active.build;

        let painter = ui.painter().with_clip_rect(rect);
        painter.text(
            Pos2::new(rect.left(), rect.top() + 18.0),
            Align2::LEFT_CENTER,
            "启动参数",
            theme::strong(15.0),
            theme::text_soft(),
        );
        painter.text(
            Pos2::new(rect.right(), rect.top() + 18.0),
            Align2::RIGHT_CENTER,
            "参数会随启动命令传给 Victory",
            theme::regular(10.5),
            theme::text_faint(),
        );

        let selected = self.selected;
        let manifest = self.branches[selected].builds[build_index]
            .package
            .launch
            .clone();
        let original_values = self.branches[selected].builds[build_index].values.clone();
        let mut values = original_values.clone();

        let body = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + 40.0),
            Pos2::new(rect.right(), rect.bottom()),
        );
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(body)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );

        egui::ScrollArea::vertical()
            .id_salt(("vic-launch-parameters", selected, build_index))
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                ui.set_width(body.width());
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 12.0);
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("游戏目录与完整性检测请在“设置 → 游戏设置”中配置。")
                        .font(theme::regular(10.0))
                        .color(theme::text_faint()),
                );
                ui.separator();
                ui.add_space(4.0);

                if manifest.parameters.is_empty() {
                    ui.label(
                        egui::RichText::new("此构建没有可调节的启动参数。")
                            .font(theme::regular(11.0))
                            .color(theme::text_muted()),
                    );
                }

                let mut current_group = String::new();
                for parameter in &manifest.parameters {
                    let group = if parameter.group.trim().is_empty() {
                        "其他"
                    } else {
                        parameter.group.trim()
                    };
                    if current_group.as_str() != group {
                        current_group = group.to_string();
                        ui.add_space(9.0);
                        let (heading_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 26.0),
                            egui::Sense::hover(),
                        );
                        let heading = ui.painter();
                        heading.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(heading_rect.left(), heading_rect.center().y - 6.0),
                                Vec2::new(2.0, 12.0),
                            ),
                            1.0,
                            theme::accent(),
                        );
                        heading.text(
                            Pos2::new(heading_rect.left() + 10.0, heading_rect.center().y),
                            Align2::LEFT_CENTER,
                            group,
                            theme::strong(11.5),
                            theme::text_soft(),
                        );
                        heading.line_segment(
                            [
                                Pos2::new(
                                    heading_rect.left() + 10.0 + 68.0,
                                    heading_rect.center().y,
                                ),
                                Pos2::new(heading_rect.right(), heading_rect.center().y),
                            ],
                            Stroke::new(1.0, theme::border_soft()),
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let row_w = ui.available_width();
                        let control_w = PARAM_CONTROL_W.min((row_w - 190.0).max(160.0));
                        let label_w = (row_w - control_w - PARAM_GAP).max(120.0);

                        ui.allocate_ui_with_layout(
                            Vec2::new(label_w, 58.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_min_width(label_w);
                                ui.label(
                                    egui::RichText::new(&parameter.label)
                                        .font(theme::strong(12.5))
                                        .color(theme::text_soft()),
                                );
                                ui.add_space(2.0);
                                ui.label(
                                    egui::RichText::new(&parameter.help)
                                        .font(theme::regular(10.0))
                                        .color(theme::text_faint()),
                                );
                            },
                        );

                        ui.add_space(PARAM_GAP);
                        ui.allocate_ui_with_layout(
                            Vec2::new(control_w, 58.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().interact_size.y = 32.0;
                                match &parameter.control {
                                    packages::ParamControl::Select { default, choices } => {
                                        let current = values
                                            .get(&parameter.id)
                                            .cloned()
                                            .unwrap_or_else(|| default.clone());
                                        let current_label = choices
                                            .iter()
                                            .find(|choice| choice.value == current)
                                            .map(|choice| choice.label.as_str())
                                            .unwrap_or(current.as_str());
                                        egui::ComboBox::from_id_salt((
                                            "vic-param",
                                            selected,
                                            parameter.id.as_str(),
                                        ))
                                        .selected_text(
                                            egui::RichText::new(current_label)
                                                .font(theme::regular(11.5))
                                                .color(theme::text()),
                                        )
                                        .width(control_w)
                                        .show_ui(
                                            ui,
                                            |ui| {
                                                for choice in choices {
                                                    let selected_choice = choice.value == current;
                                                    if ui
                                                        .selectable_label(
                                                            selected_choice,
                                                            egui::RichText::new(&choice.label)
                                                                .font(theme::regular(11.0)),
                                                        )
                                                        .clicked()
                                                    {
                                                        values.insert(
                                                            parameter.id.clone(),
                                                            choice.value.clone(),
                                                        );
                                                    }
                                                }
                                            },
                                        );
                                    }
                                    packages::ParamControl::Toggle { default } => {
                                        let mut on = values
                                            .get(&parameter.id)
                                            .map(|value| value == "true")
                                            .unwrap_or(*default);
                                        let label = if on { "已启用" } else { "已关闭" };
                                        let color = if on {
                                            theme::accent()
                                        } else {
                                            theme::text_muted()
                                        };
                                        let response = ui.add_sized(
                                            Vec2::new(control_w, 34.0),
                                            egui::Button::new(
                                                egui::RichText::new(label)
                                                    .font(theme::regular(11.5))
                                                    .color(color),
                                            )
                                            .fill(if on {
                                                theme::accent_dim()
                                            } else {
                                                theme::surface()
                                            })
                                            .stroke(Stroke::new(
                                                1.0,
                                                if on {
                                                    theme::accent_line()
                                                } else {
                                                    theme::border()
                                                },
                                            ))
                                            .corner_radius(6.0),
                                        );
                                        if response.clicked() {
                                            on = !on;
                                            values.insert(parameter.id.clone(), on.to_string());
                                        }
                                    }
                                    packages::ParamControl::Number {
                                        default,
                                        min,
                                        max,
                                        step,
                                    } => {
                                        let mut number = values
                                            .get(&parameter.id)
                                            .and_then(|value| value.parse::<i64>().ok())
                                            .unwrap_or(*default);
                                        let changed = ui
                                            .scope(|ui| {
                                                ui.style_mut().text_styles.insert(
                                                    egui::TextStyle::Body,
                                                    theme::regular(11.5),
                                                );
                                                ui.style_mut().text_styles.insert(
                                                    egui::TextStyle::Button,
                                                    theme::regular(11.5),
                                                );
                                                ui.add_sized(
                                                    Vec2::new(control_w, 34.0),
                                                    egui::DragValue::new(&mut number)
                                                        .range(*min..=*max)
                                                        .speed(*step as f64),
                                                )
                                                .changed()
                                            })
                                            .inner;
                                        if changed {
                                            values.insert(parameter.id.clone(), number.to_string());
                                        }
                                    }
                                    packages::ParamControl::Decimal {
                                        default,
                                        min,
                                        max,
                                        step,
                                    } => {
                                        let mut number = values
                                            .get(&parameter.id)
                                            .and_then(|value| value.parse::<f64>().ok())
                                            .unwrap_or(*default);
                                        let changed = ui
                                            .scope(|ui| {
                                                ui.style_mut().text_styles.insert(
                                                    egui::TextStyle::Body,
                                                    theme::regular(11.5),
                                                );
                                                ui.style_mut().text_styles.insert(
                                                    egui::TextStyle::Button,
                                                    theme::regular(11.5),
                                                );
                                                ui.add_sized(
                                                    Vec2::new(control_w, 34.0),
                                                    egui::DragValue::new(&mut number)
                                                        .range(*min..=*max)
                                                        .speed(*step)
                                                        .max_decimals(2),
                                                )
                                                .changed()
                                            })
                                            .inner;
                                        if changed {
                                            values.insert(
                                                parameter.id.clone(),
                                                format!("{number:.2}"),
                                            );
                                        }
                                    }
                                }
                            },
                        );
                    });
                }

                if !manifest.notes.is_empty() {
                    ui.add_space(6.0);
                    for note in &manifest.notes {
                        ui.label(
                            egui::RichText::new(format!("· {note}"))
                                .font(theme::regular(9.8))
                                .color(theme::text_faint()),
                        );
                    }
                }
                ui.add_space(14.0);
            });

        self.branches[selected].launch.values = values.clone();
        let build = &mut self.branches[selected].builds[build_index];
        build.values = values.clone();
        if values != original_values {
            let working_dir = PathBuf::from(self.settings.working_dir.trim());
            if let Err(error) = build.package.save_config(&working_dir, &values) {
                self.logs.push(LogLevel::Error, "SETTINGS", error);
            }
        }
    }

    fn integrity_tab(&mut self, ui: &mut Ui, rect: Rect) {
        if rect.height() < 80.0 {
            return;
        }
        let painter = ui.painter().with_clip_rect(rect);
        let title = painter.text(
            Pos2::new(rect.left(), rect.top() + 18.0),
            Align2::LEFT_CENTER,
            "游戏完整性检测",
            theme::strong(12.0),
            theme::text_soft(),
        );
        painter.text(
            Pos2::new(title.right() + 10.0, rect.top() + 18.0),
            Align2::LEFT_CENTER,
            format!(
                "参考版本 {} · {}",
                gamecheck::Baseline::bundled()
                    .map(|b| b.version)
                    .unwrap_or_else(|_| "unknown".to_owned()),
                self.integrity_mode.label()
            ),
            theme::regular(8.5),
            theme::text_faint(),
        );

        let mode_enabled = !matches!(self.integrity, IntegrityState::Checking { .. });
        let quick_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 92.0 - 8.0 - 70.0, rect.top() + 5.0),
            Vec2::new(70.0, 28.0),
        );
        let full_rect = quick_rect.translate(Vec2::new(-74.0, 0.0));
        for (mode, label, mode_rect) in [
            (CheckMode::Full, "完整校验", full_rect),
            (CheckMode::Quick, "极速检测", quick_rect),
        ] {
            let response = ui.interact(
                mode_rect,
                Id::new(("vic-integrity-mode", mode.label())),
                Sense::click(),
            );
            let selected = self.integrity_mode == mode;
            if mode_enabled && response.clicked() && !selected {
                self.integrity_mode = mode;
                self.integrity = IntegrityState::Unchecked;
            }
            let hovered = mode_enabled && response.hovered();
            if hovered {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            painter.rect_filled(
                mode_rect,
                5.0,
                if selected {
                    theme::accent_dim()
                } else if hovered {
                    theme::surface_hover()
                } else {
                    theme::surface()
                },
            );
            painter.rect_stroke(
                mode_rect,
                5.0,
                Stroke::new(
                    1.0,
                    if selected {
                        theme::accent_line()
                    } else {
                        theme::border_soft()
                    },
                ),
                StrokeKind::Inside,
            );
            painter.text(
                mode_rect.center(),
                Align2::CENTER_CENTER,
                label,
                if selected {
                    theme::strong(8.8)
                } else {
                    theme::regular(8.8)
                },
                if !mode_enabled {
                    theme::text_faint()
                } else if selected {
                    theme::accent()
                } else {
                    theme::text_muted()
                },
            );
            if mode_enabled {
                response.on_hover_text(mode.description());
            }
        }

        let action_label = match &self.integrity {
            IntegrityState::Checking { .. } => "检测中…",
            _ => "检测",
        };
        let action_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 92.0, rect.top() + 5.0),
            Vec2::new(92.0, 28.0),
        );
        let action = ui.interact(action_rect, Id::new("vic-integrity-action"), Sense::click());
        let enabled = !matches!(self.integrity, IntegrityState::Checking { .. });
        if enabled {
            if action.hovered() {
                painter.rect_filled(action_rect, 5.0, theme::accent_dim());
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            painter.rect_stroke(
                action_rect,
                5.0,
                Stroke::new(1.0, theme::accent_line()),
                StrokeKind::Inside,
            );
            painter.text(
                action_rect.center(),
                Align2::CENTER_CENTER,
                action_label,
                theme::strong(9.5),
                theme::accent(),
            );
        } else {
            painter.rect_stroke(
                action_rect,
                5.0,
                Stroke::new(1.0, theme::border_soft()),
                StrokeKind::Inside,
            );
            painter.text(
                action_rect.center(),
                Align2::CENTER_CENTER,
                action_label,
                theme::regular(9.0),
                theme::text_faint(),
            );
        }
        let should_check = enabled && action.clicked();

        let dir_text = if self.settings.game_dir.trim().is_empty() {
            "尚未设置游戏目录".to_owned()
        } else {
            self.settings.game_dir.clone()
        };
        painter.text(
            Pos2::new(rect.left(), rect.top() + 46.0),
            Align2::LEFT_CENTER,
            dir_text,
            theme::mono(8.7),
            theme::text_muted(),
        );

        match &self.integrity {
            IntegrityState::Unchecked => {
                painter.text(
                    rect.center() - Vec2::new(0.0, 18.0),
                    Align2::CENTER_CENTER,
                    "尚未检测游戏文件",
                    theme::strong(13.0),
                    theme::text_soft(),
                );
                painter.text(
                    rect.center() + Vec2::new(0.0, 8.0),
                    Align2::CENTER_CENTER,
                    "极速检测会完整校验关键文件，并按 256 MB 间隔抽样 data/pack 大文件；不会修改游戏。",
                    theme::regular(9.0),
                    theme::text_muted(),
                );
            }
            IntegrityState::Checking {
                done,
                total,
                current,
                ..
            } => {
                painter.text(
                    Pos2::new(rect.left(), rect.top() + 88.0),
                    Align2::LEFT_CENTER,
                    format!("正在校验 {done}/{total} · {current}"),
                    theme::regular(9.5),
                    theme::text_soft(),
                );
                let track = Rect::from_min_size(
                    Pos2::new(rect.left(), rect.top() + 108.0),
                    Vec2::new(rect.width(), 6.0),
                );
                painter.rect_filled(track, 3.0, theme::surface());
                let fraction = if *total == 0 {
                    0.0
                } else {
                    *done as f32 / *total as f32
                };
                let fill = Rect::from_min_size(
                    track.min,
                    Vec2::new(track.width() * fraction.clamp(0.0, 1.0), track.height()),
                );
                painter.rect_filled(fill, 3.0, theme::accent());
            }
            IntegrityState::Failed(error) => {
                painter.text(
                    Pos2::new(rect.left(), rect.top() + 88.0),
                    Align2::LEFT_CENTER,
                    "检测失败",
                    theme::strong(11.0),
                    theme::close_hover(),
                );
                painter.text(
                    Pos2::new(rect.left(), rect.top() + 110.0),
                    Align2::LEFT_CENTER,
                    error,
                    theme::regular(9.0),
                    theme::text_muted(),
                );
            }
            IntegrityState::Complete(report) => {
                self.draw_integrity_report(&painter, ui, rect, report);
            }
        }

        if should_check {
            self.start_integrity_check(&ui.ctx().clone());
        }
    }

    fn draw_integrity_report(
        &self,
        painter: &egui::Painter,
        ui: &mut Ui,
        rect: Rect,
        report: &IntegrityReport,
    ) {
        let summary_rect = Rect::from_min_size(
            Pos2::new(rect.left(), rect.top() + 68.0),
            Vec2::new(rect.width(), 54.0),
        );
        let color = if report.passed {
            theme::success()
        } else {
            theme::close_hover()
        };
        painter.rect_stroke(
            summary_rect,
            7.0,
            Stroke::new(1.0, theme::border_soft()),
            StrokeKind::Inside,
        );
        painter.circle_filled(
            Pos2::new(summary_rect.left() + 18.0, summary_rect.center().y),
            3.0,
            color,
        );
        painter.text(
            Pos2::new(summary_rect.left() + 30.0, summary_rect.top() + 21.0),
            Align2::LEFT_CENTER,
            if report.passed {
                format!("{}通过", report.mode.label())
            } else {
                format!("{}未通过", report.mode.label())
            },
            theme::strong(11.0),
            color,
        );
        painter.text(
            Pos2::new(summary_rect.left() + 30.0, summary_rect.top() + 38.0),
            Align2::LEFT_CENTER,
            format!(
                "{} · 不一致 {} · 缺失 {} · 多余 {}（警告）",
                report.summary(),
                report.different,
                report.missing,
                report.extra
            ),
            theme::regular(8.5),
            theme::text_muted(),
        );

        let header_y = summary_rect.bottom() + 20.0;
        painter.text(
            Pos2::new(rect.left() + 8.0, header_y),
            Align2::LEFT_CENTER,
            "文件",
            theme::regular(8.3),
            theme::text_faint(),
        );
        painter.text(
            Pos2::new(rect.right() - 190.0, header_y),
            Align2::LEFT_CENTER,
            "大小",
            theme::regular(8.3),
            theme::text_faint(),
        );
        painter.text(
            Pos2::new(rect.right() - 60.0, header_y),
            Align2::LEFT_CENTER,
            "状态",
            theme::regular(8.3),
            theme::text_faint(),
        );

        let list_rect = Rect::from_min_max(
            Pos2::new(rect.left(), header_y + 12.0),
            Pos2::new(rect.right(), rect.bottom()),
        );
        if list_rect.height() < 20.0 {
            return;
        }
        let mut list_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(list_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        egui::ScrollArea::vertical()
            .id_salt("vic-integrity-list")
            .auto_shrink([false, false])
            .show(&mut list_ui, |ui| {
                ui.set_width(list_rect.width());
                ui.spacing_mut().item_spacing.y = 0.0;
                for row in &report.rows {
                    let (row_rect, _) =
                        ui.allocate_exact_size(Vec2::new(list_rect.width(), 27.0), Sense::hover());
                    let (label, color) = match row.result {
                        gamecheck::RowResult::Ok => ("正常", theme::success()),
                        gamecheck::RowResult::Different => ("不一致", theme::close_hover()),
                        gamecheck::RowResult::Missing => ("缺失", theme::close_hover()),
                        gamecheck::RowResult::Extra => ("多余", theme::text_faint()),
                    };
                    ui.painter().text(
                        Pos2::new(row_rect.left() + 8.0, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        &row.path,
                        theme::mono(8.7),
                        if color == theme::close_hover() {
                            theme::text_soft()
                        } else {
                            theme::text_muted()
                        },
                    );
                    ui.painter().text(
                        Pos2::new(row_rect.right() - 190.0, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        row.actual_size
                            .map(gamecheck::format_bytes)
                            .unwrap_or_else(|| "—".to_owned()),
                        theme::mono(8.4),
                        theme::text_muted(),
                    );
                    ui.painter().text(
                        Pos2::new(row_rect.right() - 60.0, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        theme::regular(8.8),
                        color,
                    );
                    ui.painter().line_segment(
                        [
                            Pos2::new(row_rect.left(), row_rect.bottom() - 0.5),
                            Pos2::new(row_rect.right(), row_rect.bottom() - 0.5),
                        ],
                        Stroke::new(1.0, theme::tint(theme::border_soft(), 130)),
                    );
                }
            });
    }

    fn remove_modal(&mut self, ctx: &egui::Context) {
        let Some((branch, build)) = self.remove_confirm else {
            return;
        };
        let Some(item) = self
            .branches
            .get(branch)
            .and_then(|branch| branch.builds.get(build))
        else {
            self.remove_confirm = None;
            return;
        };
        let label = format!(
            "{} / {}  {}",
            item.package.name, item.version, item.package.owner
        );
        let mut confirmed = false;
        let mut canceled = false;
        let modal_rect =
            Rect::from_center_size(ctx.content_rect().center(), Vec2::new(390.0, 190.0));
        egui::Area::new(Id::new("vic-remove-confirm-area"))
            .fixed_pos(modal_rect.min)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                let painter = ui.painter();
                painter.rect_filled(modal_rect, 10.0, theme::surface());
                painter.rect_stroke(
                    modal_rect,
                    10.0,
                    Stroke::new(1.0, theme::border()),
                    StrokeKind::Inside,
                );
                painter.text(
                    Pos2::new(modal_rect.left() + 22.0, modal_rect.top() + 32.0),
                    Align2::LEFT_CENTER,
                    "移除本地构建？",
                    theme::strong(15.0),
                    theme::text(),
                );
                painter.text(
                    Pos2::new(modal_rect.left() + 22.0, modal_rect.top() + 62.0),
                    Align2::LEFT_CENTER,
                    "将删除已下载的构建文件及激活状态。",
                    theme::regular(9.3),
                    theme::text_muted(),
                );
                painter.text(
                    Pos2::new(modal_rect.left() + 22.0, modal_rect.top() + 84.0),
                    Align2::LEFT_CENTER,
                    label,
                    theme::mono(8.8),
                    theme::text_soft(),
                );
                let cancel_rect = Rect::from_min_size(
                    Pos2::new(modal_rect.right() - 196.0, modal_rect.bottom() - 48.0),
                    Vec2::new(78.0, 30.0),
                );
                let confirm_rect = Rect::from_min_size(
                    Pos2::new(modal_rect.right() - 106.0, modal_rect.bottom() - 48.0),
                    Vec2::new(84.0, 30.0),
                );
                let cancel = ui.interact(cancel_rect, Id::new("vic-remove-cancel"), Sense::click());
                if cancel.clicked() {
                    canceled = true;
                }
                painter.text(
                    cancel_rect.center(),
                    Align2::CENTER_CENTER,
                    "取消",
                    theme::regular(9.5),
                    theme::text_soft(),
                );
                let confirm =
                    ui.interact(confirm_rect, Id::new("vic-remove-confirm"), Sense::click());
                if confirm.clicked() {
                    confirmed = true;
                }
                painter.rect_filled(confirm_rect, 5.0, theme::accent());
                painter.text(
                    confirm_rect.center(),
                    Align2::CENTER_CENTER,
                    "确认移除",
                    theme::strong(9.5),
                    Color32::WHITE,
                );
            });

        if confirmed {
            self.remove_confirm = None;
            self.remove_build(ctx, branch, build);
        } else if canceled {
            self.remove_confirm = None;
        }
    }

    fn launch_error_modal(&mut self, ctx: &egui::Context) {
        let Some(message) = self.launch_error.clone() else {
            return;
        };
        let mut close = false;
        let modal_rect =
            Rect::from_center_size(ctx.content_rect().center(), Vec2::new(520.0, 230.0));
        egui::Area::new(Id::new("vic-launch-error-area"))
            .fixed_pos(modal_rect.min)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                let painter = ui.painter();
                painter.rect_filled(modal_rect, 10.0, theme::surface());
                painter.rect_stroke(
                    modal_rect,
                    10.0,
                    Stroke::new(1.0, theme::border()),
                    StrokeKind::Inside,
                );
                painter.text(
                    Pos2::new(modal_rect.left() + 22.0, modal_rect.top() + 30.0),
                    Align2::LEFT_CENTER,
                    "启动失败",
                    theme::strong(15.0),
                    theme::text(),
                );
                let galley = painter.layout(
                    message.clone(),
                    theme::regular(9.8),
                    theme::text_muted(),
                    modal_rect.width() - 44.0,
                );
                painter.galley(
                    Pos2::new(modal_rect.left() + 22.0, modal_rect.top() + 54.0),
                    galley,
                    theme::text_muted(),
                );
                let button = Rect::from_min_size(
                    Pos2::new(modal_rect.right() - 106.0, modal_rect.bottom() - 48.0),
                    Vec2::new(84.0, 30.0),
                );
                let response =
                    ui.interact(button, Id::new("vic-launch-error-close"), Sense::click());
                if response.clicked() {
                    close = true;
                }
                painter.rect_filled(button, 5.0, theme::accent());
                painter.text(
                    button.center(),
                    Align2::CENTER_CENTER,
                    "知道了",
                    theme::strong(9.5),
                    Color32::WHITE,
                );
            });
        if close {
            self.launch_error = None;
        }
    }

    fn cache_tab(&mut self, ui: &mut Ui, rect: Rect) {
        if rect.height() < 220.0 {
            return;
        }
        let mut body_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        egui::ScrollArea::vertical()
            .id_salt("vic-cache-scroll")
            .auto_shrink([false, false])
            .show(&mut body_ui, |ui| {
                ui.set_width(rect.width());
                let (canvas, _) =
                    ui.allocate_exact_size(Vec2::new(rect.width(), 760.0), Sense::hover());
                self.cache_canvas(ui, canvas);
            });
    }

    fn cache_canvas(&mut self, ui: &mut Ui, rect: Rect) {
        if rect.height() < 220.0 {
            return;
        }
        if self.local_cache_usage.is_none()
            && self.local_cache_scan.is_none()
            && self.local_task.is_none()
        {
            self.start_local_cache_scan(ui.ctx());
        }
        let Some(branch) = self.branches.get(self.selected) else {
            return;
        };
        let Some(package) = branch.builds.first().map(|build| build.package.clone()) else {
            return;
        };
        let branch_label = format!("{}/{}", branch.owner, branch.name);
        let working_dir = PathBuf::from(self.settings.working_dir.trim());
        let default_cache = storage::default_cache_dir(&package, &working_dir);
        let branch_dir = default_cache.parent().unwrap_or(&working_dir).to_path_buf();
        let stored = self
            .settings
            .cache_paths
            .get(&package.id)
            .cloned()
            .unwrap_or_default();

        if self.cache_input_id.as_deref() != Some(package.id.as_str()) {
            self.cache_input = stored.clone();
            self.cache_input_id = Some(package.id.clone());
            self.cache_stats = None;
            self.cache_notice = None;
        }

        let resolved = storage::resolve_cache_path(&branch_dir, &working_dir, &self.cache_input);
        let stats = self
            .cache_stats
            .as_ref()
            .filter(|(index, path, _)| *index == self.selected && path == &resolved)
            .map(|(_, _, stats)| stats.clone());
        let stats_loading = self
            .cache_stats_job
            .as_ref()
            .is_some_and(|job| job.branch == self.selected && job.path == resolved);
        if stats.is_none() && !stats_loading && self.cache_clear.is_none() {
            self.start_cache_stats(ui.ctx(), self.selected, resolved.clone());
        }

        let painter = ui.painter().with_clip_rect(rect);
        painter.text(
            Pos2::new(rect.left(), rect.top() + 18.0),
            Align2::LEFT_CENTER,
            "缓存管理",
            theme::strong(15.0),
            theme::text_soft(),
        );
        painter.text(
            Pos2::new(rect.left(), rect.top() + 43.0),
            Align2::LEFT_CENTER,
            format!("{branch_label} · 该分支的所有构建共用此缓存"),
            theme::regular(9.0),
            theme::text_muted(),
        );

        painter.text(
            Pos2::new(rect.left(), rect.top() + 78.0),
            Align2::LEFT_CENTER,
            "缓存位置",
            theme::strong(9.0),
            theme::text_soft(),
        );
        let is_custom = !stored.trim().is_empty();
        let badge_text = if is_custom { "自定义" } else { "默认" };
        let badge_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 62.0, rect.top() + 68.0),
            Vec2::new(46.0, 20.0),
        );
        widgets::pill(
            &painter,
            badge_rect,
            badge_text,
            if is_custom {
                theme::accent()
            } else {
                theme::text_muted()
            },
            if is_custom {
                theme::accent_dim()
            } else {
                theme::surface()
            },
            theme::strong(8.0),
        );

        let browse_w = 72.0;
        let field_rect = Rect::from_min_size(
            Pos2::new(rect.left(), rect.top() + 92.0),
            Vec2::new(rect.width() - browse_w - 10.0, 34.0),
        );
        painter.rect_filled(field_rect, 5.0, theme::surface());
        painter.rect_stroke(
            field_rect,
            5.0,
            Stroke::new(1.0, theme::border()),
            StrokeKind::Inside,
        );
        let mut edit_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(field_rect.shrink2(Vec2::new(9.0, 4.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let input = edit_ui.add_sized(
            field_rect.shrink2(Vec2::new(9.0, 4.0)).size(),
            egui::TextEdit::singleline(&mut self.cache_input)
                .id_salt("vic-cache-path-field")
                .hint_text("留空使用默认缓存目录")
                .font(theme::mono(9.0))
                .frame(egui::Frame::NONE),
        );
        if input.has_focus() {
            painter.rect_stroke(
                field_rect,
                5.0,
                Stroke::new(1.0, theme::accent()),
                StrokeKind::Inside,
            );
        }
        if input.changed() {
            self.cache_stats = None;
            self.cache_notice = None;
        }
        let path_commit = input.lost_focus()
            || (input.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
        if path_commit {
            self.commit_cache_path(&package.id, &self.cache_input.clone());
        }

        let browse_rect = Rect::from_min_size(
            Pos2::new(field_rect.right() + 10.0, field_rect.top()),
            Vec2::new(browse_w, 34.0),
        );
        if quiet_button(ui, browse_rect, Id::new("vic-cache-browse"), "浏览").clicked() {
            let start_dir = if resolved.is_dir() {
                resolved.clone()
            } else {
                default_cache.parent().unwrap_or(&working_dir).to_path_buf()
            };
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("选择该分支的缓存目录")
                .set_directory(start_dir)
                .pick_folder()
            {
                self.cache_input = folder.to_string_lossy().into_owned();
                self.commit_cache_path(&package.id, &self.cache_input.clone());
                self.cache_stats = None;
                self.cache_notice = None;
                ui.ctx().request_repaint();
            }
        }

        painter.text(
            Pos2::new(rect.left(), rect.top() + 140.0),
            Align2::LEFT_CENTER,
            if self.cache_input.trim().is_empty() {
                format!("留空时使用分支默认目录 · {}", default_cache.display())
            } else {
                format!("实际使用 · {}", resolved.display())
            },
            theme::regular(8.5),
            theme::text_faint(),
        );

        let stats_card = Rect::from_min_size(
            Pos2::new(rect.left(), rect.top() + 158.0),
            Vec2::new(rect.width(), 84.0),
        );
        painter.rect_stroke(
            stats_card,
            6.0,
            Stroke::new(1.0, theme::border_soft()),
            StrokeKind::Inside,
        );
        painter.text(
            Pos2::new(stats_card.left() + 16.0, stats_card.top() + 20.0),
            Align2::LEFT_CENTER,
            "当前缓存",
            theme::strong(9.0),
            theme::text_soft(),
        );
        painter.text(
            Pos2::new(stats_card.left() + 16.0, stats_card.top() + 42.0),
            Align2::LEFT_CENTER,
            resolved.to_string_lossy(),
            theme::mono(8.5),
            theme::text_muted(),
        );

        if let Some(stats) = &stats {
            if let Some(error) = &stats.error {
                painter.text(
                    Pos2::new(stats_card.left() + 16.0, stats_card.top() + 65.0),
                    Align2::LEFT_CENTER,
                    error,
                    theme::regular(8.5),
                    theme::accent(),
                );
            } else if !stats.exists {
                painter.text(
                    Pos2::new(stats_card.left() + 16.0, stats_card.top() + 65.0),
                    Align2::LEFT_CENTER,
                    "缓存目录尚未创建，首次启动时会自动生成",
                    theme::regular(8.5),
                    theme::text_faint(),
                );
            } else {
                painter.text(
                    Pos2::new(stats_card.left() + 16.0, stats_card.top() + 65.0),
                    Align2::LEFT_CENTER,
                    format!(
                        "{} 个文件   ·   {}",
                        stats.files,
                        storage::format_bytes(stats.bytes)
                    ),
                    theme::strong(9.0),
                    theme::text_soft(),
                );
                painter.text(
                    Pos2::new(stats_card.right() - 16.0, stats_card.top() + 65.0),
                    Align2::RIGHT_CENTER,
                    stats
                        .modified
                        .map(|time| format!("最近更新 {}", format_cache_time(time)))
                        .unwrap_or_else(|| "暂无更新时间".to_owned()),
                    theme::regular(8.0),
                    theme::text_faint(),
                );
            }
        } else if stats_loading {
            painter.text(
                Pos2::new(stats_card.left() + 16.0, stats_card.top() + 65.0),
                Align2::LEFT_CENTER,
                "正在统计缓存大小…",
                theme::regular(8.5),
                theme::text_muted(),
            );
        }

        let clear_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 116.0, stats_card.bottom() + 16.0),
            Vec2::new(116.0, 32.0),
        );
        let clearing = self.cache_clear.is_some();
        let clear_enabled = !clearing
            && self.running_game.is_none()
            && stats.as_ref().is_some_and(|stats| stats.exists);
        let clear = widgets::table_action(
            ui,
            clear_rect,
            Id::new("vic-cache-clear"),
            ActionVariant::Remove,
            clear_enabled,
            if clearing {
                "清空中"
            } else {
                "清空缓存"
            },
        );
        painter.text(
            Pos2::new(rect.left(), clear_rect.center().y - 7.0),
            Align2::LEFT_CENTER,
            "清空仅影响当前分支的缓存，不会删除构建文件",
            theme::regular(8.5),
            theme::text_muted(),
        );
        painter.text(
            Pos2::new(rect.left(), clear_rect.center().y + 9.0),
            Align2::LEFT_CENTER,
            if self.running_game.is_some() {
                "游戏运行期间不可清空缓存"
            } else {
                "游戏下次启动时会重新生成着色器与管线缓存"
            },
            theme::regular(8.0),
            theme::text_faint(),
        );
        if clear.clicked() {
            self.commit_cache_path(&package.id, &self.cache_input.clone());
            let answer = rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Warning)
                .set_title("清空缓存")
                .set_description(format!(
                    "将删除以下目录中的所有文件，并保留目录本身：\n\n{}\n\n此操作不可撤销。",
                    resolved.display()
                ))
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show();
            if answer == rfd::MessageDialogResult::Ok {
                self.start_cache_clear(
                    ui.ctx(),
                    self.selected,
                    resolved.clone(),
                    branch_label.clone(),
                );
            }
        }

        if let Some(notice) = &self.cache_notice {
            if notice.branch == self.selected {
                painter.circle_filled(
                    Pos2::new(rect.left() + 3.0, clear_rect.bottom() + 18.0),
                    2.2,
                    if notice.ok {
                        theme::success()
                    } else {
                        theme::accent()
                    },
                );
                painter.text(
                    Pos2::new(rect.left() + 12.0, clear_rect.bottom() + 18.0),
                    Align2::LEFT_CENTER,
                    &notice.text,
                    theme::regular(8.5),
                    if notice.ok {
                        theme::success()
                    } else {
                        theme::accent()
                    },
                );
            }
        } else if clearing {
            painter.text(
                Pos2::new(rect.left(), clear_rect.bottom() + 18.0),
                Align2::LEFT_CENTER,
                "正在清空缓存…",
                theme::regular(8.5),
                theme::text_muted(),
            );
        }

        self.local_cache_section(ui, rect, rect.top() + 336.0);
    }

    fn local_cache_section(&mut self, ui: &mut Ui, rect: Rect, mut y: f32) {
        let painter = ui.painter().with_clip_rect(rect);
        painter.text(
            Pos2::new(rect.left(), y),
            Align2::LEFT_CENTER,
            "本地缓存目录",
            theme::strong(9.5),
            theme::text_soft(),
        );
        painter.line_segment(
            [Pos2::new(rect.left() + 78.0, y), Pos2::new(rect.right(), y)],
            Stroke::new(1.0, theme::border_soft()),
        );
        painter.text(
            Pos2::new(rect.left(), y + 19.0),
            Align2::LEFT_CENTER,
            "各分支本地缓存的实际磁盘占用；清空只影响该目录，不会删除存档。",
            theme::regular(8.5),
            theme::text_faint(),
        );
        let refresh_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 58.0, y - 11.0),
            Vec2::new(58.0, 23.0),
        );
        if quiet_button(ui, refresh_rect, Id::new("vic-local-cache-refresh"), "刷新").clicked() {
            self.local_cache_scan = None;
            self.local_cache_usage = None;
            self.start_local_cache_scan(ui.ctx());
        }
        y += 35.0;

        let locations: Vec<_> = local::cache_locations()
            .into_iter()
            .filter(local::LocalLocation::exists)
            .collect();
        if locations.is_empty() {
            painter.text(
                Pos2::new(rect.left() + 12.0, y + 18.0),
                Align2::LEFT_CENTER,
                "未检测到本地缓存目录",
                theme::regular(8.5),
                theme::text_muted(),
            );
            return;
        }

        let clearing = self
            .local_task
            .as_ref()
            .filter(|job| job.kind == LocalTaskKind::ClearCache)
            .map(|job| job.path.clone());
        for location in locations {
            let row = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), 52.0));
            painter.rect_filled(row, 5.0, theme::tint(theme::surface(), 190));
            painter.rect_stroke(
                row,
                5.0,
                Stroke::new(1.0, theme::border_soft()),
                StrokeKind::Inside,
            );
            painter.circle_filled(
                Pos2::new(row.left() + 16.0, row.center().y),
                2.6,
                local_flavor_color(location.name),
            );
            painter.text(
                Pos2::new(row.left() + 26.0, row.center().y - 10.0),
                Align2::LEFT_CENTER,
                local_flavor_name(location.name),
                theme::strong(9.5),
                theme::text_soft(),
            );
            let path_clip = Rect::from_min_max(
                Pos2::new(row.left() + 26.0, row.center().y + 1.0),
                Pos2::new(row.right() - 230.0, row.bottom()),
            );
            painter.with_clip_rect(path_clip).text(
                Pos2::new(row.left() + 26.0, row.center().y + 10.0),
                Align2::LEFT_CENTER,
                location.path.to_string_lossy(),
                theme::mono(7.5),
                theme::text_faint(),
            );

            let usage = self.local_cache_usage.as_ref().and_then(|entries| {
                entries
                    .iter()
                    .find(|(path, _)| path == &location.path)
                    .map(|(_, usage)| usage)
            });
            let (size_text, size_color) = match usage {
                Some(Ok(summary)) => (
                    format!(
                        "{}  ·  {} 个文件",
                        storage::format_bytes(summary.bytes),
                        summary.files
                    ),
                    theme::text_soft(),
                ),
                Some(Err(_)) => ("统计失败".to_owned(), theme::accent()),
                None if self.local_cache_scan.is_some() => {
                    ("正在统计…".to_owned(), theme::text_muted())
                }
                None => ("—".to_owned(), theme::text_faint()),
            };
            painter.text(
                Pos2::new(row.right() - 92.0, row.center().y - 8.0),
                Align2::RIGHT_CENTER,
                size_text,
                theme::mono(8.0),
                size_color,
            );
            painter.text(
                Pos2::new(row.right() - 92.0, row.center().y + 9.0),
                Align2::RIGHT_CENTER,
                "磁盘占用",
                theme::regular(7.0),
                theme::text_faint(),
            );

            let clear_rect = Rect::from_min_size(
                Pos2::new(row.right() - 12.0 - 66.0, row.center().y - 13.0),
                Vec2::new(66.0, 26.0),
            );
            let clearing_this = clearing.as_ref().is_some_and(|path| path == &location.path);
            let enabled = self.local_task.is_none() && self.running_game.is_none();
            let clear = widgets::table_action(
                ui,
                clear_rect,
                Id::new(("vic-local-cache-clear", location.id)),
                ActionVariant::Remove,
                enabled,
                if clearing_this { "清空中" } else { "清空" },
            );
            if clear.clicked() {
                let answer = rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Warning)
                    .set_title("清空本地缓存")
                    .set_description(format!(
                        "将清空以下本地缓存目录：\n\n{}\n\n缓存可以重新生成，此操作不会影响存档。",
                        location.path.display()
                    ))
                    .set_buttons(rfd::MessageButtons::OkCancel)
                    .show();
                if answer == rfd::MessageDialogResult::Ok {
                    self.local_cache_usage = None;
                    self.start_local_cache_clear(ui.ctx(), &location);
                }
            }
            y += 58.0;
        }

        if let Some(notice) = &self.tools_notice {
            ui.painter().circle_filled(
                Pos2::new(rect.left() + 3.0, y + 4.0),
                2.2,
                if notice.ok {
                    theme::success()
                } else {
                    theme::accent()
                },
            );
            ui.painter().text(
                Pos2::new(rect.left() + 12.0, y + 4.0),
                Align2::LEFT_CENTER,
                &notice.text,
                theme::regular(8.5),
                if notice.ok {
                    theme::success()
                } else {
                    theme::accent()
                },
            );
        }
    }

    fn tools_tab(&mut self, ui: &mut Ui, rect: Rect) {
        if rect.height() < 180.0 {
            return;
        }
        let painter = ui.painter().with_clip_rect(rect);
        painter.text(
            Pos2::new(rect.left(), rect.top() + 18.0),
            Align2::LEFT_CENTER,
            "工具",
            theme::strong(15.0),
            theme::text_soft(),
        );
        painter.text(
            Pos2::new(rect.left(), rect.top() + 43.0),
            Align2::LEFT_CENTER,
            "共享存档与本地存档管理",
            theme::regular(9.0),
            theme::text_muted(),
        );

        let body_rect = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + 68.0),
            Pos2::new(rect.right(), rect.bottom()),
        );
        if body_rect.height() <= 16.0 {
            return;
        }
        let mut body_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(body_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        egui::ScrollArea::vertical()
            .id_salt("vic-tools-scroll")
            .auto_shrink([false, false])
            .show(&mut body_ui, |ui| {
                ui.set_width(body_rect.width());
                let (canvas, _) =
                    ui.allocate_exact_size(Vec2::new(body_rect.width(), 460.0), Sense::hover());
                self.tools_canvas(ui, canvas);
            });
    }

    fn tools_canvas(&mut self, ui: &mut Ui, canvas: Rect) {
        let clip = canvas.intersect(ui.clip_rect());
        let painter = ui.painter().with_clip_rect(clip);
        let working_dir = PathBuf::from(self.settings.working_dir.trim());
        let data_root = storage::data_dir(&working_dir);
        let saves_path = saves::saves_dir(&data_root);

        let section_y = canvas.top() + 10.0;
        painter.text(
            Pos2::new(canvas.left(), section_y),
            Align2::LEFT_CENTER,
            "存档",
            theme::strong(9.5),
            theme::accent(),
        );
        painter.line_segment(
            [
                Pos2::new(canvas.left() + 30.0, section_y),
                Pos2::new(canvas.right(), section_y),
            ],
            Stroke::new(1.0, theme::border_soft()),
        );

        let job_running = self.save_job.is_some();
        let game_running = self.running_game.is_some();
        let local_running = self.local_task.is_some();
        let importing = matches!(
            self.save_job.as_ref().map(|job| job.kind),
            Some(SaveJobKind::Import)
        );
        let exporting = matches!(
            self.save_job.as_ref().map(|job| job.kind),
            Some(SaveJobKind::Export)
        );
        let busy = job_running || game_running || local_running;

        let card = Rect::from_min_size(
            Pos2::new(canvas.left(), section_y + 18.0),
            Vec2::new(canvas.width(), 156.0),
        );
        painter.rect_stroke(
            card,
            6.0,
            Stroke::new(1.0, theme::border_soft()),
            StrokeKind::Inside,
        );

        painter.text(
            Pos2::new(card.left() + 18.0, card.top() + 22.0),
            Align2::LEFT_CENTER,
            "共享存档目录",
            theme::strong(10.0),
            theme::text_soft(),
        );
        let shared_pill = Rect::from_min_size(
            Pos2::new(card.left() + 118.0, card.top() + 12.0),
            Vec2::new(78.0, 20.0),
        );
        widgets::pill(
            &painter,
            shared_pill,
            "所有分支共享",
            theme::success(),
            theme::tint(theme::success(), 28),
            theme::strong(8.0),
        );
        painter.text(
            Pos2::new(card.left() + 18.0, card.top() + 53.0),
            Align2::LEFT_CENTER,
            data_root.to_string_lossy(),
            theme::mono(8.5),
            theme::text_muted(),
        );
        painter.text(
            Pos2::new(card.left() + 18.0, card.top() + 76.0),
            Align2::LEFT_CENTER,
            "存档位于 7952987A/saves · 切换分支后仍读取同一份进度",
            theme::regular(8.5),
            theme::text_faint(),
        );

        let button_size = Vec2::new(104.0, 32.0);
        let export_rect = Rect::from_min_size(
            Pos2::new(card.right() - 18.0 - button_size.x, card.top() + 17.0),
            button_size,
        );
        let import_rect = Rect::from_min_size(
            Pos2::new(export_rect.left() - 10.0 - button_size.x, export_rect.top()),
            button_size,
        );
        let can_import = !busy;
        let can_export = can_import && saves_path.is_dir();
        let import = widgets::table_action(
            ui,
            import_rect,
            Id::new("vic-saves-import"),
            ActionVariant::Download,
            can_import,
            if importing {
                "导入中…"
            } else {
                "导入存档"
            },
        );
        let export = widgets::table_action(
            ui,
            export_rect,
            Id::new("vic-saves-export"),
            ActionVariant::Upload,
            can_export,
            if exporting {
                "导出中…"
            } else {
                "导出存档"
            },
        );

        let status_y = card.top() + 124.0;
        if job_running {
            painter.text(
                Pos2::new(card.left() + 18.0, status_y),
                Align2::LEFT_CENTER,
                if importing {
                    "正在校验并导入存档…"
                } else {
                    "正在打包导出存档…"
                },
                theme::regular(8.5),
                theme::text_muted(),
            );
        } else if local_running {
            painter.text(
                Pos2::new(card.left() + 18.0, status_y),
                Align2::LEFT_CENTER,
                "本地任务进行中，共享存档操作暂时不可用",
                theme::regular(8.5),
                theme::text_muted(),
            );
        } else if let Some(notice) = &self.tools_notice {
            painter.circle_filled(
                Pos2::new(card.left() + 21.0, status_y),
                2.2,
                if notice.ok {
                    theme::success()
                } else {
                    theme::accent()
                },
            );
            painter.text(
                Pos2::new(card.left() + 30.0, status_y),
                Align2::LEFT_CENTER,
                &notice.text,
                theme::regular(8.5),
                if notice.ok {
                    theme::success()
                } else {
                    theme::accent()
                },
            );
        } else if game_running {
            painter.text(
                Pos2::new(card.left() + 18.0, status_y),
                Align2::LEFT_CENTER,
                "游戏运行期间不可导入或导出存档",
                theme::regular(8.5),
                theme::text_faint(),
            );
        } else {
            painter.text(
                Pos2::new(card.left() + 18.0, status_y),
                Align2::LEFT_CENTER,
                "导入会替换现有 7952987A/saves，导出会生成同结构 ZIP",
                theme::regular(8.5),
                theme::text_faint(),
            );
        }

        if import.clicked() {
            if let Some(archive) = rfd::FileDialog::new()
                .set_title("导入共享存档")
                .add_filter("ZIP 压缩包", &["zip"])
                .pick_file()
            {
                let answer = rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Warning)
                    .set_title("导入共享存档")
                    .set_description(format!(
                        "将从以下压缩包导入 7952987A/saves：\n\n{}\n\n当前共享存档：\n{}\n\n现有 saves 目录会被替换，此操作不可撤销。",
                        archive.display(),
                        saves_path.display()
                    ))
                    .set_buttons(rfd::MessageButtons::OkCancel)
                    .show();
                if answer == rfd::MessageDialogResult::Ok {
                    self.start_save_import(ui.ctx(), archive);
                }
            }
        }
        if export.clicked() {
            if let Some(mut destination) = rfd::FileDialog::new()
                .set_title("导出共享存档")
                .set_directory(&data_root)
                .set_file_name("7952987A.zip")
                .add_filter("ZIP 压缩包", &["zip"])
                .save_file()
            {
                if destination.extension().is_none() {
                    destination.set_extension("zip");
                }
                self.start_save_export(ui.ctx(), destination);
            }
        }

        let mut local_action = None;
        let mut y = card.bottom() + 28.0;
        let save_locations = local::save_locations();
        y = self.paint_save_locations(ui, canvas, y, &save_locations, busy, &mut local_action);

        if let Some(task) = &self.local_task {
            ui.painter().text(
                Pos2::new(canvas.left(), y),
                Align2::LEFT_CENTER,
                format!("正在处理 {}…", task.label),
                theme::regular(8.5),
                theme::accent(),
            );
        } else if let Some(notice) = &self.tools_notice {
            ui.painter().circle_filled(
                Pos2::new(canvas.left() + 3.0, y),
                2.2,
                if notice.ok {
                    theme::success()
                } else {
                    theme::accent()
                },
            );
            ui.painter().text(
                Pos2::new(canvas.left() + 13.0, y),
                Align2::LEFT_CENTER,
                &notice.text,
                theme::regular(8.5),
                if notice.ok {
                    theme::success()
                } else {
                    theme::accent()
                },
            );
        }

        // The confirmations are intentionally last: painter borrows have ended
        // and a modal can safely block this frame.
        if let Some(action) = local_action {
            if !busy {
                match action {
                    LocalUiAction::ImportSave(location) => {
                        let answer = rfd::MessageDialog::new()
                            .set_level(rfd::MessageLevel::Warning)
                            .set_title("导入本地存档")
                            .set_description(format!(
                                "将从以下本地存档导入：\n\n{}\n\n导入会覆盖当前共享存档：\n{}\n\n现有 7952987A/saves 会被替换，此操作不可撤销。",
                                location.path.display(),
                                saves_path.display()
                            ))
                            .set_buttons(rfd::MessageButtons::OkCancel)
                            .show();
                        if answer == rfd::MessageDialogResult::Ok {
                            self.start_local_import(ui.ctx(), &location);
                        }
                    }
                    LocalUiAction::RemoveSave(location) => {
                        let answer = rfd::MessageDialog::new()
                            .set_level(rfd::MessageLevel::Warning)
                            .set_title("移除本地存档")
                            .set_description(format!(
                                "将永久删除以下本地存档目录：\n\n{}\n\n此操作不会影响共享存档，但不可撤销。",
                                location.path.display()
                            ))
                            .set_buttons(rfd::MessageButtons::OkCancel)
                            .show();
                        if answer == rfd::MessageDialogResult::Ok {
                            self.start_local_remove(ui.ctx(), &location);
                        }
                    }
                }
            }
        }
    }

    fn paint_save_locations(
        &mut self,
        ui: &mut Ui,
        canvas: Rect,
        mut y: f32,
        locations: &[local::LocalLocation],
        busy: bool,
        action: &mut Option<LocalUiAction>,
    ) -> f32 {
        let painter = ui
            .painter()
            .with_clip_rect(canvas.intersect(ui.clip_rect()));
        painter.text(
            Pos2::new(canvas.left(), y),
            Align2::LEFT_CENTER,
            "本地存档",
            theme::strong(9.5),
            theme::text_soft(),
        );
        painter.line_segment(
            [
                Pos2::new(canvas.left() + 48.0, y),
                Pos2::new(canvas.right(), y),
            ],
            Stroke::new(1.0, theme::border_soft()),
        );
        painter.text(
            Pos2::new(canvas.left(), y + 19.0),
            Align2::LEFT_CENTER,
            "只扫描下列固定目录，仅显示当前存在的存档。",
            theme::regular(8.5),
            theme::text_faint(),
        );
        y += 34.0;

        let existing: Vec<_> = locations
            .iter()
            .filter(|location| location.exists())
            .cloned()
            .collect();
        let shared_saves = saves::saves_dir(&storage::data_dir(Path::new(
            self.settings.working_dir.trim(),
        )));
        if existing.is_empty() {
            let empty =
                Rect::from_min_size(Pos2::new(canvas.left(), y), Vec2::new(canvas.width(), 44.0));
            painter.rect_filled(empty, 5.0, theme::tint(theme::surface(), 150));
            painter.text(
                empty.center() + Vec2::new(0.0, -6.0),
                Align2::CENTER_CENTER,
                "未检测到本地存档",
                theme::regular(8.5),
                theme::text_muted(),
            );
            painter.text(
                empty.center() + Vec2::new(0.0, 10.0),
                Align2::CENTER_CENTER,
                "启动对应分支并保存一次后，这里会自动出现",
                theme::regular(8.0),
                theme::text_faint(),
            );
            return y + 58.0;
        }

        for location in existing {
            let row =
                Rect::from_min_size(Pos2::new(canvas.left(), y), Vec2::new(canvas.width(), 44.0));
            painter.rect_filled(row, 5.0, theme::tint(theme::surface(), 190));
            painter.rect_stroke(
                row,
                5.0,
                Stroke::new(1.0, theme::border_soft()),
                StrokeKind::Inside,
            );
            let flavor = local_flavor_name(location.name);
            painter.circle_filled(
                Pos2::new(row.left() + 16.0, row.center().y),
                2.6,
                local_flavor_color(location.name),
            );
            painter.text(
                Pos2::new(row.left() + 26.0, row.center().y - 8.0),
                Align2::LEFT_CENTER,
                flavor,
                theme::strong(9.5),
                theme::text_soft(),
            );
            let path_clip = Rect::from_min_max(
                Pos2::new(row.left() + 26.0, row.center().y),
                Pos2::new(row.right() - 142.0, row.bottom()),
            );
            painter.with_clip_rect(path_clip).text(
                Pos2::new(row.left() + 26.0, row.center().y + 9.0),
                Align2::LEFT_CENTER,
                location.path.to_string_lossy(),
                theme::mono(7.5),
                theme::text_faint(),
            );
            if let Some(modified) = location.modified() {
                painter.text(
                    Pos2::new(row.right() - 138.0, row.center().y - 8.0),
                    Align2::RIGHT_CENTER,
                    format_cache_time(modified),
                    theme::regular(7.5),
                    theme::text_faint(),
                );
            }
            let shared = local::same_path(&location.path, &shared_saves);
            if shared {
                painter.text(
                    Pos2::new(row.right() - 12.0, row.center().y),
                    Align2::RIGHT_CENTER,
                    "当前共享",
                    theme::regular(8.0),
                    theme::text_faint(),
                );
            } else {
                let remove_rect = Rect::from_min_size(
                    Pos2::new(row.right() - 12.0 - 56.0, row.center().y - 13.0),
                    Vec2::new(56.0, 26.0),
                );
                let import_rect = Rect::from_min_size(
                    Pos2::new(remove_rect.left() - 8.0 - 56.0, remove_rect.top()),
                    Vec2::new(56.0, 26.0),
                );
                let import = widgets::table_action(
                    ui,
                    import_rect,
                    Id::new(("vic-local-save-import", location.id)),
                    ActionVariant::Download,
                    !busy,
                    "导入",
                );
                let remove = widgets::table_action(
                    ui,
                    remove_rect,
                    Id::new(("vic-local-save-remove", location.id)),
                    ActionVariant::Remove,
                    !busy,
                    "移除",
                );
                if import.clicked() {
                    *action = Some(LocalUiAction::ImportSave(location.clone()));
                }
                if remove.clicked() {
                    *action = Some(LocalUiAction::RemoveSave(location.clone()));
                }
            }
            y += 48.0;
        }
        y + 14.0
    }

    fn logs_tab(&mut self, ui: &mut Ui, rect: Rect) {
        if rect.height() < 60.0 {
            return;
        }

        let painter = ui.painter().with_clip_rect(rect);
        let title_rect = painter.text(
            Pos2::new(rect.left(), rect.top() + 18.0),
            Align2::LEFT_CENTER,
            "启动器日志",
            theme::strong(12.0),
            theme::text_soft(),
        );
        painter.text(
            Pos2::new(title_rect.right() + 10.0, rect.top() + 18.0),
            Align2::LEFT_CENTER,
            "仅记录本次运行",
            theme::regular(8.5),
            theme::text_faint(),
        );

        let clear_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 48.0, rect.top() + 6.0),
            Vec2::new(48.0, 24.0),
        );
        let clear = ui.interact(clear_rect, Id::new("vic-log-clear"), Sense::click());
        if clear.hovered() {
            painter.rect_filled(clear_rect, 4.0, theme::surface_hover());
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        painter.text(
            clear_rect.center(),
            Align2::CENTER_CENTER,
            "清空",
            theme::regular(8.5),
            if clear.hovered() {
                theme::text()
            } else {
                theme::text_muted()
            },
        );
        painter.text(
            Pos2::new(clear_rect.left() - 12.0, rect.top() + 18.0),
            Align2::RIGHT_CENTER,
            format!("{} 条记录", self.logs.len()),
            theme::regular(8.5),
            theme::text_faint(),
        );
        if clear.clicked() {
            self.logs.clear();
            ui.ctx().request_repaint();
        }

        let header = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + 40.0),
            Pos2::new(rect.right(), rect.top() + 72.0),
        );
        painter.line_segment(
            [
                Pos2::new(header.left(), header.bottom() - 0.5),
                Pos2::new(header.right(), header.bottom() - 0.5),
            ],
            Stroke::new(1.0, theme::border_soft()),
        );

        let time_x = rect.left() + 4.0;
        let level_x = rect.left() + 66.0;
        let source_x = rect.left() + 124.0;
        let message_x = rect.left() + 186.0;
        let header_font = theme::regular(8.5);
        let header_color = theme::text_faint();
        painter.text(
            Pos2::new(time_x, header.center().y),
            Align2::LEFT_CENTER,
            "时间",
            header_font.clone(),
            header_color,
        );
        painter.text(
            Pos2::new(level_x, header.center().y),
            Align2::LEFT_CENTER,
            "级别",
            header_font.clone(),
            header_color,
        );
        painter.text(
            Pos2::new(source_x, header.center().y),
            Align2::LEFT_CENTER,
            "来源",
            header_font.clone(),
            header_color,
        );
        painter.text(
            Pos2::new(message_x, header.center().y),
            Align2::LEFT_CENTER,
            "内容",
            header_font.clone(),
            header_color,
        );
        painter.text(
            Pos2::new(rect.right() - 27.0, header.center().y),
            Align2::CENTER_CENTER,
            "操作",
            header_font,
            header_color,
        );

        let list_rect = Rect::from_min_max(
            Pos2::new(rect.left(), header.bottom()),
            Pos2::new(rect.right(), rect.bottom() - 6.0),
        );
        if list_rect.height() <= 12.0 {
            return;
        }

        if self.logs.is_empty() {
            painter.text(
                list_rect.center() + Vec2::new(0.0, -8.0),
                Align2::CENTER_CENTER,
                "暂无日志",
                theme::strong(11.0),
                theme::text_muted(),
            );
            painter.text(
                list_rect.center() + Vec2::new(0.0, 14.0),
                Align2::CENTER_CENTER,
                "启动器操作会记录在这里",
                theme::regular(9.0),
                theme::text_faint(),
            );
            return;
        }

        let mut list_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(list_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        list_ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt("vic-log-list")
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(&mut list_ui, |ui| {
                ui.set_width(list_rect.width());
                for (index, entry) in self.logs.entries().iter().enumerate() {
                    let (row_rect, response) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::hover());
                    if response.hovered() {
                        ui.painter()
                            .rect_filled(row_rect, 0.0, theme::surface_hover());
                    }
                    if entry.level == LogLevel::Error {
                        ui.painter().rect_filled(
                            row_rect,
                            0.0,
                            theme::tint(theme::close_hover(), 12),
                        );
                        ui.painter().rect_filled(
                            Rect::from_min_size(row_rect.min, Vec2::new(2.0, row_rect.height())),
                            0.0,
                            theme::close_hover(),
                        );
                    }

                    ui.painter().text(
                        Pos2::new(time_x, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        &entry.time,
                        theme::mono(8.5),
                        theme::text_faint(),
                    );

                    let (level_color, message_color) = match entry.level {
                        LogLevel::Info => (theme::text_muted(), theme::text_soft()),
                        LogLevel::Success => (theme::success(), theme::text_soft()),
                        LogLevel::Warn => (theme::accent(), theme::text()),
                        LogLevel::Error => (theme::close_hover(), theme::text()),
                    };
                    ui.painter().circle_filled(
                        Pos2::new(level_x + 2.0, row_rect.center().y),
                        2.2,
                        level_color,
                    );
                    ui.painter().text(
                        Pos2::new(level_x + 9.0, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        entry.level.label(),
                        theme::mono(7.5),
                        level_color,
                    );
                    ui.painter().text(
                        Pos2::new(source_x, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        &entry.source,
                        theme::mono(7.5),
                        theme::text_muted(),
                    );

                    let message_clip = Rect::from_min_max(
                        Pos2::new(message_x, row_rect.top()),
                        Pos2::new(rect.right() - 58.0, row_rect.bottom()),
                    );
                    ui.painter().with_clip_rect(message_clip).text(
                        Pos2::new(message_x, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        &entry.message,
                        theme::regular(9.5),
                        message_color,
                    );

                    let copy_rect = Rect::from_min_size(
                        Pos2::new(rect.right() - 50.0, row_rect.center().y - 9.0),
                        Vec2::new(46.0, 18.0),
                    );
                    let copy =
                        widgets::copy_button(ui, copy_rect, Id::new(("vic-log-copy", index)));
                    if copy.clicked() {
                        ui.ctx().copy_text(entry.plain_text());
                    }

                    ui.painter().line_segment(
                        [
                            Pos2::new(row_rect.left() + 4.0, row_rect.bottom() - 0.5),
                            Pos2::new(row_rect.right(), row_rect.bottom() - 0.5),
                        ],
                        Stroke::new(1.0, theme::tint(theme::border_soft(), 120)),
                    );
                    if !copy.hovered() {
                        let _ = response.on_hover_text(&entry.message);
                    }
                }
                ui.allocate_space(Vec2::new(ui.available_width(), 8.0));
            });
    }

    fn chrome(&mut self, ui: &mut Ui, full: Rect) {
        // Leave the updater button out of the drag surface; otherwise it would
        // sit underneath a later, window-wide interaction region.
        let sidebar_header =
            Rect::from_min_size(full.min, Vec2::new(theme::SIDEBAR_W, theme::HEADER_H));
        let update_rect = update_button_rect(sidebar_header);
        let drag_left = Rect::from_min_max(
            full.min,
            Pos2::new(update_rect.left() - 10.0, full.top() + 70.0),
        );
        let drag_right = Rect::from_min_max(
            Pos2::new(full.left() + theme::SIDEBAR_W, full.top()),
            Pos2::new(full.right() - 192.0, full.top() + 70.0),
        );
        let drag_left = ui.interact(
            drag_left,
            Id::new("vic-title-drag-left"),
            Sense::click_and_drag(),
        );
        let drag_right = ui.interact(
            drag_right,
            Id::new("vic-title-drag-right"),
            Sense::click_and_drag(),
        );
        if drag_left.drag_started() || drag_right.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag_left.double_clicked() || drag_right.double_clicked() {
            let maximized = ui
                .input(|input| input.viewport().maximized)
                .unwrap_or(false);
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }

        let button_size = Vec2::new(34.0, 30.0);
        let total_w = button_size.x * 4.0 + 12.0;
        let start_x = full.right() - 24.0 - total_w;
        let button_y = full.top() + 17.0;
        let mut command = None;

        for (index, control) in [
            WindowControl::Theme,
            WindowControl::Settings,
            WindowControl::Minimize,
            WindowControl::Close,
        ]
        .into_iter()
        .enumerate()
        {
            let button_rect = Rect::from_min_size(
                Pos2::new(start_x + index as f32 * (button_size.x + 4.0), button_y),
                button_size,
            );
            let tooltip = match control {
                WindowControl::Theme => {
                    if self.light_theme {
                        "切换到深色主题"
                    } else {
                        "切换到浅色主题"
                    }
                }
                WindowControl::Settings => "设置",
                WindowControl::Minimize => "最小化",
                WindowControl::Close => "关闭",
            };
            let response = widgets::window_control(
                ui,
                button_rect,
                Id::new(("vic-window-control", index)),
                control,
                tooltip,
            );
            if response.clicked() {
                command = Some(control);
            }
        }

        match command {
            Some(WindowControl::Theme) => {
                self.light_theme = !self.light_theme;
                theme::set_mode(ui.ctx(), self.light_theme);
                self.logs.push(
                    LogLevel::Info,
                    "UI",
                    if self.light_theme {
                        "切换到浅色主题"
                    } else {
                        "切换到深色主题"
                    },
                );
            }
            Some(WindowControl::Settings) => {
                self.settings_open = true;
                self.logs.push(LogLevel::Info, "SETTINGS", "打开启动器设置");
            }
            Some(WindowControl::Minimize) => {
                ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
            }
            Some(WindowControl::Close) => {
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }
            None => {}
        }
    }

    fn paint_firewall_gate(&mut self, ui: &mut Ui, left: f32, top: f32, _time: f32) {
        let job_action = self.firewall_job.as_ref().map(|job| job.action);
        let status = self.firewall_status.clone();
        let error = self.firewall_error.clone();
        let painter = ui.painter();
        let color = theme::close_hover();
        let reason = if job_action == Some(FirewallAction::Repair) {
            "正在请求管理员权限，请在 UAC 中确认".to_owned()
        } else if job_action == Some(FirewallAction::Check) {
            "正在检查系统防火墙和当前构建的阻止规则…".to_owned()
        } else if let Some(error) = error.as_deref() {
            clip_footer_text(error, 22)
        } else if let Some(status) = status.as_ref() {
            status.summary()
        } else {
            "需要开启防火墙并添加阻止规则".to_owned()
        };
        let button_label = match job_action {
            Some(FirewallAction::Repair) => "正在处理…",
            Some(FirewallAction::Check) => "正在检查…",
            None if error.is_some() => "重试并一键启用",
            None => status
                .as_ref()
                .map(firewall::Status::repair_label)
                .unwrap_or("一键启用防护"),
        };

        painter.text(
            Pos2::new(left, top + 15.0),
            Align2::LEFT_CENTER,
            "网络防护",
            theme::regular(8.0),
            theme::text_faint(),
        );
        widgets::draw_shield(painter, Pos2::new(left + 5.0, top + 34.0), color);
        painter.text(
            Pos2::new(left + 16.0, top + 34.0),
            Align2::LEFT_CENTER,
            "启动前需要防火墙保护",
            theme::strong(9.4),
            color,
        );
        painter.text(
            Pos2::new(left, top + 51.0),
            Align2::LEFT_CENTER,
            reason,
            theme::regular(8.2),
            theme::text_secondary(),
        );

        let button_rect =
            Rect::from_min_size(Pos2::new(left + 1.0, top + 65.0), Vec2::new(178.0, 27.0));
        let response = firewall_button(
            ui,
            button_rect,
            job_action.is_none(),
            button_label,
            "启用 Windows 防火墙，并为当前构建添加出站/入站阻止规则",
        );
        if response.clicked() {
            self.start_firewall_repair(ui.ctx());
        }
    }

    fn footer(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().with_clip_rect(rect);
        painter.line_segment(
            [
                Pos2::new(rect.left(), rect.top() + 0.5),
                Pos2::new(rect.right(), rect.top() + 0.5),
            ],
            Stroke::new(1.0, theme::border()),
        );

        let launch_w = 178.0;
        let launch_rect = Rect::from_min_size(
            Pos2::new(
                rect.right() - 24.0 - launch_w,
                rect.top() + (theme::LAUNCH_H - 44.0) * 0.5,
            ),
            Vec2::new(launch_w, 44.0),
        );

        let checklist_right = launch_rect.left() - 24.0;
        let checklist_left = checklist_right - 190.0;
        let clip = Rect::from_min_max(
            Pos2::new(rect.left() + 24.0, rect.top()),
            Pos2::new(checklist_left - 20.0, rect.bottom()),
        );
        let text_painter = painter.with_clip_rect(clip);
        let left = rect.left() + 24.0;

        if let Some(active) = self.active {
            let branch = &self.branches[active.branch];
            let build = &branch.builds[active.build];
            let y = rect.top() + 23.0;

            text_painter.circle_filled(Pos2::new(left + 3.0, y), 2.8, theme::accent());
            let label_rect = text_painter.text(
                Pos2::new(left + 13.0, y),
                Align2::LEFT_CENTER,
                "当前激活",
                theme::regular(8.5),
                theme::text_muted(),
            );
            let name_rect = text_painter.text(
                Pos2::new(label_rect.right() + 16.0, y),
                Align2::LEFT_CENTER,
                format!("{} / {}", branch.owner, branch.name),
                theme::strong(14.0),
                theme::text(),
            );
            let footer_repository = ui.interact(
                name_rect.expand2(Vec2::new(2.0, 3.0)),
                Id::new("vic-footer-repository"),
                Sense::click(),
            );
            if footer_repository.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                text_painter.line_segment(
                    [
                        Pos2::new(name_rect.left(), name_rect.bottom() + 1.0),
                        Pos2::new(name_rect.right(), name_rect.bottom() + 1.0),
                    ],
                    Stroke::new(1.0, theme::accent()),
                );
            }
            if footer_repository.clicked() {
                ui.ctx()
                    .open_url(egui::OpenUrl::new_tab(branch.repository_url()));
            }

            let version_font = theme::strong(9.0);
            let version_galley = text_painter.layout_no_wrap(
                build.version.clone(),
                version_font.clone(),
                theme::text_secondary(),
            );
            let version_rect = Rect::from_min_size(
                Pos2::new(name_rect.right() + 10.0, y - 9.5),
                Vec2::new(version_galley.size().x + 14.0, 19.0),
            );
            text_painter.rect_filled(version_rect, 4.0, theme::surface());
            text_painter.text(
                version_rect.center(),
                Align2::CENTER_CENTER,
                &build.version,
                version_font,
                theme::text_secondary(),
            );

            let args = branch.launch.args_line();
            let game = if self.settings.game_dir.trim().is_empty() {
                format!("<{}>", branch.launch.manifest.game.file_name)
            } else {
                Path::new(self.settings.game_dir.trim())
                    .join(&branch.launch.manifest.game.file_name)
                    .display()
                    .to_string()
            };
            let command = if args.is_empty() {
                format!("victory.exe \"{game}\"")
            } else {
                format!("victory.exe {args} \"{game}\"")
            };
            let prefix_rect = text_painter.text(
                Pos2::new(left, rect.top() + 48.0),
                Align2::LEFT_CENTER,
                "›",
                theme::strong(12.0),
                theme::accent(),
            );
            text_painter.text(
                Pos2::new(prefix_rect.right() + 8.0, rect.top() + 48.0),
                Align2::LEFT_CENTER,
                command,
                theme::mono(9.5),
                theme::text_soft(),
            );

            text_painter.text(
                Pos2::new(left, rect.top() + 69.0),
                Align2::LEFT_CENTER,
                branch.launch.note(),
                theme::regular(9.0),
                theme::text_muted(),
            );
        } else {
            text_painter.text(
                Pos2::new(left, rect.top() + 34.0),
                Align2::LEFT_CENTER,
                "当前未激活任何构建",
                theme::strong(13.0),
                theme::text_muted(),
            );
            text_painter.text(
                Pos2::new(left, rect.top() + 58.0),
                Align2::LEFT_CENTER,
                "请从版本列表下载并激活一个构建。",
                theme::regular(9.5),
                theme::text_faint(),
            );
        }

        let integrity_ok = self.integrity_passed();
        let active_ok = self.active.is_some();
        let game_ok = !self.settings.game_dir.trim().is_empty();
        let game_running = self.running_game.is_some();
        let firewall_ok = self.firewall_launch_ok();
        let firewall_gate = self.firewall_needs_attention();
        let task_busy = self.background_busy();
        let launch_enabled =
            integrity_ok && active_ok && game_ok && !game_running && firewall_ok && !task_busy;
        let icon_time = ui.ctx().input(|input| input.time) as f32;

        if firewall_gate {
            self.paint_firewall_gate(ui, checklist_left, rect.top(), icon_time);
        } else {
            text_painter.text(
                Pos2::new(checklist_left, rect.top() + 20.0),
                Align2::LEFT_CENTER,
                "启动条件",
                theme::regular(8.0),
                theme::text_faint(),
            );
            let integrity_icon = if matches!(self.integrity, IntegrityState::Checking { .. }) {
                ChecklistIcon::Busy
            } else if integrity_ok {
                ChecklistIcon::Ok
            } else {
                ChecklistIcon::Fail
            };
            draw_check_item(
                ui,
                Pos2::new(checklist_left, rect.top() + 40.0),
                "检测游戏完整性",
                integrity_icon,
                icon_time,
            );
            draw_check_item(
                ui,
                Pos2::new(checklist_left, rect.top() + 60.0),
                "激活一个分支",
                if active_ok {
                    ChecklistIcon::Ok
                } else {
                    ChecklistIcon::Fail
                },
                icon_time,
            );
            if self.firewall_target.is_some() {
                draw_check_item(
                    ui,
                    Pos2::new(checklist_left, rect.top() + 80.0),
                    "防火墙阻止规则",
                    if firewall_ok {
                        ChecklistIcon::Ok
                    } else {
                        ChecklistIcon::Fail
                    },
                    icon_time,
                );
            }
        }

        let launch_running = self
            .running_game
            .as_ref()
            .map(|running| launch_status(running.started.elapsed()));
        let launch =
            widgets::launch_button(ui, launch_rect, launch_enabled, launch_running.as_deref());
        if launch.clicked() {
            self.launch_active(&ui.ctx().clone());
        }

        if let Some(progress) = self.task_progress() {
            let bar = Rect::from_min_max(
                Pos2::new(rect.left(), (rect.bottom() - 5.0).max(rect.top())),
                rect.max,
            );
            painter.rect_filled(bar, 0.0, theme::surface());
            let fill = Rect::from_min_size(
                bar.min,
                Vec2::new(
                    (bar.width() * progress.clamp(0.0, 1.0)).max(2.0),
                    bar.height(),
                ),
            );
            painter.rect_filled(fill, 0.0, theme::accent());
        }
    }

    fn scan_local(&mut self, ctx: &egui::Context) {
        if self.branches.is_empty() {
            self.logs.push(
                LogLevel::Warn,
                "SCAN",
                "没有已加载的分支；请先联网刷新一次版本信息，再扫描本地目录",
            );
            return;
        }

        let roots = vec![PathBuf::from(self.settings.working_dir.trim())];
        let mut found: Vec<(usize, usize, PathBuf)> = Vec::new();
        for (branch_idx, branch) in self.branches.iter().enumerate() {
            for (build_idx, build) in branch.builds.iter().enumerate() {
                if let Some(path) = find_local_executable(&roots, &build.package) {
                    found.push((branch_idx, build_idx, path));
                }
            }
        }

        if found.is_empty() {
            if let Some(directory) = rfd::FileDialog::new()
                .set_title("选择包含 Victory 的目录")
                .pick_folder()
            {
                let selected_root = vec![directory];
                for (branch_idx, branch) in self.branches.iter().enumerate() {
                    for (build_idx, build) in branch.builds.iter().enumerate() {
                        if let Some(path) = find_local_executable(&selected_root, &build.package) {
                            found.push((branch_idx, build_idx, path));
                        }
                    }
                }
            }
        }

        if found.is_empty() {
            self.logs.push(
                LogLevel::Warn,
                "SCAN",
                "没有在本地找到已安装的 Victory；可先下载，或在选择窗口中指定目录",
            );
            ctx.request_repaint();
            return;
        }

        let mut first: Option<(usize, usize)> = None;
        for (branch_idx, build_idx, path) in &found {
            let build = &mut self.branches[*branch_idx].builds[*build_idx];
            build.downloaded = true;
            build.local_exe = Some(path.clone());
            if first.is_none() {
                first = Some((*branch_idx, *build_idx));
            }
        }
        if self.active.is_none() {
            self.active = first.map(|(branch, build)| ActiveBuild { branch, build });
        }
        self.logs.push(
            LogLevel::Success,
            "SCAN",
            format!("已在本地找到 {} 个可用的 Victory 构建", found.len()),
        );
        ctx.request_repaint();
    }

    fn launch_active(&mut self, ctx: &egui::Context) {
        if self.running_game.is_some() {
            return;
        }
        if self.background_busy() {
            self.logs.push(
                LogLevel::Warn,
                "LAUNCH",
                "有任务正在进行，请等待进度完成后再启动",
            );
            ctx.request_repaint();
            return;
        }
        let Some(active) = self.active else {
            return;
        };
        let Some((branch, build)) = active.resolve(&self.branches) else {
            self.logs
                .push(LogLevel::Error, "LAUNCH", "激活的构建已不存在");
            return;
        };

        if !self.integrity_passed() {
            self.logs
                .push(LogLevel::Warn, "LAUNCH", "启动前请先完成游戏完整性检测");
            self.tab = Tab::Integrity;
            ctx.request_repaint();
            return;
        }

        let game_dir = self.settings.game_dir.trim();
        if game_dir.is_empty() {
            self.logs.push(
                LogLevel::Warn,
                "LAUNCH",
                "请先在“设置 → 游戏设置”中选择游戏目录",
            );
            self.settings_open = true;
            self.settings_page = settings::Page::Game;
            ctx.request_repaint();
            return;
        }
        let game_path = Path::new(game_dir).join(&build.package.launch.game.file_name);
        if !game_path.is_file() {
            self.logs.push(
                LogLevel::Error,
                "LAUNCH",
                format!("游戏程序不存在：{}", game_path.display()),
            );
            self.settings_open = true;
            self.settings_page = settings::Page::Game;
            ctx.request_repaint();
            return;
        }

        let package = build.package.clone();
        let manifest = build.package.launch.clone();
        let values = build.values.clone();
        let working_dir = PathBuf::from(self.settings.working_dir.trim());
        let cache_override = self
            .settings
            .cache_paths
            .get(&package.id)
            .cloned()
            .unwrap_or_default();
        let branch_storage =
            storage::BranchStorage::for_package(&package, &working_dir, &cache_override);
        if let Err(error) = branch_storage.ensure_dirs() {
            self.logs
                .push(LogLevel::Error, "CACHE", format!("缓存目录不可用：{error}"));
            self.launch_error = Some(error);
            return;
        }
        let scanned_exe = build
            .local_exe
            .as_ref()
            .filter(|path| path.is_file())
            .cloned();
        let (executable, args, mut env) = if let Some(executable) = scanned_exe {
            let package_dir = executable.parent().unwrap_or(&working_dir);
            let game_dir = game_path.parent().unwrap_or(Path::new(""));
            let mut env = manifest.environment(package_dir, game_dir, &working_dir, &values);
            env.entry("VICTORY_GAME_DIR".to_owned())
                .or_insert_with(|| game_dir.to_string_lossy().into_owned());
            let mut args = manifest.args(&values);
            args.push(game_path.to_string_lossy().into_owned());
            (executable, args, env)
        } else {
            match packages::launch(&package, &working_dir, &game_path, &values) {
                Ok(launch) => launch,
                Err(error) => {
                    self.logs
                        .push(LogLevel::Error, "LAUNCH", format!("启动失败：{error}"));
                    self.launch_error = Some(error);
                    return;
                }
            }
        };
        branch_storage.apply_environment(&mut env);

        if firewall::supported() && !self.firewall_launch_ok() {
            let checking = self
                .firewall_job
                .as_ref()
                .is_some_and(|job| job.action == FirewallAction::Check);
            if checking {
                self.logs.push(
                    LogLevel::Warn,
                    "FIREWALL",
                    "正在检查防火墙保护，请稍候再启动",
                );
            } else {
                self.logs.push(
                    LogLevel::Warn,
                    "FIREWALL",
                    "启动已阻止：必须先开启 Windows 防火墙，并添加当前构建的入站/出站阻止规则",
                );
            }
            ctx.request_repaint();
            return;
        }

        let mut command = Command::new(&executable);
        command.args(&args);
        command.envs(&env);
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        if let Some(directory) = executable.parent() {
            command.current_dir(directory);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }

        self.last_victory_error.clear();
        self.logs.push(
            LogLevel::Info,
            "CACHE",
            format!(
                "缓存目录：{} · 共享存档：{}",
                branch_storage.cache_dir.display(),
                branch_storage.data_dir.display()
            ),
        );
        self.logs.push(
            LogLevel::Info,
            "LAUNCH",
            format!("执行命令：{} {}", executable.display(), args.join(" ")),
        );

        let label = format!("{}/{} {}", branch.owner, branch.name, build.version);
        match command.spawn() {
            Ok(mut child) => {
                let (output_tx, output_rx) = mpsc::channel();
                if let Some(stdout) = child.stdout.take() {
                    spawn_victory_reader(stdout, false, output_tx.clone());
                }
                if let Some(stderr) = child.stderr.take() {
                    spawn_victory_reader(stderr, true, output_tx);
                }
                self.launch_output_rx = Some(output_rx);

                let pid = child.id();
                self.running_game = Some(RunningGame {
                    child,
                    pid,
                    label: label.clone(),
                    started: Instant::now(),
                });
                self.logs.push(
                    LogLevel::Success,
                    "LAUNCH",
                    format!("已启动 {label} · PID {pid}，正在读取 Victory 日志"),
                );
            }
            Err(error) => {
                self.logs.push(
                    LogLevel::Error,
                    "LAUNCH",
                    format!("无法启动 Victory：{error}"),
                );
                self.launch_error = Some(format!("无法启动 Victory：{error}"));
            }
        }
    }
}

fn load_background(ctx: &egui::Context, path: &str) -> Option<egui::TextureHandle> {
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mut image = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let max_side = ctx.input(|input| input.max_texture_side).max(1);
    fit_background(&mut image, max_side);
    let size = [image.width() as usize, image.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    Some(ctx.load_texture(
        "vic-custom-background",
        color_image,
        egui::TextureOptions::LINEAR,
    ))
}

fn load_splash(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let bytes = include_bytes!("../xbs_splash.png");
    let mut image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let max_side = ctx.input(|input| input.max_texture_side).max(1);
    fit_background(&mut image, max_side);
    let size = [image.width() as usize, image.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
    Some(ctx.load_texture(
        "vic-splash-background",
        color_image,
        egui::TextureOptions::LINEAR,
    ))
}

fn fit_rect(container: Rect, content: Vec2) -> Rect {
    if content.x <= 0.0 || content.y <= 0.0 {
        return container;
    }
    let scale = (container.width() / content.x).min(container.height() / content.y);
    let size = content * scale;
    Rect::from_center_size(container.center(), size)
}

fn cover_rect(container: Rect, content: Vec2) -> Rect {
    if content.x <= 0.0 || content.y <= 0.0 {
        return container;
    }
    let scale = (container.width() / content.x).max(container.height() / content.y);
    let size = content * scale;
    Rect::from_center_size(container.center(), size)
}

fn fit_background(image: &mut image::RgbaImage, max_side: usize) {
    let width = image.width();
    let height = image.height();
    let longest = width.max(height) as usize;
    if longest <= max_side {
        return;
    }

    let scale = max_side as f32 / longest as f32;
    let target_width = ((width as f32 * scale).round() as u32).max(1);
    let target_height = ((height as f32 * scale).round() as u32).max(1);
    *image = image::imageops::resize(
        image,
        target_width,
        target_height,
        image::imageops::FilterType::Lanczos3,
    );
}

fn find_local_executable(roots: &[PathBuf], package: &Package) -> Option<PathBuf> {
    let wanted = package.launch.executable.to_ascii_lowercase();
    let fallback = "victory.exe";
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        if let Some(found) = find_executable_below(root, &wanted, fallback, 0) {
            return Some(found);
        }
    }
    None
}

fn find_executable_below(
    directory: &Path,
    wanted: &str,
    fallback: &str,
    depth: usize,
) -> Option<PathBuf> {
    if depth > 6 {
        return None;
    }
    let entries = std::fs::read_dir(directory).ok()?;
    let mut directories = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            directories.push(path);
        } else if file_type.is_file() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name == wanted || (name == fallback && fallback != wanted) {
                return Some(path);
            }
        }
    }
    for directory in directories {
        if let Some(found) = find_executable_below(&directory, wanted, fallback, depth + 1) {
            return Some(found);
        }
    }
    None
}

impl eframe::App for VicApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        theme::set_font_scale(self.settings.font_scale);
        let ctx = ui.ctx().clone();
        self.tick_downloads(&ctx);
        self.tick_cache(&ctx);
        self.tick_saves(&ctx);
        self.tick_local_task(&ctx);
        self.tick_local_cache_scan(&ctx);
        self.tick_update(&ctx);
        self.tick_catalog_refresh(&ctx);
        self.tick_integrity(&ctx);
        self.tick_game(&ctx);
        self.tick_firewall(&ctx);

        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, theme::bg());
        if let Some(splash) = &self.splash_texture {
            let splash_rect = fit_rect(full, splash.size_vec2());
            ui.painter().image(
                splash.id(),
                splash_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        if let Some(background) = &self.background_texture {
            let background_rect = cover_rect(full, background.size_vec2());
            ui.painter().image(
                background.id(),
                background_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let mask = self.settings.background_mask.clamp(0.0, 1.0);
        if mask < 1.0 {
            let alpha = ((1.0 - mask) * 255.0).round() as u8;
            ui.painter()
                .rect_filled(full, 0.0, theme::tint(theme::bg(), alpha));
        }

        let footer_rect = Rect::from_min_max(
            Pos2::new(full.left(), full.bottom() - theme::LAUNCH_H),
            full.max,
        );
        let body_rect = Rect::from_min_max(full.min, Pos2::new(full.right(), footer_rect.top()));
        let sidebar_rect = Rect::from_min_max(
            full.min,
            Pos2::new(full.left() + theme::SIDEBAR_W, body_rect.bottom()),
        );
        let detail_rect = Rect::from_min_max(
            Pos2::new(full.left() + theme::SIDEBAR_W, full.top()),
            Pos2::new(full.right(), body_rect.bottom()),
        );

        let mut sidebar_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(sidebar_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        self.sidebar(&mut sidebar_ui);

        let mut detail_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(detail_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        self.detail(&mut detail_ui, detail_rect);

        ui.painter().line_segment(
            [
                Pos2::new(sidebar_rect.right() + 0.5, full.top()),
                Pos2::new(sidebar_rect.right() + 0.5, body_rect.bottom()),
            ],
            Stroke::new(1.0, theme::border_soft()),
        );

        let mut footer_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(footer_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        self.footer(&mut footer_ui, footer_rect);

        self.chrome(ui, full);

        ui.painter().rect_stroke(
            full.shrink(0.5),
            CornerRadius::ZERO,
            Stroke::new(1.0, theme::border()),
            StrokeKind::Inside,
        );

        let settings_before = self.settings.clone();
        let settings_before_open = self.settings_open;
        settings::show(
            &ctx,
            &mut self.settings_open,
            &mut self.settings,
            &self.branches,
            update::CURRENT_VERSION,
            &mut self.settings_page,
        );
        if self.settings.game_dir != settings_before.game_dir {
            self.integrity = IntegrityState::Unchecked;
        }
        if self.settings.working_dir != settings_before.working_dir {
            self.integrity = IntegrityState::Unchecked;
            let packages = self.packages.clone();
            self.apply_catalogue(&packages);
        }
        if self.settings.show_all_versions != settings_before.show_all_versions {
            let packages = self.packages.clone();
            self.apply_catalogue(&packages);
        }
        if self.settings.background != settings_before.background {
            self.background_texture = load_background(&ctx, &self.settings.background);
        }
        if self.settings_open != settings_before_open || self.settings != settings_before {
            self.settings.save();
            if self.settings.font_scale != settings_before.font_scale {
                theme::set_font_scale(self.settings.font_scale);
                ctx.request_repaint();
            }
        }
        self.remove_modal(&ctx);
        self.launch_error_modal(&ctx);
        crate::announcement::show(&ctx, &mut self.announcement_open, &self.announcement_text);
    }
}

fn firewall_button(
    ui: &mut Ui,
    rect: Rect,
    enabled: bool,
    label: &str,
    tooltip: &str,
) -> egui::Response {
    let response = ui.interact(
        rect,
        Id::new("vic-firewall-repair"),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();
    let painter = ui.painter();
    let (fill, border, color) = if !enabled {
        (
            Color32::TRANSPARENT,
            theme::border_soft(),
            theme::text_faint(),
        )
    } else if hovered {
        (
            if pressed {
                theme::accent_pressed()
            } else {
                theme::accent()
            },
            theme::accent_hover(),
            Color32::WHITE,
        )
    } else {
        (
            theme::accent_dim(),
            theme::accent_line(),
            theme::accent_hover(),
        )
    };
    painter.rect_filled(rect, 5.0, fill);
    painter.rect_stroke(rect, 5.0, Stroke::new(1.0, border), StrokeKind::Inside);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        theme::strong(9.0),
        color,
    );
    if enabled && hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.on_hover_text(tooltip)
}

fn clip_footer_text(text: &str, max_chars: usize) -> String {
    let flattened = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flattened.chars().count() <= max_chars {
        return flattened;
    }
    let mut clipped: String = flattened
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect();
    clipped.push('…');
    clipped
}

fn quiet_button(ui: &mut Ui, rect: Rect, id: Id, label: &str) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        5.0,
        if hovered {
            theme::surface_hover()
        } else {
            theme::surface()
        },
    );
    painter.rect_stroke(
        rect,
        5.0,
        Stroke::new(
            1.0,
            if hovered {
                theme::border_strong()
            } else {
                theme::border()
            },
        ),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        theme::strong(9.0),
        if hovered {
            theme::text()
        } else {
            theme::text_soft()
        },
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn local_flavor_name(flavor: &str) -> &'static str {
    match flavor {
        "victory" => "Victory",
        "leonida" => "Leonida",
        "darner" => "Darner",
        _ => "Victory",
    }
}

fn local_flavor_color(flavor: &str) -> Color32 {
    match flavor {
        "victory" => theme::accent(),
        "leonida" => Color32::from_rgb(0x6A, 0xA8, 0xFF),
        "darner" => Color32::from_rgb(0xE0, 0xA4, 0x4C),
        _ => theme::text_muted(),
    }
}

fn format_cache_time(time: SystemTime) -> String {
    let local: chrono::DateTime<chrono::Local> = time.into();
    local.format("%Y-%m-%d %H:%M").to_string()
}

fn update_button_rect(rect: Rect) -> Rect {
    Rect::from_min_size(
        Pos2::new(rect.right() - 24.0 - 124.0, rect.top() + 34.0),
        Vec2::new(124.0, 28.0),
    )
}

struct TableColumns {
    name: f32,
    date: f32,
    size: f32,
    status: f32,
    action_center: f32,
    remove_center: f32,
}

impl TableColumns {
    fn new(rect: Rect) -> Self {
        let name = rect.left() + 14.0;
        Self {
            name,
            date: name + 138.0,
            size: name + 294.0,
            status: name + 384.0,
            remove_center: rect.right() - 14.0 - 29.0,
            action_center: rect.right() - 14.0 - 29.0 - 29.0 - 8.0 - 36.0,
        }
    }
}

fn paint_active_chip(painter: &egui::Painter, rect: Rect) {
    let font = theme::strong(9.5);
    let galley = painter.layout_no_wrap("已激活".to_owned(), font.clone(), theme::accent());
    let total = 13.0 + 5.0 + galley.size().x;
    let start = rect.center().x - total * 0.5;
    widgets::draw_check(
        painter,
        Pos2::new(start + 5.0, rect.center().y),
        theme::accent(),
    );
    painter.galley(
        Pos2::new(start + 15.0, rect.center().y - galley.size().y * 0.5),
        galley,
        theme::accent(),
    );
}

fn draw_check_item(ui: &mut Ui, pos: Pos2, label: &str, state: ChecklistIcon, time: f32) {
    let painter = ui.painter();
    let color = match state {
        ChecklistIcon::Ok => theme::success(),
        ChecklistIcon::Fail => theme::close_hover(),
        ChecklistIcon::Busy => theme::accent(),
    };
    let icon_center = Pos2::new(pos.x + 5.0, pos.y);
    match state {
        ChecklistIcon::Ok => widgets::draw_check(painter, icon_center, color),
        ChecklistIcon::Fail => {
            widgets::draw_fail_spark(painter, icon_center, color, time);
            widgets::draw_cross(painter, icon_center, color);
        }
        ChecklistIcon::Busy => widgets::draw_spinner(painter, icon_center, color, time),
    }
    painter.text(
        Pos2::new(pos.x + 14.0, pos.y),
        Align2::LEFT_CENTER,
        label,
        theme::regular(9.0),
        color,
    );
}

fn spaced_text(
    painter: &egui::Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: egui::FontId,
    color: Color32,
    spacing: f32,
) {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: font,
            color,
            extra_letter_spacing: spacing,
            ..Default::default()
        },
    );
    let galley = painter.layout_job(job);
    let rect = align.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, color);
}

fn tag_color(tag: &str) -> Color32 {
    match tag {
        "Win10" => Color32::from_rgb(91, 157, 255),
        "Win11" => Color32::from_rgb(56, 189, 248),
        "Linux" => Color32::from_rgb(167, 139, 250),
        "N卡" => Color32::from_rgb(118, 185, 0),
        "A卡" => Color32::from_rgb(242, 85, 95),
        "已归档" => Color32::from_rgb(180, 160, 90),
        "源不可用" => Color32::from_rgb(230, 140, 80),
        _ => Color32::from_rgb(148, 163, 184),
    }
}

fn draw_branch_tags(painter: &egui::Painter, origin: Pos2, max_x: f32, tags: &[String]) {
    let mut x = origin.x;
    for tag in tags {
        let color = tag_color(tag);
        let galley = painter.layout_no_wrap(tag.clone(), theme::strong(11.0), color);
        let width = galley.size().x + 14.0;
        if x + width > max_x {
            break;
        }
        let rect = Rect::from_min_size(Pos2::new(x, origin.y - 11.0), Vec2::new(width, 22.0));
        painter.rect(
            rect,
            11.0,
            theme::tint(color, 28),
            Stroke::new(1.0, theme::tint(color, 95)),
            StrokeKind::Inside,
        );
        painter.galley(
            Pos2::new(x + 7.0, origin.y - galley.size().y * 0.5),
            galley,
            color,
        );
        x += width + 6.0;
    }
}

fn spawn_victory_reader<R: Read + Send + 'static>(
    reader: R,
    stderr: bool,
    tx: Sender<VictoryOutput>,
) {
    let thread_name = if stderr {
        "vic-victory-stderr"
    } else {
        "vic-victory-stdout"
    };
    let _ = std::thread::Builder::new()
        .name(thread_name.to_owned())
        .spawn(move || {
            let mut reader = BufReader::new(reader);
            let mut raw = Vec::new();
            loop {
                raw.clear();
                match reader.read_until(b'\n', &mut raw) {
                    Ok(0) => break,
                    Ok(_) => {
                        let text = String::from_utf8_lossy(&raw);
                        let text = text.trim_end_matches(['\r', '\n']).trim_end();
                        if text.is_empty() {
                            continue;
                        }
                        let line = if text.chars().count() > 4000 {
                            format!("{}…", text.chars().take(4000).collect::<String>())
                        } else {
                            text.to_owned()
                        };
                        if tx.send(VictoryOutput { line, stderr }).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn victory_output_reader_splits_and_trims_lines() {
        let (tx, rx) = mpsc::channel();
        spawn_victory_reader(
            std::io::Cursor::new(b"first line\r\n\r\nsecond line\n".to_vec()),
            false,
            tx,
        );

        let first = rx.recv_timeout(Duration::from_secs(2)).expect("first line");
        assert_eq!(first.line, "first line");
        assert!(!first.stderr);
        let second = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("second line");
        assert_eq!(second.line, "second line");
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn custom_background_images_are_decoded() {
        let path = std::env::temp_dir().join(format!("vic-bg-test-{}.png", std::process::id()));
        image::save_buffer_with_format(
            &path,
            &[
                255, 96, 96, 255, 32, 32, 32, 255, 10, 100, 220, 255, 240, 240, 240, 255,
            ],
            2,
            2,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        let ctx = egui::Context::default();
        assert!(load_background(&ctx, &path.to_string_lossy()).is_some());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn oversized_backgrounds_are_downscaled() {
        let mut image = image::RgbaImage::new(8, 4);
        fit_background(&mut image, 4);
        assert_eq!(image.dimensions(), (4, 2));

        let mut untouched = image::RgbaImage::new(2, 2);
        fit_background(&mut untouched, 4);
        assert_eq!(untouched.dimensions(), (2, 2));
    }

    #[test]
    fn update_button_stays_inside_the_masthead() {
        let header = Rect::from_min_size(Pos2::ZERO, Vec2::new(350.0, 104.0));
        let button = update_button_rect(header);

        assert!(button.left() >= header.left());
        assert!(button.top() >= header.top());
        assert!(button.right() < header.right());
        assert!(button.bottom() < header.top() + 72.0);
        assert_eq!(button.width(), 124.0);
        assert_eq!(button.height(), 28.0);
    }

    #[test]
    fn launch_status_animates_and_then_reports_running() {
        assert_eq!(launch_status(Duration::ZERO), "正在启动.");
        assert_eq!(
            launch_status(Duration::from_millis(LAUNCH_DOTS_MS as u64)),
            "正在启动.."
        );
        assert_eq!(
            launch_status(Duration::from_millis((LAUNCH_DOTS_MS * 2) as u64)),
            "正在启动..."
        );
        assert_eq!(
            launch_status(Duration::from_millis((LAUNCH_DOTS_MS * 3) as u64)),
            "正在启动."
        );
        assert_eq!(
            launch_status(Duration::from_secs(LAUNCH_STARTUP_SECS)),
            "运行中"
        );
    }

    #[test]
    fn table_columns_are_ordered_and_fit_the_content() {
        let content = Rect::from_min_max(Pos2::new(388.0, 172.0), Pos2::new(1142.0, 680.0));
        let columns = TableColumns::new(content);

        assert!(columns.name < columns.date);
        assert!(columns.date < columns.size);
        assert!(columns.size < columns.status);
        assert!(columns.status < columns.action_center);
        assert!(columns.action_center < columns.remove_center);
        assert!(columns.remove_center < content.right());
        assert!(columns.action_center + 36.0 <= columns.remove_center - 29.0);
        assert!(columns.action_center - 36.0 > columns.status + 40.0);
    }
}
