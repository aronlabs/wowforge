use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

/// Dark-mode-only color palette options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DarkPalette {
    Plum,
    Slate,
    Crimson,
    Emerald,
}

impl DarkPalette {
    pub const ALL: &'static [DarkPalette] = &[
        DarkPalette::Plum,
        DarkPalette::Slate,
        DarkPalette::Crimson,
        DarkPalette::Emerald,
    ];

    pub fn id(self) -> &'static str {
        match self {
            DarkPalette::Plum => "plum",
            DarkPalette::Slate => "slate",
            DarkPalette::Crimson => "crimson",
            DarkPalette::Emerald => "emerald",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DarkPalette::Plum => "Obsidian Plum",
            DarkPalette::Slate => "Midnight Slate",
            DarkPalette::Crimson => "Crimson Ember",
            DarkPalette::Emerald => "Emerald Fel",
        }
    }

    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "slate" | "blue" => DarkPalette::Slate,
            "crimson" | "red" | "ember" => DarkPalette::Crimson,
            "emerald" | "green" | "fel" => DarkPalette::Emerald,
            _ => DarkPalette::Plum,
        }
    }

    pub fn colors(self) -> Palette {
        match self {
            // Obsidian Plum — dark violet + sky blue accents
            DarkPalette::Plum => Palette {
                bg_base: Color32::from_rgb(14, 12, 20),       // #0E0C14
                bg_sidebar: Color32::from_rgb(18, 16, 26),    // #12101A
                bg_card: Color32::from_rgb(23, 20, 33),       // #171421
                bg_card_alt: Color32::from_rgb(32, 28, 45),   // #201C2D
                bg_hover: Color32::from_rgb(39, 34, 56),      // #272238
                bg_input: Color32::from_rgb(16, 13, 24),
                stroke_subtle: Color32::from_rgb(40, 35, 58), // #28233A
                stroke_strong: Color32::from_rgb(64, 54, 92),
                text_primary: Color32::from_rgb(243, 240, 249),   // #F3F0F9
                text_secondary: Color32::from_rgb(186, 178, 206),
                text_muted: Color32::from_rgb(138, 128, 160),
                primary: Color32::from_rgb(180, 142, 232),        // #B48EE8
                primary_solid: Color32::from_rgb(122, 75, 189),   // #7A4BBD
                primary_bg: Color32::from_rgb(42, 29, 64),
                primary_ink: Color32::WHITE,
                secondary: Color32::from_rgb(119, 195, 236),      // #77C3EC
                secondary_bg: Color32::from_rgb(24, 50, 64),
                success: Color32::from_rgb(92, 214, 164),         // #5CD6A4
                success_bg: Color32::from_rgb(24, 54, 42),        // #18362A
                warning: Color32::from_rgb(240, 182, 78),         // #F0B64E
                warning_bg: Color32::from_rgb(59, 45, 23),        // #3B2D17
                danger: Color32::from_rgb(245, 141, 134),         // #F58D86
                danger_bg: Color32::from_rgb(64, 30, 28),         // #401E1C
                teal: Color32::from_rgb(94, 212, 200),
                teal_bg: Color32::from_rgb(20, 52, 52),
            },
            // Midnight Slate — neutral dark slate + sky blue
            DarkPalette::Slate => Palette {
                bg_base: Color32::from_rgb(14, 17, 23),       // #0E1117
                bg_sidebar: Color32::from_rgb(18, 22, 31),    // #12161F
                bg_card: Color32::from_rgb(23, 28, 38),       // #171C26
                bg_card_alt: Color32::from_rgb(31, 38, 51),   // #1F2633
                bg_hover: Color32::from_rgb(38, 46, 62),      // #262E3E
                bg_input: Color32::from_rgb(15, 19, 27),
                stroke_subtle: Color32::from_rgb(39, 48, 66), // #273042
                stroke_strong: Color32::from_rgb(58, 74, 100),
                text_primary: Color32::from_rgb(238, 242, 248),   // #EEF2F8
                text_secondary: Color32::from_rgb(168, 182, 204),
                text_muted: Color32::from_rgb(122, 136, 160),
                primary: Color32::from_rgb(119, 195, 236),        // #77C3EC
                primary_solid: Color32::from_rgb(58, 150, 199),   // #3A96C7
                primary_bg: Color32::from_rgb(24, 48, 68),
                primary_ink: Color32::WHITE,
                secondary: Color32::from_rgb(180, 142, 232),      // #B48EE8
                secondary_bg: Color32::from_rgb(38, 31, 56),      // #261F38
                success: Color32::from_rgb(92, 214, 164),
                success_bg: Color32::from_rgb(23, 53, 43),
                warning: Color32::from_rgb(240, 182, 78),
                warning_bg: Color32::from_rgb(59, 45, 23),
                danger: Color32::from_rgb(245, 141, 134),
                danger_bg: Color32::from_rgb(64, 30, 28),
                teal: Color32::from_rgb(45, 212, 191),
                teal_bg: Color32::from_rgb(18, 52, 52),
            },
            // Crimson Ember — dark obsidian + crimson red + warm ember
            DarkPalette::Crimson => Palette {
                bg_base: Color32::from_rgb(20, 12, 14),       // #140C0E
                bg_sidebar: Color32::from_rgb(26, 16, 18),    // #1A1012
                bg_card: Color32::from_rgb(34, 21, 24),       // #221518
                bg_card_alt: Color32::from_rgb(46, 29, 33),   // #2E1D21
                bg_hover: Color32::from_rgb(56, 35, 40),      // #382328
                bg_input: Color32::from_rgb(22, 13, 16),
                stroke_subtle: Color32::from_rgb(62, 38, 44), // #3E262C
                stroke_strong: Color32::from_rgb(94, 54, 62),
                text_primary: Color32::from_rgb(250, 240, 241),
                text_secondary: Color32::from_rgb(208, 180, 186),
                text_muted: Color32::from_rgb(156, 126, 132),
                primary: Color32::from_rgb(240, 112, 112),        // #F07070
                primary_solid: Color32::from_rgb(188, 56, 62),    // #BC383E
                primary_bg: Color32::from_rgb(68, 24, 28),
                primary_ink: Color32::WHITE,
                secondary: Color32::from_rgb(240, 174, 96),       // Warm ember
                secondary_bg: Color32::from_rgb(62, 42, 20),
                success: Color32::from_rgb(92, 214, 164),
                success_bg: Color32::from_rgb(24, 54, 42),
                warning: Color32::from_rgb(245, 190, 88),
                warning_bg: Color32::from_rgb(62, 46, 22),
                danger: Color32::from_rgb(255, 132, 132),
                danger_bg: Color32::from_rgb(76, 26, 28),
                teal: Color32::from_rgb(94, 212, 200),
                teal_bg: Color32::from_rgb(20, 52, 52),
            },
            // Emerald Fel — dark forest slate + emerald green
            DarkPalette::Emerald => Palette {
                bg_base: Color32::from_rgb(11, 19, 16),
                bg_sidebar: Color32::from_rgb(16, 26, 22),
                bg_card: Color32::from_rgb(21, 34, 29),
                bg_card_alt: Color32::from_rgb(29, 46, 39),
                bg_hover: Color32::from_rgb(35, 56, 48),
                bg_input: Color32::from_rgb(13, 22, 18),
                stroke_subtle: Color32::from_rgb(39, 63, 53),
                stroke_strong: Color32::from_rgb(56, 92, 77),
                text_primary: Color32::from_rgb(238, 248, 244),
                text_secondary: Color32::from_rgb(174, 204, 192),
                text_muted: Color32::from_rgb(122, 154, 140),
                primary: Color32::from_rgb(92, 214, 164),         // #5CD6A4
                primary_solid: Color32::from_rgb(38, 138, 100),   // #268A64
                primary_bg: Color32::from_rgb(22, 58, 44),
                primary_ink: Color32::WHITE,
                secondary: Color32::from_rgb(119, 195, 236),
                secondary_bg: Color32::from_rgb(22, 48, 62),
                success: Color32::from_rgb(116, 232, 174),
                success_bg: Color32::from_rgb(22, 58, 44),
                warning: Color32::from_rgb(240, 182, 78),
                warning_bg: Color32::from_rgb(59, 45, 23),
                danger: Color32::from_rgb(245, 141, 134),
                danger_bg: Color32::from_rgb(64, 30, 28),
                teal: Color32::from_rgb(94, 212, 200),
                teal_bg: Color32::from_rgb(20, 52, 52),
            },
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_base: Color32,
    pub bg_sidebar: Color32,
    pub bg_card: Color32,
    pub bg_card_alt: Color32,
    pub bg_hover: Color32,
    pub bg_input: Color32,
    pub stroke_subtle: Color32,
    pub stroke_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub primary: Color32,
    pub primary_solid: Color32,
    pub primary_bg: Color32,
    pub primary_ink: Color32,
    pub secondary: Color32,
    pub secondary_bg: Color32,
    pub success: Color32,
    pub success_bg: Color32,
    pub warning: Color32,
    pub warning_bg: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub teal: Color32,
    pub teal_bg: Color32,
}

pub fn apply_theme(ctx: &egui::Context, p: Palette) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = p.bg_base;
    visuals.panel_fill = p.bg_base;
    visuals.extreme_bg_color = p.bg_input;
    visuals.faint_bg_color = p.bg_card;
    visuals.window_corner_radius = CornerRadius::same(16);
    visuals.menu_corner_radius = CornerRadius::same(12);
    visuals.window_stroke = Stroke::new(1.0_f32, p.stroke_strong);

    visuals.widgets.noninteractive.bg_fill = p.bg_card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.stroke_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);

    visuals.widgets.inactive.bg_fill = p.bg_card_alt;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.stroke_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);

    visuals.widgets.hovered.bg_fill = p.bg_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.primary);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);

    visuals.widgets.active.bg_fill = p.primary_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.primary);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);

    visuals.selection.bg_fill =
        Color32::from_rgba_unmultiplied(p.primary.r(), p.primary.g(), p.primary.b(), 64);
    visuals.selection.stroke = Stroke::new(1.0_f32, p.primary);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.scroll.bar_width = 7.0;
    ctx.set_style(style);
}

pub fn card_frame(p: Palette) -> Frame {
    Frame::new()
        .fill(p.bg_card)
        .stroke(Stroke::new(1.0_f32, p.stroke_subtle))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(Margin::same(14))
}

pub fn compact_card_frame(p: Palette) -> Frame {
    Frame::new()
        .fill(p.bg_card)
        .stroke(Stroke::new(1.0_f32, p.stroke_subtle))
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

pub fn pill_button(ui: &mut Ui, p: Palette, label: &str, primary: bool, enabled: bool) -> Response {
    let (fill, stroke, text_col) = if !enabled {
        (p.bg_card_alt, p.stroke_subtle, p.text_muted)
    } else if primary {
        (p.primary_solid, p.primary, p.primary_ink)
    } else {
        (p.bg_card_alt, p.stroke_strong, p.text_primary)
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
    p: Palette,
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
                .color(if enabled { fg } else { p.text_muted }),
        )
        .fill(if enabled { bg } else { p.bg_card_alt })
        .stroke(Stroke::new(
            1.0_f32,
            if enabled { border } else { p.stroke_subtle },
        ))
        .corner_radius(CornerRadius::same(99))
        .min_size(Vec2::new(0.0, 28.0)),
    )
}

pub fn palette_swatch_button(
    ui: &mut Ui,
    active_pal: Palette,
    choice: DarkPalette,
    selected: bool,
) -> Response {
    let c = choice.colors();
    let desired = Vec2::new(152.0, 44.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = resp.hovered();

    let fill = if selected {
        c.primary_bg
    } else if hovered {
        active_pal.bg_hover
    } else {
        active_pal.bg_card_alt
    };
    let stroke = if selected {
        Stroke::new(1.5_f32, c.primary)
    } else {
        Stroke::new(1.0_f32, active_pal.stroke_subtle)
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(12), fill);
    painter.rect_stroke(rect, CornerRadius::same(12), stroke, StrokeKind::Inside);

    // Dual color swatch dots (primary + secondary)
    let dot1 = Pos2::new(rect.left() + 18.0, rect.center().y);
    let dot2 = Pos2::new(rect.left() + 31.0, rect.center().y);
    painter.circle_filled(dot1, 6.0, c.primary);
    painter.circle_filled(dot2, 5.0, c.secondary);

    painter.text(
        Pos2::new(rect.left() + 45.0, rect.center().y),
        Align2::LEFT_CENTER,
        choice.label(),
        FontId::proportional(12.5),
        if selected {
            active_pal.text_primary
        } else {
            active_pal.text_secondary
        },
    );

    resp
}

pub fn capsule_toggle(ui: &mut Ui, p: Palette, on: &mut bool) -> Response {
    let size = Vec2::new(42.0, 23.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let painter = ui.painter();
    let bg = if *on {
        p.primary_solid
    } else {
        p.bg_card_alt
    };
    painter.rect_filled(rect, CornerRadius::same(99), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(99),
        Stroke::new(1.0_f32, if *on { p.primary } else { p.stroke_strong }),
        StrokeKind::Inside,
    );
    let radius = rect.height() * 0.5 - 3.0;
    let cx = egui::lerp((rect.left() + radius + 3.0)..=(rect.right() - radius - 3.0), t);
    painter.circle_filled(Pos2::new(cx, rect.center().y), radius, Color32::WHITE);
    resp
}

pub fn nav_item(
    ui: &mut Ui,
    pal: Palette,
    label: &str,
    badge: Option<usize>,
    active: bool,
    icon_kind: u8,
) -> Response {
    let desired = Vec2::new(ui.available_width(), 38.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = resp.hovered();

    let fill = if active {
        pal.primary_bg
    } else if hovered {
        pal.bg_card_alt
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(pal.primary.r(), pal.primary.g(), pal.primary.b(), 120),
        )
    } else {
        Stroke::NONE
    };

    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), fill);
    if stroke != Stroke::NONE {
        p.rect_stroke(rect, CornerRadius::same(12), stroke, StrokeKind::Inside);
    }

    let icon_col = if active { pal.primary } else { pal.text_secondary };
    let icon_center = Pos2::new(rect.left() + 20.0, rect.center().y);
    paint_nav_icon(p, icon_center, icon_kind, icon_col);

    p.text(
        Pos2::new(rect.left() + 38.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.5),
        if active {
            pal.text_primary
        } else {
            pal.text_secondary
        },
    );

    if let Some(count) = badge.filter(|&c| c > 0) {
        let badge_text = count.to_string();
        let b_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 20.0, rect.center().y),
            Vec2::new(24.0, 18.0),
        );
        p.rect_filled(b_rect, CornerRadius::same(99), pal.warning_bg);
        p.rect_stroke(
            b_rect,
            CornerRadius::same(99),
            Stroke::new(1.0_f32, pal.warning),
            StrokeKind::Inside,
        );
        p.text(
            b_rect.center(),
            Align2::CENTER_CENTER,
            badge_text,
            FontId::proportional(10.5),
            pal.warning,
        );
    }

    resp
}

fn paint_nav_icon(p: &egui::Painter, c: Pos2, kind: u8, col: Color32) {
    let s = Stroke::new(1.6_f32, col);
    match kind {
        0 => {
            let r = Rect::from_center_size(c, Vec2::new(12.0, 11.0));
            p.rect_stroke(r, CornerRadius::same(2), s, StrokeKind::Inside);
            p.line_segment(
                [Pos2::new(r.left(), c.y - 1.0), Pos2::new(r.right(), c.y - 1.0)],
                s,
            );
            p.line_segment([Pos2::new(c.x, c.y - 1.0), Pos2::new(c.x, r.bottom())], s);
        }
        1 => {
            p.circle_stroke(Pos2::new(c.x - 1.5, c.y - 1.5), 4.8, s);
            p.line_segment(
                [Pos2::new(c.x + 2.0, c.y + 2.0), Pos2::new(c.x + 6.0, c.y + 6.0)],
                s,
            );
        }
        2 => {
            p.line_segment([Pos2::new(c.x, c.y - 6.0), Pos2::new(c.x, c.y + 2.5)], s);
            p.line_segment(
                [Pos2::new(c.x - 3.5, c.y - 0.5), Pos2::new(c.x, c.y + 3.0)],
                s,
            );
            p.line_segment(
                [Pos2::new(c.x + 3.5, c.y - 0.5), Pos2::new(c.x, c.y + 3.0)],
                s,
            );
            p.line_segment(
                [Pos2::new(c.x - 5.5, c.y + 5.5), Pos2::new(c.x + 5.5, c.y + 5.5)],
                s,
            );
        }
        _ => {
            p.line_segment(
                [Pos2::new(c.x - 6.0, c.y - 3.5), Pos2::new(c.x + 6.0, c.y - 3.5)],
                s,
            );
            p.circle_filled(Pos2::new(c.x - 2.0, c.y - 3.5), 2.3, col);
            p.line_segment(
                [Pos2::new(c.x - 6.0, c.y + 3.5), Pos2::new(c.x + 6.0, c.y + 3.5)],
                s,
            );
            p.circle_filled(Pos2::new(c.x + 2.5, c.y + 3.5), 2.3, col);
        }
    }
}

/// Paint the WoWForge rounded shield/W brand mark tinted with the active palette.
pub fn paint_brand_mark(ui: &mut Ui, pal: Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(34.0, 34.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(10), pal.primary_bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.5_f32, pal.primary),
        StrokeKind::Inside,
    );
    let c = rect.center();
    let s = Stroke::new(2.2_f32, pal.text_primary);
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
