//! Small hand-painted controls used across the launcher.

use egui::{
    Align2, Color32, CursorIcon, Id, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    Vec2,
};

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowControl {
    Theme,
    Settings,
    Minimize,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionVariant {
    Download,
    Upload,
    Cancel,
    Activate,
    Remove,
}

pub fn window_control(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    control: WindowControl,
    tooltip: &str,
) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    let hover_fill = if control == WindowControl::Close {
        theme::close_hover()
    } else {
        theme::surface_hover()
    };

    if hovered {
        painter.rect_filled(rect, 6.0, hover_fill);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let color = if hovered {
        if control == WindowControl::Close {
            Color32::WHITE
        } else {
            theme::text()
        }
    } else {
        theme::text_muted()
    };

    let center = rect.center();
    match control {
        WindowControl::Theme => {
            if theme::is_light() {
                let base = if hovered { hover_fill } else { theme::bg() };
                draw_moon(painter, center, color, base);
            } else {
                draw_sun(painter, center, color);
            }
        }
        WindowControl::Settings => draw_gear(painter, center, color),
        WindowControl::Minimize => {
            painter.line_segment(
                [
                    Pos2::new(center.x - 5.0, center.y + 0.5),
                    Pos2::new(center.x + 5.0, center.y + 0.5),
                ],
                Stroke::new(1.4, color),
            );
        }
        WindowControl::Close => {
            let d = 4.6;
            let stroke = Stroke::new(1.4, color);
            painter.line_segment(
                [
                    Pos2::new(center.x - d, center.y - d),
                    Pos2::new(center.x + d, center.y + d),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + d, center.y - d),
                    Pos2::new(center.x - d, center.y + d),
                ],
                stroke,
            );
        }
    }

    response.on_hover_text(tooltip)
}

pub fn table_action(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    variant: ActionVariant,
    enabled: bool,
    label: &str,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();
    let painter = ui.painter();

    let (fill, border, text_color) = if !enabled {
        (
            Color32::TRANSPARENT,
            theme::border_soft(),
            theme::text_faint(),
        )
    } else {
        match variant {
            ActionVariant::Download | ActionVariant::Upload => (
                if pressed {
                    theme::surface_selected()
                } else if hovered {
                    theme::surface_hover()
                } else {
                    Color32::TRANSPARENT
                },
                if hovered {
                    theme::border_strong()
                } else {
                    theme::border()
                },
                if hovered {
                    theme::text()
                } else {
                    theme::text_soft()
                },
            ),
            ActionVariant::Cancel => (
                if pressed {
                    theme::accent_dim()
                } else if hovered {
                    theme::accent_dim()
                } else {
                    Color32::TRANSPARENT
                },
                if hovered {
                    theme::accent()
                } else {
                    theme::accent_line()
                },
                if hovered {
                    theme::accent_hover()
                } else {
                    theme::accent()
                },
            ),
            ActionVariant::Activate => (
                if pressed {
                    theme::accent_dim()
                } else if hovered {
                    theme::accent_dim()
                } else {
                    Color32::TRANSPARENT
                },
                if hovered {
                    theme::accent()
                } else {
                    theme::accent_line()
                },
                if hovered {
                    theme::accent_hover()
                } else {
                    theme::accent()
                },
            ),
            ActionVariant::Remove => (
                if hovered {
                    theme::tint(theme::close_hover(), 18)
                } else {
                    Color32::TRANSPARENT
                },
                if hovered {
                    theme::close_hover()
                } else {
                    theme::border_soft()
                },
                if hovered {
                    theme::close_hover()
                } else {
                    theme::text_muted()
                },
            ),
        }
    };

    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, 6.0, fill);
    }
    painter.rect_stroke(rect, 6.0, Stroke::new(1.0, border), StrokeKind::Inside);

    let font = theme::strong(11.0);
    let galley = painter.layout_no_wrap(label.to_owned(), font, text_color);
    let icon_w = 9.0;
    let gap = 5.0;
    let total = icon_w + gap + galley.size().x;
    let start_x = rect.center().x - total * 0.5;
    let icon_center = Pos2::new(start_x + icon_w * 0.5, rect.center().y);
    match variant {
        ActionVariant::Download => draw_download(painter, icon_center, text_color),
        ActionVariant::Upload => draw_upload(painter, icon_center, text_color),
        ActionVariant::Cancel => {
            let d = 2.9;
            let stroke = Stroke::new(1.25, text_color);
            painter.line_segment(
                [
                    Pos2::new(icon_center.x - d, icon_center.y - d),
                    Pos2::new(icon_center.x + d, icon_center.y + d),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(icon_center.x + d, icon_center.y - d),
                    Pos2::new(icon_center.x - d, icon_center.y + d),
                ],
                stroke,
            );
        }
        ActionVariant::Activate => draw_play(painter, icon_center, 7.0, text_color),
        ActionVariant::Remove => {
            let d = 2.8;
            let stroke = Stroke::new(1.2, text_color);
            painter.line_segment(
                [
                    Pos2::new(icon_center.x - d, icon_center.y - d),
                    Pos2::new(icon_center.x + d, icon_center.y + d),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(icon_center.x + d, icon_center.y - d),
                    Pos2::new(icon_center.x - d, icon_center.y + d),
                ],
                stroke,
            );
        }
    }
    painter.galley(
        Pos2::new(
            start_x + icon_w + gap,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        text_color,
    );

    if enabled && hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    response
}

pub fn update_button(ui: &mut Ui, rect: Rect, id: Id, updating: bool, label: &str) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    let hovered = response.hovered();
    let pressed = response.is_pointer_button_down_on();
    let painter = ui.painter();

    let (fill, border, text_color) = if updating {
        (
            if pressed {
                theme::accent_dim()
            } else {
                theme::bg()
            },
            if hovered {
                theme::accent()
            } else {
                theme::accent_line()
            },
            if hovered {
                theme::accent_hover()
            } else {
                theme::accent()
            },
        )
    } else {
        (
            if pressed {
                theme::accent_pressed()
            } else if hovered {
                theme::accent()
            } else {
                theme::accent_dim()
            },
            if hovered {
                theme::accent()
            } else {
                theme::accent_line()
            },
            if hovered {
                Color32::WHITE
            } else {
                theme::accent()
            },
        )
    };

    painter.rect_filled(rect, 6.0, fill);
    painter.rect_stroke(rect, 6.0, Stroke::new(1.0, border), StrokeKind::Inside);

    let font = theme::strong(9.5);
    let galley = painter.layout_no_wrap(label.to_owned(), font, text_color);
    if updating {
        let icon_w = 8.0;
        let gap = 4.0;
        let total = icon_w + gap + galley.size().x;
        let start_x = rect.center().x - total * 0.5;
        let icon_center = Pos2::new(start_x + icon_w * 0.5, rect.center().y);
        let d = 2.6;
        let stroke = Stroke::new(1.2, text_color);
        painter.line_segment(
            [
                Pos2::new(icon_center.x - d, icon_center.y - d),
                Pos2::new(icon_center.x + d, icon_center.y + d),
            ],
            stroke,
        );
        painter.line_segment(
            [
                Pos2::new(icon_center.x + d, icon_center.y - d),
                Pos2::new(icon_center.x - d, icon_center.y + d),
            ],
            stroke,
        );
        painter.galley(
            Pos2::new(
                start_x + icon_w + gap,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            text_color,
        );
    } else {
        painter.galley(
            Pos2::new(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            text_color,
        );
    }

    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    response.on_hover_text(if updating {
        "取消更新"
    } else {
        "下载并安装新版本"
    })
}

pub fn launch_button(ui: &mut Ui, rect: Rect, enabled: bool, running: Option<&str>) -> Response {
    let is_running = running.is_some();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, Id::new("vic-launch"), sense);
    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();
    let painter = ui.painter();

    let fill = if is_running {
        theme::accent_dim()
    } else if !enabled {
        theme::surface()
    } else if pressed {
        theme::accent_pressed()
    } else if hovered {
        theme::accent_hover()
    } else {
        theme::accent()
    };

    painter.rect_filled(rect, 8.0, fill);
    if is_running {
        painter.rect_stroke(
            rect.shrink(0.5),
            8.0,
            Stroke::new(1.0, theme::accent_line()),
            StrokeKind::Inside,
        );
    }

    let text_color = if is_running {
        theme::accent()
    } else if enabled {
        Color32::WHITE
    } else {
        theme::text_faint()
    };
    let label = running.unwrap_or("启动");
    let font = theme::strong(14.0);
    let galley = painter.layout_no_wrap(label.to_owned(), font, text_color);
    let icon_w = 10.0;
    let gap = 9.0;
    let total = icon_w + gap + galley.size().x;
    let start_x = rect.center().x - total * 0.5;
    let icon_center = Pos2::new(start_x + icon_w * 0.5, rect.center().y);
    if is_running {
        painter.circle_filled(icon_center, 3.2, theme::accent());
    } else {
        draw_play(painter, icon_center, 9.0, text_color);
    }
    painter.galley(
        Pos2::new(
            start_x + icon_w + gap,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        text_color,
    );

    if enabled && hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    response
}

/// Small row-level clipboard action used by the launcher log table.
pub fn copy_button(ui: &mut Ui, rect: Rect, id: Id) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();

    if hovered {
        painter.rect_filled(rect, 4.0, theme::surface_hover());
        painter.rect_stroke(
            rect,
            4.0,
            Stroke::new(1.0, theme::border_strong()),
            StrokeKind::Inside,
        );
    }

    let color = if hovered {
        theme::text()
    } else {
        theme::text_muted()
    };
    draw_copy(
        painter,
        Pos2::new(rect.left() + 11.0, rect.center().y),
        color,
    );
    painter.text(
        Pos2::new(rect.left() + 19.0, rect.center().y),
        Align2::LEFT_CENTER,
        "复制",
        theme::regular(8.0),
        color,
    );

    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    response.on_hover_text("复制整行日志")
}

pub fn tab(ui: &mut Ui, rect: Rect, label: &str, active: bool) -> Response {
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("vic-tab", label)),
        Sense::click(),
    );
    let hovered = response.hovered();
    let color = if active {
        theme::text()
    } else if hovered {
        theme::text_soft()
    } else {
        theme::text_muted()
    };
    let font = if active {
        theme::strong(13.0)
    } else {
        theme::regular(13.0)
    };
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, label, font, color);

    if active {
        let y = rect.bottom() - 3.0;
        ui.painter().rect_filled(
            Rect::from_center_size(Pos2::new(rect.center().x, y + 1.0), Vec2::new(26.0, 2.0)),
            1.0,
            theme::accent(),
        );
    }

    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    response
}

pub fn paint_toggle(ui: &Ui, rect: Rect, on: bool, id: Id) {
    let t = ui.ctx().animate_bool_with_time(id, on, 0.12);
    let painter = ui.painter();
    let track = if on {
        theme::mix(theme::border_strong(), theme::accent(), t)
    } else {
        theme::control()
    };
    painter.rect_filled(rect, rect.height() * 0.5, track);

    let knob_radius = rect.height() * 0.5 - 3.0;
    let left = rect.left() + 3.0 + knob_radius;
    let right = rect.right() - 3.0 - knob_radius;
    let x = left + (right - left) * t;
    let knob_center = Pos2::new(x, rect.center().y);
    painter.circle_filled(knob_center, knob_radius, Color32::WHITE);
    painter.circle_stroke(
        knob_center,
        knob_radius,
        Stroke::new(0.8, theme::border_strong()),
    );
}

pub fn status_dot(painter: &Painter, center: Pos2, color: Color32, radius: f32) {
    painter.circle_filled(center, radius, color);
}

pub fn pill(
    painter: &Painter,
    rect: Rect,
    text: &str,
    fg: Color32,
    bg: Color32,
    font: egui::FontId,
) {
    painter.rect_filled(rect, 4.0, bg);
    painter.text(rect.center(), Align2::CENTER_CENTER, text, font, fg);
}

pub fn draw_sliders(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    let ys = [-4.5, 0.0, 4.5];
    let knobs = [-3.5, 3.0, -1.0];
    for (y, knob_x) in ys.into_iter().zip(knobs) {
        painter.line_segment(
            [
                Pos2::new(center.x - 7.0, center.y + y),
                Pos2::new(center.x + 7.0, center.y + y),
            ],
            stroke,
        );
        painter.circle_filled(Pos2::new(center.x + knob_x, center.y + y), 1.9, color);
    }
}

pub fn draw_copy(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.0, color);
    let back = Rect::from_min_size(
        Pos2::new(center.x - 3.5, center.y - 4.5),
        Vec2::new(6.5, 7.5),
    );
    let front = Rect::from_min_size(
        Pos2::new(center.x - 1.0, center.y - 2.0),
        Vec2::new(6.5, 7.5),
    );

    painter.rect_stroke(back, 1.2, stroke, StrokeKind::Inside);
    painter.rect_stroke(front, 1.2, stroke, StrokeKind::Inside);
}

pub fn draw_check(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    painter.line_segment(
        [
            Pos2::new(center.x - 4.0, center.y + 0.2),
            Pos2::new(center.x - 1.0, center.y + 3.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x - 1.0, center.y + 3.0),
            Pos2::new(center.x + 4.5, center.y - 3.2),
        ],
        stroke,
    );
}

pub fn draw_cross(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3, color);
    painter.line_segment(
        [
            Pos2::new(center.x - 3.0, center.y - 3.0),
            Pos2::new(center.x + 3.0, center.y + 3.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x + 3.0, center.y - 3.0),
            Pos2::new(center.x - 3.0, center.y + 3.0),
        ],
        stroke,
    );
}

/// A small rotating sun used while a check is running.
pub fn draw_spinner(painter: &Painter, center: Pos2, color: Color32, time: f32) {
    painter.circle_stroke(center, 2.1, Stroke::new(1.0, color));
    for i in 0..8 {
        let angle = time * 3.2 + std::f32::consts::TAU * i as f32 / 8.0;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment(
            [center + dir * 4.1, center + dir * 6.4],
            Stroke::new(1.0, color),
        );
    }
}

/// A pulsing ring of rays around a failed check.
pub fn draw_fail_spark(painter: &Painter, center: Pos2, color: Color32, time: f32) {
    let pulse = (0.35 + 0.65 * ((time * 5.0).sin() * 0.5 + 0.5)).clamp(0.0, 1.0);
    let ray =
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (pulse * 210.0) as u8);
    for i in 0..8 {
        let angle = std::f32::consts::TAU * i as f32 / 8.0;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment(
            [center + dir * 5.0, center + dir * 7.1],
            Stroke::new(1.0, ray),
        );
    }
}

/// Shield outline used by the pre-launch firewall warning.
pub fn draw_shield(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.25, color);
    let points = vec![
        Pos2::new(center.x, center.y - 7.0),
        Pos2::new(center.x + 5.8, center.y - 4.2),
        Pos2::new(center.x + 5.8, center.y + 1.8),
        Pos2::new(center.x, center.y + 7.0),
        Pos2::new(center.x - 5.8, center.y + 1.8),
        Pos2::new(center.x - 5.8, center.y - 4.2),
    ];
    painter.add(egui::Shape::convex_polygon(
        points,
        Color32::TRANSPARENT,
        stroke,
    ));
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - 2.7),
            Pos2::new(center.x, center.y + 1.2),
        ],
        Stroke::new(1.2, color),
    );
    painter.circle_filled(Pos2::new(center.x, center.y + 3.9), 0.9, color);
}

pub fn draw_play(painter: &Painter, center: Pos2, height: f32, color: Color32) {
    let half = height * 0.5;
    let width = height * 0.82;
    painter.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(center.x - width * 0.35, center.y - half),
            Pos2::new(center.x - width * 0.35, center.y + half),
            Pos2::new(center.x + width * 0.65, center.y),
        ],
        color,
        Stroke::NONE,
    ));
}

fn draw_sun(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.25, color);
    painter.circle_filled(center, 3.3, color);
    for i in 0..4 {
        let angle = std::f32::consts::TAU * (i as f32 + 0.5) / 4.0;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment([center + dir * 5.3, center + dir * 7.3], stroke);
    }
}

fn draw_moon(painter: &Painter, center: Pos2, color: Color32, background: Color32) {
    painter.circle_filled(center, 6.2, color);
    painter.circle_filled(center + Vec2::new(2.4, -1.6), 5.1, background);
}

pub fn draw_gear(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.25, color);
    painter.circle_stroke(center, 3.7, stroke);
    for i in 0..8 {
        let angle = std::f32::consts::TAU * i as f32 / 8.0;
        let dir = Vec2::new(angle.cos(), angle.sin());
        painter.line_segment([center + dir * 5.1, center + dir * 7.0], stroke);
    }
    painter.circle_filled(center, 1.15, color);
}

fn draw_download(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.25, color);
    painter.line_segment(
        [
            Pos2::new(center.x, center.y - 4.5),
            Pos2::new(center.x, center.y + 2.5),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x - 3.0, center.y),
            Pos2::new(center.x, center.y + 3.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x + 3.0, center.y),
            Pos2::new(center.x, center.y + 3.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x - 4.0, center.y + 4.5),
            Pos2::new(center.x + 4.0, center.y + 4.5),
        ],
        stroke,
    );
}

fn draw_upload(painter: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.25, color);
    painter.line_segment(
        [
            Pos2::new(center.x, center.y + 4.5),
            Pos2::new(center.x, center.y - 2.5),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x - 3.0, center.y),
            Pos2::new(center.x, center.y - 3.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x + 3.0, center.y),
            Pos2::new(center.x, center.y - 3.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            Pos2::new(center.x - 4.0, center.y + 4.5),
            Pos2::new(center.x + 4.0, center.y + 4.5),
        ],
        stroke,
    );
}
