//! The launcher's own preferences window. It intentionally uses the same
//! custom-chrome treatment as the main window.

use std::path::Path;

use egui::{
    Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, TextFormat, Ui, Vec2,
    ViewportClass, ViewportCommand, ViewportId,
};

use crate::data::{Branch, Settings};
use crate::theme;
use crate::widgets::{self, WindowControl};

const WINDOW_W: f32 = 620.0;
const WINDOW_H: f32 = 700.0;
const TITLE_H: f32 = 72.0;
const NAV_W: f32 = 154.0;
const FOOTER_H: f32 = 72.0;
const NAV_ITEM_H: f32 = 42.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Appearance,
    Game,
    About,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Self::General => "基本设置",
            Self::Appearance => "外观",
            Self::Game => "游戏设置",
            Self::About => "关于",
        }
    }
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    settings: &mut Settings,
    branches: &[Branch],
    app_version: &str,
    page: &mut Page,
) {
    if !*open {
        return;
    }

    let viewport_id = ViewportId::from_hash_of("vic-settings-window");
    let position_key = Id::new("vic-settings-initial-position");
    let initial = ctx.data(|data| data.get_temp::<bool>(position_key).is_none());

    let mut builder = egui::ViewportBuilder::default()
        .with_title("Vic 设置")
        .with_inner_size([WINDOW_W, WINDOW_H])
        .with_min_inner_size([WINDOW_W, WINDOW_H])
        .with_decorations(false)
        .with_resizable(false)
        .with_icon(crate::icon::app_icon());

    if initial {
        let parent = ctx
            .input(|input| input.viewport().outer_rect)
            .unwrap_or_else(|| ctx.content_rect());
        let size = Vec2::new(WINDOW_W, WINDOW_H);
        builder = builder.with_position(parent.center() - size * 0.5);
        ctx.data_mut(|data| data.insert_temp(position_key, true));
    }

    let mut explicit_close = false;
    let mut close_requested = false;

    ctx.show_viewport_immediate(viewport_id, builder, |ui, class| {
        if ui.input(|input| input.viewport().close_requested()) {
            close_requested = true;
        }
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            explicit_close = true;
        }

        let result = draw(
            ui,
            settings,
            branches,
            viewport_id,
            class,
            app_version,
            page,
        );
        if result {
            explicit_close = true;
        }
    });

    if explicit_close {
        *open = false;
        ctx.data_mut(|data| data.remove_temp::<bool>(position_key));
        if class_supports_windows(ctx) {
            ctx.send_viewport_cmd_to(viewport_id, ViewportCommand::Close);
        }
    } else if close_requested {
        *open = false;
        ctx.data_mut(|data| data.remove_temp::<bool>(position_key));
    }
}

fn class_supports_windows(ctx: &egui::Context) -> bool {
    !ctx.embed_viewports()
}

fn draw(
    ui: &mut Ui,
    settings: &mut Settings,
    branches: &[Branch],
    viewport_id: ViewportId,
    class: ViewportClass,
    app_version: &str,
    page: &mut Page,
) -> bool {
    let full = ui.max_rect();
    let painter = ui.painter().with_clip_rect(full);
    painter.rect_filled(full, 0.0, theme::bg());

    // A frameless titlebar with the same quiet chrome as the main window.
    let drag_rect = Rect::from_min_max(
        full.min,
        Pos2::new(full.right() - 110.0, full.top() + TITLE_H),
    );
    let drag = ui.interact(
        drag_rect,
        Id::new("vic-settings-drag"),
        Sense::click_and_drag(),
    );
    if drag.drag_started() && class != ViewportClass::EmbeddedWindow {
        ui.ctx()
            .send_viewport_cmd_to(viewport_id, ViewportCommand::StartDrag);
    }

    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(full.left() + 24.0, full.top() + 20.0),
            Vec2::new(2.0, 18.0),
        ),
        1.0,
        theme::accent(),
    );
    painter.text(
        Pos2::new(full.left() + 36.0, full.top() + 29.0),
        Align2::LEFT_CENTER,
        "设置",
        theme::strong(16.0),
        theme::text(),
    );
    spaced_text(
        &painter,
        Pos2::new(full.left() + 36.0, full.top() + 48.0),
        Align2::LEFT_CENTER,
        "VIC 启动器偏好",
        theme::strong(7.5),
        theme::text_faint(),
        1.0,
    );

    let close_rect = Rect::from_min_size(
        Pos2::new(full.right() - 24.0 - 32.0, full.top() + 20.0),
        Vec2::new(32.0, 30.0),
    );
    if widgets::window_control(
        ui,
        close_rect,
        Id::new("vic-settings-close"),
        WindowControl::Close,
        "关闭",
    )
    .clicked()
    {
        return true;
    }

    painter.line_segment(
        [
            Pos2::new(full.left(), full.top() + TITLE_H),
            Pos2::new(full.right(), full.top() + TITLE_H),
        ],
        Stroke::new(1.0, theme::border_soft()),
    );

    let footer_top = full.bottom() - FOOTER_H;
    let body_rect = Rect::from_min_max(
        Pos2::new(full.left(), full.top() + TITLE_H + 1.0),
        Pos2::new(full.right(), footer_top),
    );
    let nav_rect = Rect::from_min_max(
        body_rect.min,
        Pos2::new(full.left() + NAV_W, body_rect.bottom()),
    );
    let content_rect = Rect::from_min_max(
        Pos2::new(nav_rect.right() + 26.0, body_rect.top()),
        Pos2::new(full.right() - 30.0, body_rect.bottom()),
    );

    painter.line_segment(
        [
            Pos2::new(nav_rect.right() + 0.5, body_rect.top()),
            Pos2::new(nav_rect.right() + 0.5, body_rect.bottom()),
        ],
        Stroke::new(1.0, theme::border_soft()),
    );

    draw_navigation(ui, &painter, nav_rect, page);

    match *page {
        Page::General => draw_general(ui, &painter, content_rect, settings),
        Page::Appearance => draw_appearance(ui, &painter, content_rect, settings),
        Page::Game => draw_game(ui, &painter, content_rect, settings, branches),
        Page::About => draw_about(&painter, content_rect, app_version),
    }

    if draw_footer(ui, &painter, full, footer_top, branches, settings) {
        return true;
    }

    painter.rect_stroke(
        full.shrink(0.5),
        CornerRadius::ZERO,
        Stroke::new(1.0, theme::border()),
        StrokeKind::Inside,
    );
    false
}

fn draw_navigation(ui: &mut Ui, painter: &egui::Painter, nav_rect: Rect, page: &mut Page) {
    let items = [Page::General, Page::Appearance, Page::Game, Page::About];
    let left = nav_rect.left() + 16.0;
    let width = nav_rect.width() - 32.0;
    let mut top = nav_rect.top() + 22.0;

    spaced_text(
        painter,
        Pos2::new(left, top - 14.0),
        Align2::LEFT_CENTER,
        "偏好设置",
        theme::strong(7.0),
        theme::text_faint(),
        1.0,
    );

    for item in items {
        let rect = Rect::from_min_size(Pos2::new(left, top), Vec2::new(width, NAV_ITEM_H));
        let response = ui.interact(
            rect,
            Id::new(("vic-settings-tab", item.label())),
            Sense::click(),
        );
        let selected = *page == item;
        let hovered = response.hovered();

        if selected {
            painter.rect_filled(rect, 6.0, theme::surface_selected());
            painter.rect_filled(
                Rect::from_min_size(
                    Pos2::new(rect.left(), rect.center().y - 9.0),
                    Vec2::new(2.0, 18.0),
                ),
                1.0,
                theme::accent(),
            );
        } else if hovered {
            painter.rect_filled(rect, 6.0, theme::surface_hover());
        }

        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let color = if selected {
            theme::text()
        } else {
            theme::text_secondary()
        };
        let icon_center = Pos2::new(rect.left() + 16.0, rect.center().y);
        draw_nav_icon(
            painter,
            icon_center,
            item,
            if selected {
                theme::accent()
            } else {
                theme::text_muted()
            },
        );
        painter.text(
            Pos2::new(rect.left() + 32.0, rect.center().y),
            Align2::LEFT_CENTER,
            item.label(),
            if selected {
                theme::strong(10.5)
            } else {
                theme::regular(10.5)
            },
            color,
        );

        if response.clicked() {
            *page = item;
        }
        top += NAV_ITEM_H + 4.0;
    }
}

fn draw_nav_icon(painter: &egui::Painter, center: Pos2, page: Page, color: Color32) {
    match page {
        Page::General => {
            for (i, knob) in [-3.5_f32, 1.0, 4.0].iter().enumerate() {
                let y = center.y + (*knob);
                painter.line_segment(
                    [Pos2::new(center.x - 5.5, y), Pos2::new(center.x + 5.5, y)],
                    Stroke::new(1.0, color),
                );
                let knob_x = center.x + [-3.0_f32, 2.0, -1.0][i];
                painter.circle_filled(Pos2::new(knob_x, y), 1.5, color);
            }
        }
        Page::Appearance => {
            let rect = Rect::from_center_size(center, Vec2::new(13.0, 11.0));
            painter.rect_stroke(rect, 2.0, Stroke::new(1.0, color), StrokeKind::Inside);
            painter.circle_filled(Pos2::new(center.x - 3.0, center.y - 2.5), 1.2, color);
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 2.0, rect.bottom() - 2.0),
                    Pos2::new(center.x - 0.5, center.y - 0.5),
                ],
                Stroke::new(1.0, color),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - 0.5, center.y - 0.5),
                    Pos2::new(rect.right() - 2.0, rect.bottom() - 2.0),
                ],
                Stroke::new(1.0, color),
            );
        }
        Page::Game => {
            let rect = Rect::from_center_size(center, Vec2::new(12.0, 9.0));
            painter.rect_stroke(rect, 2.0, Stroke::new(1.0, color), StrokeKind::Inside);
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 3.0, rect.top() + 3.0),
                    Pos2::new(rect.right() - 3.0, rect.top() + 3.0),
                ],
                Stroke::new(1.0, color),
            );
            painter.circle_filled(Pos2::new(center.x - 2.5, center.y + 1.0), 0.9, color);
            painter.circle_filled(Pos2::new(center.x + 2.5, center.y + 1.0), 0.9, color);
        }
        Page::About => {
            painter.circle_stroke(center, 6.0, Stroke::new(1.0, color));
            painter.circle_filled(Pos2::new(center.x, center.y - 2.8), 0.85, color);
            painter.line_segment(
                [
                    Pos2::new(center.x, center.y - 0.6),
                    Pos2::new(center.x, center.y + 3.0),
                ],
                Stroke::new(1.2, color),
            );
        }
    }
}

fn font_scale_row(ui: &mut Ui, painter: &egui::Painter, rect: Rect, settings: &mut Settings) {
    let left = rect.left();
    painter.text(
        Pos2::new(left, rect.top() + 18.0),
        Align2::LEFT_CENTER,
        "\u{5b57}\u{4f53}\u{5927}\u{5c0f}",
        theme::strong(10.5),
        theme::text_soft(),
    );
    painter.text(
        Pos2::new(left, rect.top() + 39.0),
        Align2::LEFT_CENTER,
        "\u{8c03}\u{6574}\u{542f}\u{52a8}\u{5668}\u{5168}\u{90e8}\u{6587}\u{5b57}\u{7684}\u{5927}\u{5c0f}",
        theme::regular(8.5),
        theme::text_faint(),
    );

    let center_y = rect.center().y;
    let plus = Rect::from_center_size(
        Pos2::new(rect.right() - 14.0, center_y),
        Vec2::new(28.0, 28.0),
    );
    let minus = Rect::from_center_size(
        Pos2::new(rect.right() - 14.0 - 28.0 - 6.0 - 66.0 - 6.0, center_y),
        Vec2::new(28.0, 28.0),
    );
    let percent = Rect::from_min_max(
        Pos2::new(minus.right() + 6.0, center_y - 14.0),
        Pos2::new(plus.left() - 6.0, center_y + 14.0),
    );

    for (button_rect, label) in [(minus, "\u{2212}"), (plus, "+")] {
        let response = ui.interact(
            button_rect,
            Id::new(("vic-font-button", label)),
            Sense::click(),
        );
        let fill = if response.is_pointer_button_down_on() {
            theme::surface_selected()
        } else if response.hovered() {
            theme::surface_hover()
        } else {
            theme::surface()
        };
        painter.rect_filled(button_rect, 6.0, fill);
        painter.rect_stroke(
            button_rect,
            6.0,
            Stroke::new(1.0, theme::border_soft()),
            StrokeKind::Inside,
        );
        painter.text(
            button_rect.center(),
            Align2::CENTER_CENTER,
            label,
            theme::strong(15.0),
            theme::text_secondary(),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            let step = if label == "+" { 0.05 } else { -0.05 };
            settings.font_scale = (settings.font_scale + step).clamp(0.85, 1.35);
            theme::set_font_scale(settings.font_scale);
            ui.ctx().request_repaint();
        }
    }

    painter.rect_filled(percent, 6.0, theme::surface());
    painter.text(
        percent.center(),
        Align2::CENTER_CENTER,
        format!("{:.0}%", settings.font_scale * 100.0),
        theme::strong(11.5),
        theme::text(),
    );
}

fn draw_general(ui: &mut Ui, painter: &egui::Painter, content_rect: Rect, settings: &mut Settings) {
    let left = content_rect.left();
    let right = content_rect.right();
    let section_y = content_rect.top() + 25.0;
    spaced_text(
        painter,
        Pos2::new(left, section_y),
        Align2::LEFT_CENTER,
        "常规",
        theme::strong(8.5),
        theme::text_muted(),
        1.1,
    );
    painter.text(
        Pos2::new(right, section_y),
        Align2::RIGHT_CENTER,
        "设置仅保存在本机",
        theme::regular(8.5),
        theme::text_faint(),
    );

    let font_row = Rect::from_min_max(
        Pos2::new(left, content_rect.top() + 44.0),
        Pos2::new(right, content_rect.top() + 104.0),
    );
    font_scale_row(ui, painter, font_row, settings);

    let mut rows = [
        (
            "自动检查更新",
            "启动时检查 Victory 分支是否有新的构建",
            &mut settings.check_updates,
        ),
        (
            "下载后自动激活",
            "构建下载完成后立即设为当前使用的版本",
            &mut settings.auto_activate,
        ),
        (
            "关闭时最小化到托盘",
            "点击关闭按钮时隐藏窗口，而不是退出 Vic",
            &mut settings.minimize_to_tray,
        ),
        (
            "显示详细日志",
            "记录下载与校验的每一步",
            &mut settings.verbose_logs,
        ),
        (
            "显示所有版本",
            "关闭时只显示已审核的构建，开启后列出全部版本",
            &mut settings.show_all_versions,
        ),
        (
            "关闭防火墙检测",
            "开启后跳过启动前的防火墙检查与阻止规则添加",
            &mut settings.disable_firewall_check,
        ),
    ];

    let row_top = content_rect.top() + 112.0;
    let row_h = 58.0;
    let row_count = rows.len();
    for (slot, (title, description, value)) in rows.iter_mut().enumerate() {
        let row = Rect::from_min_max(
            Pos2::new(left, row_top + slot as f32 * row_h),
            Pos2::new(right, row_top + slot as f32 * row_h + row_h),
        );
        setting_row(ui, row, title, description, *value, slot);
        if slot < row_count - 1 {
            painter.line_segment(
                [
                    Pos2::new(row.left() + 12.0, row.bottom() - 0.5),
                    Pos2::new(row.right() - 12.0, row.bottom() - 0.5),
                ],
                Stroke::new(1.0, theme::tint(theme::border_soft(), 155)),
            );
        }
    }

    let workdir_row = Rect::from_min_max(
        Pos2::new(left, row_top + row_count as f32 * row_h + 4.0),
        Pos2::new(right, row_top + row_count as f32 * row_h + 62.0),
    );
    path_setting_row(
        ui,
        painter,
        workdir_row,
        "工作目录",
        "构建包会下载到这里，默认 C:\\Vic",
        &mut settings.working_dir,
        "vic-workdir",
        "选择工作目录",
        54.0,
    );

    let note_y = workdir_row.bottom() + 22.0;
    painter.circle_filled(Pos2::new(left + 2.5, note_y), 2.0, theme::text_faint());
    painter.text(
        Pos2::new(left + 11.0, note_y),
        Align2::LEFT_CENTER,
        "启动参数在对应分支的“参数设置”分页中管理。",
        theme::regular(8.5),
        theme::text_faint(),
    );
}

fn draw_appearance(
    ui: &mut Ui,
    painter: &egui::Painter,
    content_rect: Rect,
    settings: &mut Settings,
) {
    let left = content_rect.left();
    let right = content_rect.right();
    let section_y = content_rect.top() + 25.0;
    spaced_text(
        painter,
        Pos2::new(left, section_y),
        Align2::LEFT_CENTER,
        "外观",
        theme::strong(8.5),
        theme::text_muted(),
        1.1,
    );
    painter.text(
        Pos2::new(right, section_y),
        Align2::RIGHT_CENTER,
        "调整立即生效",
        theme::regular(8.5),
        theme::text_faint(),
    );

    let background_row = Rect::from_min_max(
        Pos2::new(left, content_rect.top() + 44.0),
        Pos2::new(right, content_rect.top() + 104.0),
    );
    background_setting_row(
        ui,
        painter,
        background_row,
        "自定义背景",
        "留空使用内置 xbs_splash.png 背景",
        &mut settings.background,
    );

    let opacity_top = content_rect.top() + 128.0;
    painter.text(
        Pos2::new(left, opacity_top + 18.0),
        Align2::LEFT_CENTER,
        "单色遮罩透明度",
        theme::strong(10.5),
        theme::text_soft(),
    );
    painter.text(
        Pos2::new(left, opacity_top + 40.0),
        Align2::LEFT_CENTER,
        "数值越高背景图越清晰，100% 完全移除单色遮罩",
        theme::regular(8.5),
        theme::text_faint(),
    );
    let slider_rect = Rect::from_min_max(
        Pos2::new(left, opacity_top + 62.0),
        Pos2::new(right, opacity_top + 98.0),
    );
    opacity_slider(ui, painter, slider_rect, &mut settings.background_mask);

    let note_y = content_rect.top() + 250.0;
    painter.circle_filled(Pos2::new(left + 2.5, note_y), 2.0, theme::text_faint());
    painter.text(
        Pos2::new(left + 11.0, note_y),
        Align2::LEFT_CENTER,
        "背景图片只保存在本机，不会上传或随包分发。",
        theme::regular(8.5),
        theme::text_faint(),
    );
}

fn opacity_slider(ui: &mut Ui, painter: &egui::Painter, rect: Rect, value: &mut f32) {
    let value_rect = Rect::from_min_size(
        Pos2::new(rect.right() - 52.0, rect.center().y - 14.0),
        Vec2::new(52.0, 28.0),
    );
    let track = Rect::from_min_max(
        Pos2::new(rect.left(), rect.center().y - 2.0),
        Pos2::new(value_rect.left() - 16.0, rect.center().y + 2.0),
    );
    let response = ui.interact(
        Rect::from_min_max(
            Pos2::new(track.left(), track.center().y - 12.0),
            Pos2::new(track.right(), track.center().y + 12.0),
        ),
        Id::new("vic-background-opacity"),
        Sense::click_and_drag(),
    );
    if response.clicked() || response.dragged() {
        if let Some(pointer) = response.interact_pointer_pos() {
            *value = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
        }
    }
    let value = value.clamp(0.0, 1.0);
    let knob_x = track.left() + track.width() * value;
    painter.rect_filled(track, 2.0, theme::control());
    painter.rect_filled(
        Rect::from_min_max(track.min, Pos2::new(knob_x, track.max.y)),
        2.0,
        theme::accent(),
    );
    painter.circle_filled(Pos2::new(knob_x, track.center().y), 6.5, theme::bg());
    painter.circle_filled(Pos2::new(knob_x, track.center().y), 5.0, theme::accent());
    painter.rect_filled(value_rect, 6.0, theme::surface());
    painter.text(
        value_rect.center(),
        Align2::CENTER_CENTER,
        format!("{:.0}%", value * 100.0),
        theme::strong(11.0),
        theme::text(),
    );
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

fn draw_game(
    ui: &mut Ui,
    painter: &egui::Painter,
    content_rect: Rect,
    settings: &mut Settings,
    branches: &[Branch],
) {
    let left = content_rect.left();
    let right = content_rect.right();
    let section_y = content_rect.top() + 25.0;
    spaced_text(
        painter,
        Pos2::new(left, section_y),
        Align2::LEFT_CENTER,
        "游戏目录",
        theme::strong(8.5),
        theme::text_muted(),
        1.1,
    );
    painter.text(
        Pos2::new(right, section_y),
        Align2::RIGHT_CENTER,
        "只读检测，不会修改游戏文件",
        theme::regular(8.5),
        theme::text_faint(),
    );

    let game_file = branches
        .iter()
        .find_map(|branch| {
            let name = branch.launch.manifest.game.file_name.trim();
            (!name.is_empty()).then(|| name.to_owned())
        })
        .unwrap_or_else(|| "game_scarlett_master.exe".to_owned());

    painter.text(
        Pos2::new(left, content_rect.top() + 56.0),
        Align2::LEFT_CENTER,
        "GTA VI 游戏文件夹",
        theme::strong(11.5),
        theme::text_soft(),
    );
    painter.text(
        Pos2::new(left, content_rect.top() + 76.0),
        Align2::LEFT_CENTER,
        format!("必须包含 {game_file}；Vic 不会读取或上传游戏内容。"),
        theme::regular(8.7),
        theme::text_faint(),
    );

    let field_top = content_rect.top() + 96.0;
    let browse_w = 64.0;
    let field_rect = Rect::from_min_size(
        Pos2::new(left, field_top),
        Vec2::new(right - left - browse_w - 10.0, 32.0),
    );
    let browse_rect = Rect::from_min_size(
        Pos2::new(field_rect.right() + 10.0, field_top),
        Vec2::new(browse_w, 32.0),
    );
    let mut field_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(field_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    field_ui.add_sized(
        field_rect.size(),
        egui::TextEdit::singleline(&mut settings.game_dir)
            .id_salt("vic-game-dir-field")
            .hint_text("选择或粘贴游戏文件夹路径")
            .font(theme::regular(10.0)),
    );
    if ghost_button(ui, browse_rect, "浏览", "vic-game-dir-browse").clicked() {
        if let Some(path) = pick_folder(&settings.game_dir) {
            settings.game_dir = path;
        }
    }

    let status_y = field_top + 58.0;
    if settings.game_dir.trim().is_empty() {
        painter.circle_filled(Pos2::new(left + 3.0, status_y), 2.2, theme::text_faint());
        painter.text(
            Pos2::new(left + 12.0, status_y),
            Align2::LEFT_CENTER,
            "尚未设置游戏目录，启动功能将保持禁用",
            theme::regular(9.0),
            theme::text_muted(),
        );
    } else {
        let root = Path::new(settings.game_dir.trim());
        let found = root.join(&game_file).is_file();
        let color = if found {
            theme::success()
        } else {
            theme::close_hover()
        };
        painter.circle_filled(Pos2::new(left + 3.0, status_y), 2.2, color);
        painter.text(
            Pos2::new(left + 12.0, status_y),
            Align2::LEFT_CENTER,
            if found {
                format!("已找到 {game_file}")
            } else if root.is_dir() {
                format!("目录中没有找到 {game_file}")
            } else {
                "游戏目录不存在".to_owned()
            },
            theme::regular(9.0),
            color,
        );
    }

    let card = Rect::from_min_max(
        Pos2::new(left, content_rect.top() + 196.0),
        Pos2::new(right, content_rect.top() + 294.0),
    );
    painter.rect_filled(card, 8.0, theme::surface());
    painter.rect_stroke(
        card,
        8.0,
        Stroke::new(1.0, theme::border_soft()),
        StrokeKind::Inside,
    );
    painter.text(
        Pos2::new(card.left() + 16.0, card.top() + 28.0),
        Align2::LEFT_CENTER,
        "完整性检测",
        theme::strong(10.5),
        theme::text_soft(),
    );
    painter.text(
        Pos2::new(card.left() + 16.0, card.top() + 50.0),
        Align2::LEFT_CENTER,
        "在主界面的“游戏完整性检测”分页中运行校验。",
        theme::regular(8.7),
        theme::text_muted(),
    );
    painter.text(
        Pos2::new(card.left() + 16.0, card.top() + 68.0),
        Align2::LEFT_CENTER,
        "关键文件全部匹配后，启动按钮才会解锁。",
        theme::regular(8.7),
        theme::text_faint(),
    );
}

fn path_setting_row(
    ui: &mut Ui,
    painter: &egui::Painter,
    rect: Rect,
    title: &str,
    description: &str,
    value: &mut String,
    id: &str,
    browse_label: &str,
    button_w: f32,
) {
    let field_w = 188.0;
    let field_rect = Rect::from_min_size(
        Pos2::new(
            rect.right() - button_w - 10.0 - field_w,
            rect.center().y - 14.0,
        ),
        Vec2::new(field_w, 28.0),
    );
    let browse_rect = Rect::from_min_size(
        Pos2::new(rect.right() - button_w, rect.center().y - 14.0),
        Vec2::new(button_w, 28.0),
    );

    painter.text(
        Pos2::new(rect.left() + 12.0, rect.top() + 22.0),
        Align2::LEFT_CENTER,
        title,
        theme::strong(10.5),
        theme::text_soft(),
    );
    painter.text(
        Pos2::new(rect.left() + 12.0, rect.top() + 41.0),
        Align2::LEFT_CENTER,
        description,
        theme::regular(8.3),
        theme::text_faint(),
    );

    let mut field_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(field_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    field_ui.add_sized(
        field_rect.size(),
        egui::TextEdit::singleline(value)
            .id_salt(id)
            .hint_text("路径")
            .font(theme::regular(9.2)),
    );
    if ghost_button(ui, browse_rect, browse_label, &format!("{id}-browse")).clicked() {
        if let Some(path) = pick_folder(value) {
            *value = path;
        }
    }
}

fn background_setting_row(
    ui: &mut Ui,
    painter: &egui::Painter,
    rect: Rect,
    title: &str,
    description: &str,
    value: &mut String,
) {
    let button_w = 54.0;
    let field_w = 188.0;
    let field_rect = Rect::from_min_size(
        Pos2::new(
            rect.right() - button_w - 10.0 - field_w,
            rect.center().y - 14.0,
        ),
        Vec2::new(field_w, 28.0),
    );
    let browse_rect = Rect::from_min_size(
        Pos2::new(rect.right() - button_w, rect.center().y - 14.0),
        Vec2::new(button_w, 28.0),
    );
    painter.text(
        Pos2::new(rect.left() + 12.0, rect.top() + 22.0),
        Align2::LEFT_CENTER,
        title,
        theme::strong(10.5),
        theme::text_soft(),
    );
    painter.text(
        Pos2::new(rect.left() + 12.0, rect.top() + 41.0),
        Align2::LEFT_CENTER,
        description,
        theme::regular(8.3),
        theme::text_faint(),
    );
    let mut field_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(field_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    field_ui.add_sized(
        field_rect.size(),
        egui::TextEdit::singleline(value)
            .id_salt("vic-background-field")
            .hint_text("图片路径")
            .font(theme::regular(9.2)),
    );
    if ghost_button(ui, browse_rect, "浏览", "vic-background-browse").clicked() {
        let mut dialog = rfd::FileDialog::new().add_filter("图片", &["png", "jpg", "jpeg", "webp"]);
        if !value.trim().is_empty() {
            if let Some(parent) = Path::new(value.trim()).parent() {
                if parent.is_dir() {
                    dialog = dialog.set_directory(parent);
                }
            }
        }
        if let Some(path) = dialog.pick_file() {
            *value = path.to_string_lossy().into_owned();
        }
    }
}

fn pick_folder(current: &str) -> Option<String> {
    let mut dialog = rfd::FileDialog::new();
    if !current.trim().is_empty() {
        let path = Path::new(current.trim());
        if path.is_dir() {
            dialog = dialog.set_directory(path);
        }
    }
    dialog
        .pick_folder()
        .map(|path| path.to_string_lossy().into_owned())
}

fn draw_about(painter: &egui::Painter, content_rect: Rect, app_version: &str) {
    let center = content_rect.center();
    let version = app_version
        .trim_start_matches('v')
        .split_once("-dev.")
        .map(|(version, _)| version)
        .unwrap_or_else(|| app_version.trim_start_matches('v'));
    painter.text(
        Pos2::new(center.x, center.y - 20.0),
        Align2::CENTER_CENTER,
        format!("Vic v{version}"),
        theme::strong(16.5),
        theme::text(),
    );
    painter.text(
        Pos2::new(center.x, center.y + 4.0),
        Align2::CENTER_CENTER,
        "By ShaunFong",
        theme::regular(10.5),
        theme::text_muted(),
    );
    painter.text(
        Pos2::new(center.x, center.y + 34.0),
        Align2::CENTER_CENTER,
        "免费使用，请勿上当受骗 [交流群1128068673]",
        theme::regular(10.5),
        theme::text_secondary(),
    );
}

fn draw_footer(
    ui: &mut Ui,
    painter: &egui::Painter,
    full: Rect,
    footer_top: f32,
    branches: &[Branch],
    settings: &mut Settings,
) -> bool {
    painter.line_segment(
        [
            Pos2::new(full.left(), footer_top + 0.5),
            Pos2::new(full.right(), footer_top + 0.5),
        ],
        Stroke::new(1.0, theme::border_soft()),
    );

    painter.circle_filled(
        Pos2::new(full.left() + 26.0, footer_top + 28.0),
        2.0,
        theme::text_faint(),
    );
    painter.text(
        Pos2::new(full.left() + 35.0, footer_top + 28.0),
        Align2::LEFT_CENTER,
        format!("已监控 {} 个可用分支", branches.len()),
        theme::regular(8.5),
        theme::text_faint(),
    );

    let right = full.right() - 24.0;
    let done_rect = Rect::from_min_size(
        Pos2::new(right - 96.0, footer_top + 19.0),
        Vec2::new(96.0, 34.0),
    );
    let reset_rect = Rect::from_min_size(
        Pos2::new(done_rect.left() - 12.0 - 88.0, footer_top + 20.0),
        Vec2::new(88.0, 32.0),
    );

    if ghost_button(ui, reset_rect, "恢复默认", "vic-settings-reset").clicked() {
        *settings = Settings::default();
    }
    primary_button(ui, done_rect, "完成", "vic-settings-done").clicked()
}

fn setting_row(
    ui: &mut Ui,
    rect: Rect,
    title: &str,
    description: &str,
    value: &mut bool,
    slot: usize,
) {
    let response = ui.interact(rect, Id::new(("vic-setting-row", slot)), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 7.0, theme::surface_hover());
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        *value = !*value;
    }

    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.top() + 24.0),
        Align2::LEFT_CENTER,
        title,
        theme::strong(11.5),
        theme::text_soft(),
    );
    ui.painter().text(
        Pos2::new(rect.left() + 12.0, rect.top() + 44.0),
        Align2::LEFT_CENTER,
        description,
        theme::regular(9.0),
        theme::text_muted(),
    );

    let toggle = Rect::from_min_size(
        Pos2::new(rect.right() - 12.0 - 38.0, rect.center().y - 10.0),
        Vec2::new(38.0, 20.0),
    );
    widgets::paint_toggle(ui, toggle, *value, Id::new(("vic-setting-toggle", slot)));
}

fn primary_button(ui: &mut Ui, rect: Rect, label: &str, id: &str) -> egui::Response {
    let response = ui.interact(rect, Id::new(id), Sense::click());
    let hovered = response.hovered();
    let pressed = response.is_pointer_button_down_on();
    let fill = if pressed {
        theme::accent_pressed()
    } else if hovered {
        theme::accent_hover()
    } else {
        theme::accent()
    };
    ui.painter().rect_filled(rect, 7.0, fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        theme::strong(10.5),
        Color32::WHITE,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn ghost_button(ui: &mut Ui, rect: Rect, label: &str, id: &str) -> egui::Response {
    let response = ui.interact(rect, Id::new(id), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(rect, 7.0, theme::surface_hover());
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter().rect_stroke(
        rect,
        7.0,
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
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        theme::regular(9.5),
        if hovered {
            theme::text()
        } else {
            theme::text_secondary()
        },
    );
    response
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
