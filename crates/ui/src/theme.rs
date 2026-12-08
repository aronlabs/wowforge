use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

// Deep dark slate + baby-blue + warm amber palette (consistent with arctis-rs)
pub const BG_BASE: Color32 = Color32::from_rgb(12, 16, 23);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(16, 21, 31);
pub const BG_CARD: Color32 = Color32::from_rgb(22, 28, 40);
pub const BG_CARD_ALT: Color32 = Color32::from_rgb(27, 35, 50);
pub const BG_INPUT: Color32 = Color32::from_rgb(15, 20, 30);
pub const STROKE_SUBTLE: Color32 = Color32::from_rgb(38, 49, 68);
pub const STROKE_STRONG: Color32 = Color32::from_rgb(56, 74, 102);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 242, 250);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(156, 172, 196);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(108, 124, 150);

pub const ACCENT_BLUE: Color32 = Color32::from_rgb(96, 181, 255);
pub const ACCENT_BLUE_BG: Color32 = Color32::from_rgb(26, 48, 74);
pub const ACCENT_GREEN: Color32 = Color32::from_rgb(74, 222, 128);
pub const ACCENT_GREEN_BG: Color32 = Color32::from_rgb(20, 52, 36);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(251, 191, 36);
pub const ACCENT_AMBER_BG: Color32 = Color32::from_rgb(58, 43, 18);
pub const ACCENT_PURPLE: Color32 = Color32::from_rgb(192, 132, 252);
pub const ACCENT_PURPLE_BG: Color32 = Color32::from_rgb(46, 28, 66);
pub const ACCENT_TEAL: Color32 = Color32::from_rgb(45, 212, 191);
pub const ACCENT_TEAL_BG: Color32 = Color32::from_rgb(18, 52, 52);
pub const ACCENT_RED: Color32 = Color32::from_rgb(248, 113, 113);
pub const ACCENT_RED_BG: Color32 = Color32::from_rgb(62, 24, 28);

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_BASE;
    visuals.panel_fill = BG_BASE;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_CARD;
    visuals.window_corner_radius = CornerRadius::same(16);
    visuals.menu_corner_radius = CornerRadius::same(12);
    visuals.window_stroke = Stroke::new(1.0_f32, STROKE_STRONG);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, STROKE_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);

    visuals.widgets.inactive.bg_fill = BG_CARD_ALT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, STROKE_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(35, 46, 66);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT_BLUE);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);

    visuals.widgets.active.bg_fill = ACCENT_BLUE_BG;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_BLUE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(96, 181, 255, 64);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_BLUE);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.scroll.bar_width = 7.0;
    ctx.set_style(style);
}

pub fn card_frame() -> Frame {
    Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, STROKE_SUBTLE))
        .corner_radius(CornerRadius::same(15))
        .inner_margin(Margin::same(14))
}

pub fn compact_card_frame() -> Frame {
    Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, STROKE_SUBTLE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(14, 10))
}

pub fn status_pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    let border = Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 85);
    ui.add(
        egui::Button::new(egui::RichText::new(text).size(11.5).strong().color(fg))
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(99))
            .min_size(Vec2::new(0.0, 28.0))
            .sense(Sense::hover()),
    );
}

pub fn pill_badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::new()
        .fill(bg)
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 70),
        ))
        .corner_radius(CornerRadius::same(99))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(11.0).strong().color(fg));
        });
}

pub fn pill_button(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> Response {
    let (fill, stroke, text_col) = if !enabled {
        (BG_CARD_ALT, STROKE_SUBTLE, TEXT_MUTED)
    } else if primary {
        (ACCENT_BLUE, ACCENT_BLUE, Color32::from_rgb(10, 18, 28))
    } else {
        (BG_CARD_ALT, STROKE_STRONG, TEXT_PRIMARY)
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(egui::RichText::new(label).size(12.5).strong().color(text_col))
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, stroke))
            .corner_radius(CornerRadius::same(99))
            .min_size(Vec2::new(0.0, 30.0)),
    )
}

pub fn tinted_pill_button(
    ui: &mut Ui,
    label: &str,
    fg: Color32,
    bg: Color32,
    enabled: bool,
) -> Response {
    let border = Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 110);
    ui.add_enabled(
        enabled,
        egui::Button::new(
            egui::RichText::new(label)
                .size(12.0)
                .strong()
                .color(if enabled { fg } else { TEXT_MUTED }),
        )
        .fill(if enabled { bg } else { BG_CARD_ALT })
        .stroke(Stroke::new(1.0_f32, if enabled { border } else { STROKE_SUBTLE }))
        .corner_radius(CornerRadius::same(99))
        .min_size(Vec2::new(0.0, 28.0)),
    )
}

pub fn capsule_toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let size = Vec2::new(42.0, 23.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let painter = ui.painter();
    let bg = if *on {
        ACCENT_BLUE
    } else {
        Color32::from_rgb(42, 52, 72)
    };
    painter.rect_filled(rect, CornerRadius::same(99), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(99),
        Stroke::new(1.0_f32, if *on { ACCENT_BLUE } else { STROKE_STRONG }),
        StrokeKind::Inside,
    );
    let radius = rect.height() * 0.5 - 3.0;
    let cx = egui::lerp((rect.left() + radius + 3.0)..=(rect.right() - radius - 3.0), t);
    painter.circle_filled(Pos2::new(cx, rect.center().y), radius, Color32::WHITE);
    resp
}

pub fn nav_item(ui: &mut Ui, label: &str, badge: Option<usize>, active: bool, icon_kind: u8) -> Response {
    let desired = Vec2::new(ui.available_width(), 38.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = resp.hovered();

    let fill = if active {
        ACCENT_BLUE_BG
    } else if hovered {
        BG_CARD_ALT
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(96, 181, 255, 110))
    } else {
        Stroke::NONE
    };

    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), fill);
    if stroke != Stroke::NONE {
        p.rect_stroke(rect, CornerRadius::same(12), stroke, StrokeKind::Inside);
    }

    let icon_col = if active { ACCENT_BLUE } else { TEXT_SECONDARY };
    let icon_center = Pos2::new(rect.left() + 20.0, rect.center().y);
    paint_nav_icon(p, icon_center, icon_kind, icon_col);

    p.text(
        Pos2::new(rect.left() + 38.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.5),
        if active { TEXT_PRIMARY } else { TEXT_SECONDARY },
    );

    if let Some(count) = badge.filter(|&c| c > 0) {
        let badge_text = count.to_string();
        let b_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 20.0, rect.center().y),
            Vec2::new(24.0, 18.0),
        );
        p.rect_filled(b_rect, CornerRadius::same(99), ACCENT_AMBER_BG);
        p.rect_stroke(
            b_rect,
            CornerRadius::same(99),
            Stroke::new(1.0_f32, ACCENT_AMBER),
            StrokeKind::Inside,
        );
        p.text(
            b_rect.center(),
            Align2::CENTER_CENTER,
            badge_text,
            FontId::proportional(10.5),
            ACCENT_AMBER,
        );
    }

    resp
}

fn paint_nav_icon(p: &egui::Painter, c: Pos2, kind: u8, col: Color32) {
    let s = Stroke::new(1.6_f32, col);
    match kind {
        0 => {
            // Package / Addons box
            let r = Rect::from_center_size(c, Vec2::new(12.0, 11.0));
            p.rect_stroke(r, CornerRadius::same(2), s, StrokeKind::Inside);
            p.line_segment([Pos2::new(r.left(), c.y - 1.0), Pos2::new(r.right(), c.y - 1.0)], s);
            p.line_segment([Pos2::new(c.x, c.y - 1.0), Pos2::new(c.x, r.bottom())], s);
        }
        1 => {
            // Magnifying glass (Browse)
            p.circle_stroke(Pos2::new(c.x - 1.5, c.y - 1.5), 4.8, s);
            p.line_segment([Pos2::new(c.x + 2.0, c.y + 2.0), Pos2::new(c.x + 6.0, c.y + 6.0)], s);
        }
        2 => {
            // Download arrow + tray
            p.line_segment([Pos2::new(c.x, c.y - 6.0), Pos2::new(c.x, c.y + 2.5)], s);
            p.line_segment([Pos2::new(c.x - 3.5, c.y - 0.5), Pos2::new(c.x, c.y + 3.0)], s);
            p.line_segment([Pos2::new(c.x + 3.5, c.y - 0.5), Pos2::new(c.x, c.y + 3.0)], s);
            p.line_segment([Pos2::new(c.x - 5.5, c.y + 5.5), Pos2::new(c.x + 5.5, c.y + 5.5)], s);
        }
        _ => {
            // Sliders (Settings)
            p.line_segment([Pos2::new(c.x - 6.0, c.y - 3.5), Pos2::new(c.x + 6.0, c.y - 3.5)], s);
            p.circle_filled(Pos2::new(c.x - 2.0, c.y - 3.5), 2.3, col);
            p.line_segment([Pos2::new(c.x - 6.0, c.y + 3.5), Pos2::new(c.x + 6.0, c.y + 3.5)], s);
            p.circle_filled(Pos2::new(c.x + 2.5, c.y + 3.5), 2.3, col);
        }
    }
}

/// Paint the WoWForge rounded shield/W brand mark in the sidebar header.
pub fn paint_brand_mark(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(34.0, 34.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), ACCENT_BLUE_BG);
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.5_f32, ACCENT_BLUE),
        StrokeKind::Inside,
    );
    let c = rect.center();
    let s = Stroke::new(2.2_f32, TEXT_PRIMARY);
    let pts = [
        Pos2::new(c.x - 9.0, c.y - 6.0),
        Pos2::new(c.x - 4.8, c.y + 6.5),
        Pos2::new(c.x, c.y - 1.5),
        Pos2::new(c.x + 4.8, c.y + 6.5),
        Pos2::new(c.x + 9.0, c.y - 6.0),
    ];
    for w in pts.windows(2) {
        p.line_segment([w[0], w[1]], s);
    }
}

pub fn format_downloads(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else if n > 0 {
        n.to_string()
    } else {
        "—".into()
    }
}
