//! UI kit: cards, labelled fields, buttons, badges, callouts and small system helpers.

use egui::{Color32, CornerRadius, Margin, RichText, Sense, Stroke, Ui, Vec2};
use invoice_core::dates::CalendarDate;
use invoice_core::validation::{Issue, Severity};
use std::path::Path;

use crate::theme::{Palette, palette};

// ------------------------------------------------------------------ containers

/// A white (or dark) rounded card with a hairline border.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = palette(ui);
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn card_title(ui: &mut Ui, title: &str, subtitle: Option<&str>) {
    ui.label(RichText::new(title).size(15.5).strong().color(palette(ui).text));
    if let Some(s) = subtitle {
        ui.add_space(-6.0);
        ui.label(RichText::new(s).size(12.5).color(palette(ui).secondary));
    }
    ui.add_space(4.0);
}

pub fn page_title(ui: &mut Ui, title: &str, subtitle: Option<&str>) {
    ui.label(RichText::new(title).size(24.0).strong().color(palette(ui).text));
    if let Some(s) = subtitle {
        ui.label(RichText::new(s).color(palette(ui).secondary));
    }
    ui.add_space(6.0);
}

pub fn secondary(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(12.5).color(palette(ui).secondary));
}

// ------------------------------------------------------------------ fields

/// Small caption above a field (also for combo boxes, so all inputs line up).
pub fn field_label(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).size(12.5).color(palette(ui).secondary));
    ui.add_space(-6.0);
}

fn input(value: &mut String, multiline: bool, rows: usize) -> egui::TextEdit<'_> {
    let t = if multiline { egui::TextEdit::multiline(value).desired_rows(rows) } else { egui::TextEdit::singleline(value) };
    t.margin(Margin::symmetric(10, 8)).desired_width(f32::INFINITY)
}

/// Label above a full-width single-line input.
pub fn text_field(ui: &mut Ui, label: &str, value: &mut String) -> egui::Response {
    text_field_with(ui, label, value, "", false)
}

pub fn text_field_with(ui: &mut Ui, label: &str, value: &mut String, hint: &str, monospace: bool) -> egui::Response {
    ui.vertical(|ui| {
        field_label(ui, label);
        let mut t = input(value, false, 1).hint_text(hint);
        if monospace {
            t = t.font(egui::TextStyle::Monospace);
        }
        let r = ui.add(t);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, label));
        r
    })
    .inner
}

pub fn multiline_field(ui: &mut Ui, label: &str, value: &mut String, rows: usize) -> egui::Response {
    ui.vertical(|ui| {
        field_label(ui, label);
        let r = ui.add(input(value, true, rows));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, label));
        r
    })
    .inner
}

/// Two fields side by side.
pub fn two_columns(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    ui.columns(2, |c| {
        left(&mut c[0]);
        right(&mut c[1]);
    });
}

/// A `YYYY-MM-DD` date field with label and an "auto / reset" tag.
/// Returns (new date if entered, reset clicked).
pub fn date_field(ui: &mut Ui, label: &str, value: CalendarDate, buffer: &mut String, overridden: bool) -> (Option<CalendarDate>, bool) {
    let mut reset = false;
    let out = ui
        .vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).size(12.5).color(palette(ui).secondary));
                if overridden {
                    if ui.add(egui::Button::new(RichText::new("↺ auto").size(11.5)).small().frame(false)).on_hover_text("Restore the automatic date").clicked() {
                        reset = true;
                    }
                } else {
                    ui.label(RichText::new("auto").size(11.0).color(palette(ui).secondary.gamma_multiply(0.8)));
                }
            });
            ui.add_space(-6.0);
            let id = egui::Id::new(("date", label));
            if !ui.memory(|m| m.has_focus(id)) {
                *buffer = value.iso();
            }
            let r = ui.add(input(buffer, false, 1).id(id).hint_text("YYYY-MM-DD"));
            // Parsed after the edit, so the text typed in this frame is what reaches the draft
            // (generating right after typing must use the new date).
            let parsed = CalendarDate::parse_iso(buffer.trim());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, label));
            if parsed.is_none() && !buffer.trim().is_empty() {
                ui.label(RichText::new("Use the format YYYY-MM-DD").size(11.5).color(palette(ui).danger));
            }
            match parsed {
                Some(d) if d != value => Some(d),
                _ => None,
            }
        })
        .inner;
    (out, reset)
}

// ------------------------------------------------------------------ buttons and badges

pub fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> egui::Response {
    let p = palette(ui);
    let fill = if enabled { p.accent } else { p.accent.gamma_multiply(0.45) };
    let b = egui::Button::new(RichText::new(text).strong().color(p.on_accent))
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::new(0.0, 36.0));
    ui.add_enabled(enabled, b)
}

pub fn secondary_button(ui: &mut Ui, text: &str, enabled: bool) -> egui::Response {
    let p = palette(ui);
    let b = egui::Button::new(RichText::new(text).color(p.text))
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.input_border))
        .corner_radius(CornerRadius::same(8))
        .min_size(Vec2::new(0.0, 36.0));
    ui.add_enabled(enabled, b)
}

pub fn danger_button(ui: &mut Ui, text: &str) -> egui::Response {
    let p = palette(ui);
    ui.add(
        egui::Button::new(RichText::new(text).strong().color(Color32::WHITE))
            .fill(p.danger)
            .corner_radius(CornerRadius::same(8))
            .min_size(Vec2::new(0.0, 36.0)),
    )
}

/// A quiet text-like button for secondary actions.
/// A small "×" drawn with two strokes (the font has no reliable glyph for it).
pub fn close_button(ui: &mut Ui, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
    let label = label.to_string();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.clone()));
    let p = crate::theme::palette(ui);
    if response.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), p.hover);
    }
    let c = rect.center();
    let d = 4.5;
    let stroke = Stroke::new(1.6, if response.hovered() { p.text } else { p.secondary });
    ui.painter().line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], stroke);
    ui.painter().line_segment([c + egui::vec2(-d, d), c + egui::vec2(d, -d)], stroke);
    response.on_hover_text(label)
}

pub fn link_button(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).color(palette(ui).accent)).frame(false))
}

pub fn badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.label(RichText::new(text).size(11.5).strong().color(fg));
    });
}

pub fn status_badge(ui: &mut Ui, status: invoice_core::model::InvoiceStatus) {
    use invoice_core::model::InvoiceStatus::*;
    let p = palette(ui);
    let (fg, bg) = match status {
        Paid => (p.success, p.success_soft),
        Sent | EmailPrepared => (p.accent, p.accent_soft),
        Generated | Draft => (p.warning, p.warning_soft),
        Archived => (p.secondary, p.hover),
    };
    badge(ui, status.title(), fg, bg);
}

#[derive(Clone, Copy)]
pub enum Tone {
    Info,
    Success,
    Warning,
    Danger,
}

/// A tinted message box.
pub fn callout(ui: &mut Ui, tone: Tone, text: &str) {
    callout_with(ui, tone, |ui| {
        ui.label(RichText::new(text).color(tone_colors(palette(ui), tone).0));
    });
}

pub fn callout_with(ui: &mut Ui, tone: Tone, add: impl FnOnce(&mut Ui)) {
    let p = palette(ui);
    let (_, bg) = tone_colors(p, tone);
    egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

fn tone_colors(p: Palette, tone: Tone) -> (Color32, Color32) {
    match tone {
        Tone::Info => (p.accent, p.accent_soft),
        Tone::Success => (p.success, p.success_soft),
        Tone::Warning => (p.warning, p.warning_soft),
        Tone::Danger => (p.danger, p.danger_soft),
    }
}

pub fn issues(ui: &mut Ui, issues: &[Issue]) {
    for i in issues {
        let tone = match i.severity {
            Severity::Error => Tone::Danger,
            Severity::NeedsConfirmation | Severity::Warning => Tone::Warning,
        };
        callout(ui, tone, &i.message);
    }
}

/// Sidebar navigation row.
pub fn nav_item(ui: &mut Ui, label: &str, hint: &str, selected: bool) -> egui::Response {
    let p = palette(ui);
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let fill = if selected { p.accent_soft } else if r.hovered() { p.hover } else { Color32::TRANSPARENT };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    let color = if selected { p.accent } else { p.text };
    ui.painter().text(rect.left_center() + Vec2::new(12.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), color);
    ui.painter().text(rect.right_center() - Vec2::new(12.0, 0.0), egui::Align2::RIGHT_CENTER, hint, egui::FontId::proportional(12.0), p.secondary);
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, label));
    r
}

/// Segmented control (tabs).
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = palette(ui);
    let mut changed = false;
    egui::Frame::new().fill(p.hover).corner_radius(CornerRadius::same(9)).inner_margin(Margin::same(3)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal(|ui| {
            for (v, label) in options {
                let sel = *value == *v;
                let b = egui::Button::new(RichText::new(*label).color(if sel { p.text } else { p.secondary }))
                    .fill(if sel { p.card } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(7))
                    .min_size(Vec2::new(0.0, 28.0));
                if ui.add(b).clicked() && !sel {
                    *value = *v;
                    changed = true;
                }
            }
        });
    });
    changed
}

pub fn key_value(ui: &mut Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(96.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(96.0);
            ui.label(RichText::new(key).size(12.5).color(palette(ui).secondary));
        });
        ui.add(egui::Label::new(value).truncate());
    });
}

// ------------------------------------------------------------------ dialogs and system

pub fn modal(ctx: &egui::Context, id: &str, add: impl FnOnce(&mut Ui)) {
    modal_sized(ctx, id, 480.0, add);
}

pub fn modal_sized(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut Ui)) {
    let width = width.min(ctx.content_rect().width() - 96.0).max(320.0);
    egui::Modal::new(egui::Id::new(("modal", id))).frame(modal_frame(ctx)).show(ctx, |ui| {
        ui.set_width(width);
        add(ui);
    });
}

fn modal_frame(ctx: &egui::Context) -> egui::Frame {
    let style = ctx.style_of(ctx.theme());
    let p = if style.visuals.dark_mode { crate::theme::DARK } else { crate::theme::LIGHT };
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(24))
        .shadow(style.visuals.window_shadow)
}

/// Opens a file, folder or URL with the system's default application.
pub fn open_path(path: &Path) {
    let opener = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    if let Err(e) = std::process::Command::new(opener).arg(path).spawn() {
        log::warn!("could not open a path: {e}");
    }
}

/// Shows a file in Finder (macOS) or its folder in the file manager (Linux).
pub fn reveal(path: &Path) {
    if cfg!(target_os = "macos") {
        let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(path).spawn();
    } else {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        open_path(dir);
    }
}

pub fn pick_folder(start: &str) -> Option<std::path::PathBuf> {
    let mut d = rfd::FileDialog::new();
    if !start.is_empty() {
        d = d.set_directory(start);
    }
    d.pick_folder()
}
