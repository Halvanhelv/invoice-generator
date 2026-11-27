//! Live preview of the exact PDF the export would produce (same generator), shown as an image.

use egui::{Color32, TextureHandle, Vec2};

/// A rendered page in RGBA.
pub struct Page {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    /// Pixels per PDF point of the raster.
    pub scale: f32,
}

pub fn render(pdf: &[u8], pixels_per_point: f32) -> Result<Page, String> {
    let dpi = (72.0 * pixels_per_point).clamp(72.0, 300.0) as f64;
    let r = invoice_core::pdf::reader::rasterize(pdf, 0, dpi).map_err(|e| e.to_string())?;
    Ok(Page { width: r.width, height: r.height, rgba: r.rgba, scale: r.scale as f32 })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Fit {
    Page,
    Width,
    Zoom(f32),
}

pub struct Preview {
    texture: Option<TextureHandle>,
    pub pdf: Option<Vec<u8>>,
    page_points: Vec2,
    pub fit: Fit,
    /// The preview shows an older valid state because the form currently has errors.
    pub stale: bool,
    pub error: Option<String>,
}

impl Default for Preview {
    fn default() -> Self {
        Preview { texture: None, pdf: None, page_points: Vec2::new(594.96, 841.92), fit: Fit::Page, stale: false, error: None }
    }
}

impl Preview {
    pub fn set(&mut self, ctx: &egui::Context, pdf: Vec<u8>, page: Page) {
        let image = egui::ColorImage::from_rgba_unmultiplied([page.width, page.height], &page.rgba);
        self.page_points = Vec2::new(page.width as f32 / page.scale, page.height as f32 / page.scale);
        match &mut self.texture {
            Some(t) => t.set(image, egui::TextureOptions::LINEAR),
            None => self.texture = Some(ctx.load_texture("invoice-preview", image, egui::TextureOptions::LINEAR)),
        }
        self.pdf = Some(pdf);
        self.stale = false;
        self.error = None;
    }

    /// Back to the empty state ("appears as soon as the amount is valid").
    pub fn clear(&mut self) {
        self.texture = None;
        self.pdf = None;
        self.stale = false;
        self.error = None;
    }

    pub fn zoom(&self, available: Vec2) -> f32 {
        match self.fit {
            Fit::Page => (available.x / self.page_points.x).min(available.y / self.page_points.y),
            Fit::Width => available.x / self.page_points.x,
            Fit::Zoom(z) => z,
        }
        .clamp(0.2, 6.0)
    }

    pub fn zoom_by(&mut self, available: Vec2, factor: f32) {
        self.fit = Fit::Zoom((self.zoom(available) * factor).clamp(0.2, 6.0));
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        let available = ui.available_size() - Vec2::splat(24.0);
        let zoom = self.zoom(available);
        egui::ScrollArea::both().id_salt("preview-scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                match &self.texture {
                    Some(t) => {
                        let size = self.page_points * zoom;
                        // The document keeps its light design in both app themes.
                        let frame = egui::Frame::new().fill(Color32::WHITE).stroke(egui::Stroke::new(1.0, Color32::from_gray(180))).shadow(egui::epaint::Shadow {
                            offset: [0, 2],
                            blur: 10,
                            spread: 0,
                            color: Color32::from_black_alpha(40),
                        });
                        frame.show(ui, |ui| {
                            let image = egui::Image::new((t.id(), size)).alt_text("Invoice preview");
                            if self.stale {
                                ui.add(image.tint(Color32::from_white_alpha(140)));
                            } else {
                                ui.add(image);
                            }
                        });
                    }
                    None => {
                        ui.add_space(80.0);
                        ui.add(egui::Label::new(egui::RichText::new("The preview appears here as soon as the amount is valid.").weak()).wrap());
                    }
                }
            });
        });
    }
}
