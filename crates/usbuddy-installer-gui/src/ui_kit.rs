//! Design tokens and reusable high-craft UI primitives for the USBuddy
//! installer GUI. Keeps typography, spacing, pill badges, cards, rows, and
//! button hierarchy consistent across every screen.

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame,
    Layout, Margin, Response, RichText, Sense, Stroke, TextStyle, Ui, Vec2, Visuals,
};

// --------------------------------------------------------------------
// Color palette (calm dark slate + high-contrast typography)
// --------------------------------------------------------------------

pub const BG_CANVAS: Color32 = Color32::from_rgb(0x0B, 0x0F, 0x17);
pub const BG_RAIL: Color32 = Color32::from_rgb(0x0F, 0x14, 0x1E);
pub const BG_CARD: Color32 = Color32::from_rgb(0x14, 0x1B, 0x26);
pub const BG_ROW: Color32 = Color32::from_rgb(0x18, 0x21, 0x30);
pub const BG_ROW_SELECTED: Color32 = Color32::from_rgb(0x16, 0x27, 0x3F);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x0D, 0x12, 0x1B);

pub const BORDER: Color32 = Color32::from_rgb(0x23, 0x2E, 0x42);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x33, 0x41, 0x55);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF1, 0xF5, 0xF9);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x94, 0xA3, 0xB8);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x64, 0x74, 0x8B);

pub const ACCENT: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);
pub const ACCENT_LIGHT: Color32 = Color32::from_rgb(0x60, 0xA5, 0xFA);
pub const ACCENT_BG: Color32 = Color32::from_rgba_premultiplied(24, 48, 84, 255);

pub const SUCCESS: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
pub const SUCCESS_BG: Color32 = Color32::from_rgba_premultiplied(16, 52, 42, 255);

pub const WARNING: Color32 = Color32::from_rgb(0xFB, 0xBF, 0x24);
pub const WARNING_BG: Color32 = Color32::from_rgba_premultiplied(56, 44, 18, 255);

pub const DANGER: Color32 = Color32::from_rgb(0xF8, 0x71, 0x71);
pub const DANGER_BG: Color32 = Color32::from_rgba_premultiplied(60, 24, 28, 255);

pub const PURPLE: Color32 = Color32::from_rgb(0xC0, 0x84, 0xFC);
pub const PURPLE_BG: Color32 = Color32::from_rgba_premultiplied(46, 28, 68, 255);

pub const CHIP_BG: Color32 = Color32::from_rgb(0x1E, 0x29, 0x3B);

/// Bundled regular-weight DejaVu Sans gives crisp, solid legibility across all
/// platforms (replacing egui's spindly default Ubuntu-Light) and guarantees
/// native glyph coverage for ✓ ● ○ → ← × ▴ ▾.
const DEJAVU_SANS_TTF: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/DejaVuSans.ttf"
));

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "dejavu-sans".to_owned(),
        std::sync::Arc::new(FontData::from_static(DEJAVU_SANS_TTF)),
    );
    // Primary proportional font = DejaVu Sans (crisp regular weight).
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "dejavu-sans".to_owned());
    // Fallback for monospace glyphs.
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("dejavu-sans".to_owned());
    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_ROW;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.window_corner_radius = CornerRadius::same(12);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.weak_bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x1E, 0x29, 0x3B);
    visuals.widgets.inactive.weak_bg_fill = BG_ROW;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x28, 0x35, 0x4A);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x22, 0x2D, 0x40);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x47, 0x55, 0x69));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.weak_bg_fill = ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_LIGHT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.selection.bg_fill = ACCENT_BG;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.hyperlink_color = ACCENT_LIGHT;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.window_margin = Margin::same(0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.scroll.bar_width = 8.0;

    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(20.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.0, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.5, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.0, FontFamily::Monospace),
    );
    ctx.set_global_style(style);
}

// --------------------------------------------------------------------
// Layout containers
// --------------------------------------------------------------------

/// Clean surface card with optional subtitle and right-aligned header slot.
/// Clamps width to the available viewport (capped at 960px on ultrawide
/// screens so text stays comfortably scannable and never overflows).
pub fn section_card<R>(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    header_right: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    let outer_w = ui.available_width().max(240.0);
    // 20px left + 20px right margin + 2px stroke = 42px frame overhead.
    let inner_w = (outer_w - 42.0).max(198.0);
    Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(20, 16))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);

                // Header row: single-line title (left) + optional right-side badge/action,
                // followed by full-width wrapped subtitle so nothing ever collides.
                ui.allocate_ui_with_layout(
                    Vec2::new(inner_w, 24.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.label(RichText::new(title).size(15.0).strong().color(TEXT_PRIMARY));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            header_right(ui);
                        });
                    },
                );
                if let Some(sub) = subtitle {
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(RichText::new(sub).size(12.0).color(TEXT_SECONDARY))
                            .wrap(),
                    );
                }

                ui.add_space(12.0);
                body(ui)
            })
            .inner
        })
        .inner
}

/// Generously padded rounded row container for scannable lists (models, voice
/// packs, downloads). Replaces jagged `egui::Grid` tables.
pub fn list_row<R>(ui: &mut Ui, highlight: bool, body: impl FnOnce(&mut Ui) -> R) -> R {
    // 14px left + 14px right margin + 2px stroke = 30px frame overhead.
    let inner_w = (ui.available_width() - 30.0).max(180.0);
    let fill = if highlight { BG_ROW_SELECTED } else { BG_ROW };
    let stroke = if highlight {
        Stroke::new(1.0_f32, ACCENT)
    } else {
        Stroke::new(1.0_f32, Color32::from_rgb(0x20, 0x2A, 0x3C))
    };
    Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);
                body(ui)
            })
            .inner
        })
        .inner
}

// --------------------------------------------------------------------
// Badges & Chips
// --------------------------------------------------------------------

/// Soft-tinted rounded pill badge (Fit status, Installed, Role, Mode).
/// Uses `allocate_exact_size` + `painter` (never `Frame::show`) so it aligns
/// pixel-perfectly inside BOTH `left_to_right` and `right_to_left` layouts.
pub fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    let font_id = FontId::new(11.5, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font_id, fg);
    let pad_x = 9.0;
    let pad_y = 3.0;
    let desired = Vec2::new(
        galley.size().x + pad_x * 2.0,
        (galley.size().y + pad_y * 2.0).max(20.0),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(11),
            bg,
            Stroke::new(1.0_f32, fg.linear_multiply(0.4)),
            egui::StrokeKind::Inside,
        );
        let text_pos = rect.center() - galley.size() * 0.5;
        painter.galley(text_pos, galley, fg);
    }
    resp
}

/// Subtle micro-tag for model capabilities (`vision`, `code`, `reasoning`).
pub fn micro_chip(ui: &mut Ui, text: &str, fg: Color32) {
    let font_id = FontId::new(10.5, FontFamily::Proportional);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font_id, fg);
    let desired = Vec2::new(galley.size().x + 12.0, (galley.size().y + 4.0).max(17.0));
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(5), CHIP_BG);
        let text_pos = rect.center() - galley.size() * 0.5;
        painter.galley(text_pos, galley, fg);
    }
}

/// Selectable pill filter chip for category / role filters.
pub fn filter_chip(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let (fill, stroke, text_color) = if selected {
        (ACCENT_BG, Stroke::new(1.0_f32, ACCENT), ACCENT_LIGHT)
    } else {
        (BG_ROW, Stroke::new(1.0_f32, BORDER), TEXT_SECONDARY)
    };
    ui.add(
        egui::Button::new(RichText::new(label).size(12.0).color(text_color))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(14))
            .min_size(Vec2::new(0.0, 26.0)),
    )
}

// --------------------------------------------------------------------
// Buttons (clear visual hierarchy)
// --------------------------------------------------------------------

/// Primary call-to-action button (vibrant blue fill, white bold text).
pub fn primary_button(ui: &mut Ui, enabled: bool, label: &str) -> Response {
    let fill = if enabled {
        ACCENT
    } else {
        Color32::from_rgb(0x1E, 0x29, 0x3B)
    };
    let fg = if enabled { Color32::WHITE } else { TEXT_MUTED };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(13.0).strong().color(fg))
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(0.0, 34.0)),
    )
}

/// Secondary bordered action button.
pub fn secondary_button(ui: &mut Ui, enabled: bool, label: &str) -> Response {
    let fg = if enabled { TEXT_PRIMARY } else { TEXT_MUTED };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(13.0).color(fg))
            .fill(BG_ROW)
            .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(0.0, 34.0)),
    )
}

/// Compact inline action button for rows (`Download`, `Use`, `Install`).
pub fn row_action_button(ui: &mut Ui, enabled: bool, primary: bool, label: &str) -> Response {
    let (fill, stroke, fg) = if !enabled {
        (BG_INPUT, Stroke::new(1.0_f32, BORDER), TEXT_MUTED)
    } else if primary {
        (ACCENT_BG, Stroke::new(1.0_f32, ACCENT), ACCENT_LIGHT)
    } else {
        (CHIP_BG, Stroke::new(1.0_f32, BORDER_STRONG), TEXT_PRIMARY)
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).size(12.0).strong().color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(0.0, 28.0)),
    )
}

/// Subtle ghost icon button for cancel / remove (`×`).
pub fn ghost_remove_button(ui: &mut Ui, enabled: bool, hover: &str) -> Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new("×").size(14.0).color(TEXT_SECONDARY))
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(26.0, 26.0)),
    )
    .on_hover_text(hover)
}

/// Wizard step footer: optional left Back button, optional right Next CTA.
pub fn wizard_footer(
    ui: &mut Ui,
    back_label: Option<&str>,
    next_label: Option<(&str, bool)>,
) -> (bool, bool) {
    let mut go_back = false;
    let mut go_next = false;
    let width = ui.available_width().max(240.0);
    ui.add_space(14.0);
    ui.allocate_ui_with_layout(
        Vec2::new(width, 38.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            if let Some(back) = back_label
                && secondary_button(ui, true, back).clicked()
            {
                go_back = true;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some((next, enabled)) = next_label
                    && primary_button(ui, enabled, next).clicked()
                {
                    go_next = true;
                }
            });
        },
    );
    (go_back, go_next)
}

/// Clickable selectable mode card with clean border highlight & check indicator.
pub fn selectable_tile(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    width: f32,
    selected: bool,
    title: &str,
    badge_text: Option<&str>,
    summary: &str,
) -> Response {
    let fill = if selected { BG_ROW_SELECTED } else { BG_ROW };
    let stroke = if selected {
        Stroke::new(1.5_f32, ACCENT)
    } else {
        Stroke::new(1.0_f32, BORDER)
    };
    let clean_title = if badge_text.is_some() {
        title.trim_end_matches(" (Experimental)")
    } else {
        title
    };
    let frame_resp = Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_min_width(width);
                ui.set_max_width(width);
                ui.set_min_height(64.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(clean_title)
                            .size(13.5)
                            .strong()
                            .color(if selected { ACCENT_LIGHT } else { TEXT_PRIMARY }),
                    );
                    if let Some(b) = badge_text {
                        pill(ui, b, WARNING, WARNING_BG);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if selected {
                            ui.label(RichText::new("✓").size(13.5).strong().color(ACCENT_LIGHT));
                        }
                    });
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(RichText::new(summary).size(12.0).color(TEXT_SECONDARY))
                        .wrap(),
                );
            });
        });

    ui.interact(frame_resp.response.rect, egui::Id::new(id), Sense::click())
}
