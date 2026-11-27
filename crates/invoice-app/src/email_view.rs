//! How the final email will look: headers, plain-text body and the attachment.

use crate::{theme, widgets};
use egui::{RichText, Ui};

pub struct EmailView<'a> {
    pub from: &'a str,
    pub to: &'a [String],
    pub cc: &'a [String],
    pub bcc: &'a [String],
    pub subject: &'a str,
    pub body: &'a str,
    pub attachment: &'a str,
    pub attachment_size: Option<u64>,
}

fn size_text(bytes: u64) -> String {
    if bytes >= 1024 * 1024 { format!("{:.1} MB", bytes as f64 / 1_048_576.0) } else { format!("{} KB", bytes.div_ceil(1024)) }
}

pub fn show(ui: &mut Ui, v: &EmailView, max_body_height: f32) {
    let p = theme::palette(ui);
    egui::Frame::new().fill(p.input).stroke(egui::Stroke::new(1.0, p.border)).corner_radius(egui::CornerRadius::same(10)).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let row = |ui: &mut Ui, k: &str, val: &str| {
            ui.horizontal(|ui| {
                ui.add_sized([64.0, 18.0], egui::Label::new(RichText::new(k).color(p.secondary)));
                ui.add(egui::Label::new(RichText::new(val).color(p.text)).truncate());
            });
        };
        row(ui, "From", if v.from.trim().is_empty() { "mail app default account" } else { v.from });
        row(ui, "To", &v.to.join(", "));
        if !v.cc.is_empty() {
            row(ui, "Cc", &v.cc.join(", "));
        }
        if !v.bcc.is_empty() {
            row(ui, "Bcc", &v.bcc.join(", "));
        }
        row(ui, "Subject", v.subject);
        ui.separator();
        egui::ScrollArea::vertical().id_salt("email-body").max_height(max_body_height).auto_shrink([false, true]).show(ui, |ui| {
            let body = egui::Label::new(RichText::new(v.body).color(p.text)).wrap();
            ui.add(body).widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, "Email body"));
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let label = match v.attachment_size {
                Some(s) => format!("PDF  {} · {}", v.attachment, size_text(s)),
                None => format!("PDF  {}", v.attachment),
            };
            widgets::badge(ui, &label, p.accent, p.accent_soft);
        });
    });
}
