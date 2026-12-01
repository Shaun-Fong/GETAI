//! The main Vic window: a custom title bar, branch rail, detail pages and a
//! persistent launch footer. Everything here is presentation-only for now.

use std::{
    path::PathBuf,
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
        Arc,
    },
    time::Duration,
};

use egui::{
    Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, TextFormat, Ui,
    UiBuilder, Vec2, ViewportCommand,
};

use crate::data::{ActiveBuild, Branch, Settings};
use crate::logs::{LogBook, LogLevel};
use crate::packages::{self, Package};
use crate::settings;
use crate::theme;
use crate::update::{self, Channel, CheckOutcome, CheckResult, Release};
use crate::widgets::{self, ActionVariant, WindowControl};

const BRANCH_ROW_H: f32 = 72.0;
const BUILD_ROW_H: f32 = 56.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Versions,
    Settings,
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

#[derive(Clone, Copy, Debug)]
enum TableAction {
    Download { branch: usize, build: usize },
    Cancel { branch: usize, build: usize },
    Activate { branch: usize, build: usize },
}

pub struct VicApp {
    branches: Vec<Branch>,
    selected: usize,
    tab: Tab,
    active: Option<ActiveBuild>,
    downloads: Vec<DownloadJob>,
    download_tx: Sender<DownloadMessage>,
    download_rx: Receiver<DownloadMessage>,
    update_state: UpdateState,
    update_rx: Option<Receiver<UpdateMessage>>,
    channel: Channel,
    settings_open: bool,
    settings_page: settings::Page,
    settings: Settings,
    game_path: String,
    announcement_open: bool,
    announcement_seen: bool,
    announcement_text: String,
    light_theme: bool,
    logs: LogBook,
}

impl VicApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        cc.egui_ctx.set_zoom_factor(theme::UI_SCALE);

        let channel = Channel::detect();
        let logs = LogBook::demo(update::CURRENT_VERSION, 0);
        let (download_tx, download_rx) = mpsc::channel();

        let mut app = Self {
            branches: Vec::new(),
            selected: 0,
            tab: Tab::Versions,
            active: None,
            downloads: Vec::new(),
            download_tx,
            download_rx,
            update_state: UpdateState::Idle,
            update_rx: None,
            channel,
            settings_open: false,
            settings_page: settings::Page::General,
            settings: Settings::default(),
            game_path: String::new(),
            announcement_open: false,
            announcement_seen: false,
            announcement_text: String::new(),
            light_theme: false,
            logs,
        };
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
                let result = package.download(&cancel, &mut |fraction| {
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
        let old = self.active;
        self.branches = crate::data::branches_from_packages(packages);
        if self.selected >= self.branches.len() {
            self.selected = 0;
        }
        if old
            .and_then(|active| active.resolve(&self.branches))
            .is_none()
        {
            self.active = None;
        }
        self.logs.push(
            LogLevel::Info,
            "CORE",
            format!("已加载 {} 个可用构建包", self.branches.len()),
        );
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

        self.update_state = UpdateState::Checking;
        self.logs
            .push(LogLevel::Info, "UPDATE", "正在检查启动器更新…");

        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        let ctx = ctx.clone();
        let channel = self.channel;
        let spawn = std::thread::Builder::new()
            .name("vic-update-check".to_owned())
            .spawn(move || {
                let _ = tx.send(UpdateMessage::Checked(update::check_latest(channel)));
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
                            channel,
                        } = result;
                        self.channel = channel;
                        self.apply_catalogue(&packages);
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
        painter.rect_filled(rect, 0.0, theme::bg());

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
            theme::strong(8.5),
            theme::text_muted(),
            1.15,
        );
        painter.text(
            Pos2::new(rect.right() - 24.0, heading_y),
            Align2::RIGHT_CENTER,
            format!("{} 个分支", self.branches.len()),
            theme::regular(8.5),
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

        let base = Pos2::new(rect.left() + 24.0, rect.top() + 31.0);
        let vic_rect = painter.text(
            base,
            Align2::LEFT_CENTER,
            "Vic",
            theme::strong(23.0),
            theme::text(),
        );
        let version_rect = painter.text(
            Pos2::new(vic_rect.right() + 8.0, base.y + 4.0),
            Align2::LEFT_CENTER,
            format!("v{}", update::CURRENT_VERSION),
            theme::regular(9.5),
            theme::text_faint(),
        );
        if self.channel.is_dev() {
            painter.text(
                Pos2::new(version_rect.right() + 6.0, base.y + 4.0),
                Align2::LEFT_CENTER,
                "DEV",
                theme::strong(7.5),
                theme::accent(),
            );
        }
        painter.text(
            Pos2::new(rect.left() + 24.0, rect.top() + 56.0),
            Align2::LEFT_CENTER,
            "By ShaunFong",
            theme::regular(10.0),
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
                theme::strong(8.5),
                color,
            );
        } else {
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(rect.left() + 24.0, rect.top() + 76.0),
                    Vec2::new(18.0, 2.0),
                ),
                1.0,
                theme::accent(),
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

                    let dot_center = Pos2::new(row_rect.left() + 29.0, row_rect.top() + 26.0);
                    if is_active {
                        ui.painter()
                            .circle_filled(dot_center, 5.5, theme::tint(branch.accent, 44));
                    }
                    ui.painter().circle_filled(dot_center, 2.7, branch.accent);

                    let pill_rect = Rect::from_min_size(
                        Pos2::new(row_rect.right() - 24.0 - 42.0, row_rect.top() + 17.0),
                        Vec2::new(42.0, 18.0),
                    );
                    let name_max_x = if is_active {
                        pill_rect.left() - 10.0
                    } else {
                        row_rect.right() - 24.0
                    };

                    let title_painter = ui.painter().with_clip_rect(Rect::from_min_max(
                        Pos2::new(row_rect.left() + 42.0, row_rect.top()),
                        Pos2::new(name_max_x, row_rect.bottom()),
                    ));
                    title_painter.text(
                        Pos2::new(row_rect.left() + 42.0, row_rect.top() + 26.0),
                        Align2::LEFT_CENTER,
                        format!("{}/{}", branch.owner, branch.name),
                        theme::strong(13.5),
                        if is_selected || hovered {
                            theme::text()
                        } else {
                            theme::text_soft()
                        },
                    );
                    ui.painter().text(
                        Pos2::new(row_rect.left() + 42.0, row_rect.top() + 47.0),
                        Align2::LEFT_CENTER,
                        format!("更新于 {} {}", branch.updated, branch.updated_time),
                        theme::regular(9.5),
                        theme::text_faint(),
                    );

                    if is_active {
                        widgets::pill(
                            ui.painter(),
                            pill_rect,
                            "使用中",
                            theme::accent(),
                            theme::accent_dim(),
                            theme::strong(8.0),
                        );
                    }

                    if hovered {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if response.clicked() {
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
        painter.rect_filled(rect, 0.0, theme::bg());

        if self.branches.is_empty() {
            painter.text(
                rect.center() - Vec2::new(0.0, 14.0),
                Align2::CENTER_CENTER,
                "暂无可用的 Victory 构建",
                theme::strong(15.0),
                theme::text_soft(),
            );
            painter.text(
                rect.center() + Vec2::new(0.0, 12.0),
                Align2::CENTER_CENTER,
                if matches!(self.update_state, UpdateState::Checking) {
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
        painter.text(
            Pos2::new(slash_rect.right() + 7.0, title_y),
            Align2::LEFT_CENTER,
            &branch.name,
            theme::strong(20.0),
            theme::text(),
        );

        painter.circle_filled(Pos2::new(x + 3.0, rect.top() + 70.0), 2.6, branch.accent);
        let downloaded = branch
            .builds
            .iter()
            .filter(|build| build.downloaded)
            .count();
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
        if widgets::tab(ui, settings_rect, "参数设置", self.tab == Tab::Settings).clicked() {
            tab_request = Some(Tab::Settings);
        }
        let logs_rect = Rect::from_min_size(
            Pos2::new(settings_rect.right() + 30.0, rect.top() + 126.0),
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
        painter.text(
            Pos2::new(rect.right(), rect.top() + 18.0),
            Align2::RIGHT_CENTER,
            "下载后即可激活",
            theme::regular(9.0),
            theme::text_faint(),
        );

        let header = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + 40.0),
            Pos2::new(rect.right(), rect.top() + 72.0),
        );
        painter.rect_filled(header, 0.0, theme::bg());
        painter.line_segment(
            [
                Pos2::new(header.left(), header.bottom() - 0.5),
                Pos2::new(header.right(), header.bottom() - 0.5),
            ],
            Stroke::new(1.0, theme::border_soft()),
        );

        let columns = TableColumns::new(rect);
        let header_color = theme::text_faint();
        let header_font = theme::regular(8.5);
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
                        theme::strong(13.0),
                        text_color,
                    );
                    ui.painter().text(
                        Pos2::new(columns.name, row_rect.top() + 39.0),
                        Align2::LEFT_CENTER,
                        format!("#{}", build.commit),
                        theme::mono(9.0),
                        theme::text_faint(),
                    );

                    ui.painter().text(
                        Pos2::new(columns.date, row_rect.top() + 21.0),
                        Align2::LEFT_CENTER,
                        &build.date,
                        theme::regular(10.5),
                        theme::text_secondary(),
                    );
                    ui.painter().text(
                        Pos2::new(columns.date, row_rect.top() + 38.0),
                        Align2::LEFT_CENTER,
                        &build.time,
                        theme::regular(9.0),
                        theme::text_faint(),
                    );

                    ui.painter().text(
                        Pos2::new(columns.size, row_rect.center().y),
                        Align2::LEFT_CENTER,
                        &build.size,
                        theme::mono(9.5),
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
                        theme::regular(9.5),
                        status.1,
                    );

                    let button_rect = Rect::from_center_size(
                        Pos2::new(columns.action_center, row_rect.center().y),
                        Vec2::new(82.0, 29.0),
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
                self.logs
                    .push(LogLevel::Success, "BUILD", format!("已激活：{label}"));
            }
            Some(TableAction::Download { branch, build }) => {
                self.start_download(&ui.ctx().clone(), branch, build);
            }
            Some(TableAction::Cancel { branch, build }) => {
                self.cancel_download(&ui.ctx().clone(), branch, build);
            }
            None => {}
        }
    }

    fn settings_tab(&mut self, ui: &mut Ui, rect: Rect) {
        if self.branches.is_empty() || rect.height() < 80.0 {
            return;
        }

        let painter = ui.painter().with_clip_rect(rect);
        painter.text(
            Pos2::new(rect.left(), rect.top() + 18.0),
            Align2::LEFT_CENTER,
            "启动参数",
            theme::strong(12.0),
            theme::text_soft(),
        );
        painter.text(
            Pos2::new(rect.right(), rect.top() + 18.0),
            Align2::RIGHT_CENTER,
            "参数会随启动命令传给 Victory",
            theme::regular(9.0),
            theme::text_faint(),
        );

        let selected = self.selected;
        let manifest = self.branches[selected].launch.manifest.clone();
        let mut values = self.branches[selected].launch.values.clone();
        let mut game_path = self.game_path.clone();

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
            .id_salt(("vic-launch-parameters", selected))
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                ui.set_width(body.width());
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 12.0);
                ui.add_space(4.0);

                ui.label(
                    egui::RichText::new("游戏程序")
                        .font(theme::strong(10.5))
                        .color(theme::text_soft()),
                );
                ui.add_sized(
                    Vec2::new(body.width().min(640.0), 30.0),
                    egui::TextEdit::singleline(&mut game_path)
                        .hint_text(format!("选择或输入 {}", manifest.game.file_name))
                        .font(theme::regular(10.5)),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "{} · 需要选择包含 {} 的游戏目录中的可执行文件",
                        manifest.game.label, manifest.game.file_name
                    ))
                    .font(theme::regular(8.5))
                    .color(theme::text_faint()),
                );

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);

                if manifest.parameters.is_empty() {
                    ui.label(
                        egui::RichText::new("此构建没有可调节的启动参数。")
                            .font(theme::regular(9.5))
                            .color(theme::text_muted()),
                    );
                }

                for parameter in &manifest.parameters {
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(250.0, 42.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.label(
                                    egui::RichText::new(&parameter.label)
                                        .font(theme::strong(10.0))
                                        .color(theme::text_soft()),
                                );
                                ui.label(
                                    egui::RichText::new(&parameter.help)
                                        .font(theme::regular(8.3))
                                        .color(theme::text_faint()),
                                );
                            },
                        );

                        ui.allocate_ui_with_layout(
                            Vec2::new(body.width() - 270.0, 42.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| match &parameter.control {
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
                                            .font(theme::regular(10.0))
                                            .color(theme::text()),
                                    )
                                    .width(230.0)
                                    .show_ui(ui, |ui| {
                                        for choice in choices {
                                            let selected_choice = choice.value == current;
                                            if ui
                                                .selectable_label(
                                                    selected_choice,
                                                    egui::RichText::new(&choice.label)
                                                        .font(theme::regular(10.0)),
                                                )
                                                .clicked()
                                            {
                                                values.insert(
                                                    parameter.id.clone(),
                                                    choice.value.clone(),
                                                );
                                            }
                                        }
                                    });
                                }
                                packages::ParamControl::Toggle { default } => {
                                    let mut on = values
                                        .get(&parameter.id)
                                        .map(|value| value == "true")
                                        .unwrap_or(*default);
                                    if ui.add(egui::Checkbox::new(&mut on, "启用")).changed() {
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
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut number)
                                                .range(*min..=*max)
                                                .speed(*step as f64),
                                        )
                                        .changed()
                                    {
                                        values.insert(parameter.id.clone(), number.to_string());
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
                                .font(theme::regular(8.5))
                                .color(theme::text_faint()),
                        );
                    }
                }
                ui.add_space(14.0);
            });

        self.branches[selected].launch.values = values;
        self.game_path = game_path;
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
        painter.rect_filled(header, 0.0, theme::bg());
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

    fn footer(&mut self, ui: &mut Ui, rect: Rect) {
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 0.0, theme::bg_footer());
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

        let clip = Rect::from_min_max(
            Pos2::new(rect.left() + 24.0, rect.top()),
            Pos2::new(launch_rect.left() - 28.0, rect.bottom()),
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
            let game = if self.game_path.trim().is_empty() {
                format!("<{}>", branch.launch.manifest.game.file_name)
            } else {
                self.game_path.trim().to_owned()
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

        let launch_enabled = self.active.is_some();
        let launch = widgets::launch_button(ui, launch_rect, launch_enabled);
        if launch.clicked() {
            self.launch_active(&ui.ctx().clone());
        }
    }

    fn launch_active(&mut self, ctx: &egui::Context) {
        let Some(active) = self.active else {
            return;
        };
        let Some((branch, build)) = active.resolve(&self.branches) else {
            self.logs
                .push(LogLevel::Error, "LAUNCH", "激活的构建已不存在");
            return;
        };

        let game = self.game_path.trim();
        if game.is_empty() {
            self.logs.push(
                LogLevel::Warn,
                "LAUNCH",
                format!(
                    "请先在“参数设置”中选择游戏程序 {}",
                    branch.launch.manifest.game.file_name
                ),
            );
            self.tab = Tab::Settings;
            ctx.request_repaint();
            return;
        }
        let game_path = PathBuf::from(game);
        if !game_path.is_file() {
            self.logs.push(
                LogLevel::Error,
                "LAUNCH",
                format!("游戏程序不存在：{}", game_path.display()),
            );
            self.tab = Tab::Settings;
            return;
        }

        let package = build.package.clone();
        let values = branch.launch.values.clone();
        let (executable, args) = match packages::launch(&package, &game_path, &values) {
            Ok(launch) => launch,
            Err(error) => {
                self.logs
                    .push(LogLevel::Error, "LAUNCH", format!("启动失败：{error}"));
                return;
            }
        };

        let mut command = Command::new(&executable);
        command.args(&args);
        if let Some(directory) = executable.parent() {
            command.current_dir(directory);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }

        match command.spawn() {
            Ok(child) => {
                self.logs.push(
                    LogLevel::Success,
                    "LAUNCH",
                    format!(
                        "已启动 {}/{} {} · PID {}",
                        branch.owner,
                        branch.name,
                        build.version,
                        child.id()
                    ),
                );
            }
            Err(error) => {
                self.logs.push(
                    LogLevel::Error,
                    "LAUNCH",
                    format!("无法启动 Victory：{error}"),
                );
            }
        }
    }
}

impl eframe::App for VicApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.tick_downloads(&ctx);
        self.tick_update(&ctx);

        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, theme::bg());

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

        settings::show(
            &ctx,
            &mut self.settings_open,
            &mut self.settings,
            &self.branches,
            update::CURRENT_VERSION,
            &mut self.settings_page,
        );
        crate::announcement::show(&ctx, &mut self.announcement_open, &self.announcement_text);
    }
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
}

impl TableColumns {
    fn new(rect: Rect) -> Self {
        let name = rect.left() + 14.0;
        Self {
            name,
            date: name + 138.0,
            size: name + 294.0,
            status: name + 384.0,
            action_center: rect.right() - 14.0 - 41.0,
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn table_columns_are_ordered_and_fit_the_content() {
        let content = Rect::from_min_max(Pos2::new(388.0, 172.0), Pos2::new(1142.0, 680.0));
        let columns = TableColumns::new(content);

        assert!(columns.name < columns.date);
        assert!(columns.date < columns.size);
        assert!(columns.size < columns.status);
        assert!(columns.status < columns.action_center);
        assert!(columns.action_center < content.right());
        assert!(columns.action_center - 41.0 > columns.status + 40.0);
    }
}
