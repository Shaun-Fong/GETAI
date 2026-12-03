//! A small, frameless announcement window driven by the release manifest.
//! An empty announcement never opens a window.

use egui::{
    Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, TextFormat, Ui,
    UiBuilder, Vec2, ViewportClass, ViewportCommand, ViewportId,
};

use crate::theme;
use crate::widgets::{self, WindowControl};

const WINDOW_W: f32 = 560.0;
const WINDOW_H: f32 = 410.0;
const TITLE_H: f32 = 72.0;
const FOOTER_H: f32 = 64.0;

pub fn show(ctx: &egui::Context, open: &mut bool, text: &str) {
    if !*open {
        return;
    }
    if text.trim().is_empty() {
        *open = false;
        return;
    }

    let viewport_id = ViewportId::from_hash_of("vic-announcement-window");
    let position_key = Id::new("vic-announcement-initial-position");
    let initial = ctx.data(|data| data.get_temp::<bool>(position_key).is_none());

    let mut builder = egui::ViewportBuilder::default()
        .with_title("Vic 公告")
        .with_app_id("vic-announcement")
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

        if draw(ui, viewport_id, class, text) {
            explicit_close = true;
        }
    });

    if explicit_close {
        *open = false;
        ctx.data_mut(|data| data.remove_temp::<bool>(position_key));
        if !ctx.embed_viewports() {
            ctx.send_viewport_cmd_to(viewport_id, ViewportCommand::Close);
        }
    } else if close_requested {
        *open = false;
        ctx.data_mut(|data| data.remove_temp::<bool>(position_key));
    }
}

fn draw(ui: &mut Ui, viewport_id: ViewportId, class: ViewportClass, text: &str) -> bool {
    let full = ui.max_rect();
    let painter = ui.painter().with_clip_rect(full);
    painter.rect_filled(full, 0.0, theme::bg());

    let drag_rect = Rect::from_min_max(
        full.min,
        Pos2::new(full.right() - 92.0, full.top() + TITLE_H),
    );
    let drag = ui.interact(
        drag_rect,
        Id::new("vic-announcement-drag"),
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
        "公告",
        theme::strong(16.0),
        theme::text(),
    );
    spaced_text(
        &painter,
        Pos2::new(full.left() + 36.0, full.top() + 48.0),
        Align2::LEFT_CENTER,
        "来自 VIC 发布频道",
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
        Id::new("vic-announcement-close"),
        WindowControl::Close,
        "关闭公告",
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
        Pos2::new(full.left() + 28.0, full.top() + TITLE_H + 14.0),
        Pos2::new(full.right() - 28.0, footer_top - 12.0),
    );

    let mut body_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(body_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    body_ui.spacing_mut().item_spacing = Vec2::ZERO;
    egui::ScrollArea::vertical()
        .id_salt("vic-announcement-scroll")
        .auto_shrink([false, false])
        .show(&mut body_ui, |ui| {
            ui.set_width(body_rect.width());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .font(theme::regular(10.8))
                        .color(theme::text_soft()),
                )
                .wrap()
                .selectable(true),
            );
        });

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
        "公告内容由发布配置提供",
        theme::regular(8.0),
        theme::text_faint(),
    );

    let done_rect = Rect::from_min_size(
        Pos2::new(full.right() - 24.0 - 104.0, footer_top + 15.0),
        Vec2::new(104.0, 34.0),
    );
    if primary_button(ui, done_rect, "我知道了", "vic-announcement-done").clicked() {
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
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, fill);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        theme::strong(10.0),
        Color32::WHITE,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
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
