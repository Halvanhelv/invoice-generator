//! Independent PDF reading with hayro: text layer with glyph positions, and rasterization.
//! Used by the verifier, the importer, the live preview and visual regression tests.

use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings,
    SoftMask, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, BezPath, Point, Rect};
use hayro::{RenderCache, RenderSettings};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    #[error("The file is not a readable PDF or is damaged.")]
    Unreadable,
    #[error("The PDF is password protected.")]
    Encrypted,
    #[error("The PDF has no pages.")]
    NoPages,
}

/// One glyph of the text layer: its Unicode text and origin (top-left page coordinates).
#[derive(Clone, Debug, PartialEq)]
pub struct TextGlyph {
    pub text: String,
    pub x: f64,
    pub baseline: f64,
    pub size: f64,
    pub invisible: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub x: f64,
    pub baseline: f64,
    pub glyphs: Vec<TextGlyph>,
}

#[derive(Clone, Debug)]
pub struct PageText {
    pub width: f64,
    pub height: f64,
    pub crop_equals_media: bool,
    pub glyphs: Vec<TextGlyph>,
}

#[derive(Clone, Debug)]
pub struct DocumentText {
    pub page_count: usize,
    pub pages: Vec<PageText>,
}

struct TextCollector {
    glyphs: Vec<TextGlyph>,
}

impl<'a> Device<'a> for TextCollector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        for g in run.glyphs() {
            let full = props.transform * g.transform();
            let origin = full * Point::new(0.0, 0.0);
            let up = full * Point::new(0.0, 1000.0);
            let size = ((up.x - origin.x).powi(2) + (up.y - origin.y).powi(2)).sqrt();
            let text = match g.as_unicode() {
                Some(hayro::hayro_interpret::hayro_cmap::BfString::Char(c)) => c.to_string(),
                Some(hayro::hayro_interpret::hayro_cmap::BfString::String(s)) => s,
                None => "\u{FFFD}".to_string(),
            };
            self.glyphs.push(TextGlyph { text, x: origin.x, baseline: origin.y, size, invisible: matches!(mode, DrawMode::Invisible) });
        }
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn load(data: &[u8]) -> Result<Pdf, ReadError> {
    if !data.starts_with(b"%PDF-") {
        return Err(ReadError::Unreadable);
    }
    Pdf::new(data.to_vec()).map_err(|e| {
        let s = format!("{e:?}");
        if s.contains("ncrypt") || s.contains("assword") { ReadError::Encrypted } else { ReadError::Unreadable }
    })
}

pub fn page_count(data: &[u8]) -> Result<usize, ReadError> {
    Ok(load(data)?.pages().len())
}

/// Extracts the text layer of every page with glyph origins in top-left page coordinates.
pub fn extract_text(data: &[u8]) -> Result<DocumentText, ReadError> {
    let pdf = load(data)?;
    let mut pages = Vec::new();
    let cache = InterpreterCache::new();
    for page in pdf.pages().iter() {
        let media = page.media_box();
        let crop = page.crop_box();
        let height = media.height();
        // PDF user space (bottom-left origin) → top-left page coordinates.
        let flip = Affine::new([1.0, 0.0, 0.0, -1.0, -media.x0, media.y1]);
        let mut ctx = Context::new(flip, Rect::new(0.0, 0.0, media.width(), height), &cache, page.xref(), InterpreterSettings::default());
        let mut device = TextCollector { glyphs: Vec::new() };
        interpret_page(page, &mut ctx, &mut device);
        pages.push(PageText {
            width: media.width(),
            height,
            crop_equals_media: (crop.x0 - media.x0).abs() < 0.01
                && (crop.y0 - media.y0).abs() < 0.01
                && (crop.x1 - media.x1).abs() < 0.01
                && (crop.y1 - media.y1).abs() < 0.01,
            glyphs: device.glyphs,
        });
    }
    if pages.is_empty() {
        return Err(ReadError::NoPages);
    }
    Ok(DocumentText { page_count: pages.len(), pages })
}

impl PageText {
    /// Concatenated text of glyphs whose origin lies inside the rectangle (top-left coordinates),
    /// ordered by baseline then x; lines separated by '\n'.
    pub fn text_in(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> String {
        let inside: Vec<TextGlyph> = self
            .glyphs
            .iter()
            .filter(|g| g.x >= x0 && g.x <= x1 && g.baseline >= y0 && g.baseline <= y1)
            .cloned()
            .collect();
        lines_from(inside).into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n")
    }

    /// All text grouped into lines (glyphs on the same baseline), top to bottom.
    pub fn lines(&self) -> Vec<TextLine> {
        lines_from(self.glyphs.clone())
    }

    pub fn full_text(&self) -> String {
        self.lines().into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n")
    }
}

fn lines_from(mut glyphs: Vec<TextGlyph>) -> Vec<TextLine> {
    glyphs.sort_by(|a, b| a.baseline.partial_cmp(&b.baseline).unwrap().then(a.x.partial_cmp(&b.x).unwrap()));
    let mut lines: Vec<Vec<TextGlyph>> = Vec::new();
    for g in glyphs {
        match lines.last_mut() {
            Some(line) if (line[0].baseline - g.baseline).abs() < 0.5 => line.push(g),
            _ => lines.push(vec![g]),
        }
    }
    lines
        .into_iter()
        .map(|mut line| {
            line.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap());
            let mut text = String::new();
            let mut prev: Option<&TextGlyph> = None;
            for g in &line {
                if let Some(p) = prev {
                    // Separate runs drawn far apart on one line (table cells) by a space.
                    let gap = g.x - p.x;
                    if gap > p.size * 1.25 && !p.text.ends_with(' ') && !g.text.starts_with(' ') {
                        text.push(' ');
                    }
                }
                text.push_str(&g.text);
                prev = Some(g);
            }
            TextLine { text: text.trim_end().to_string(), x: line[0].x, baseline: line[0].baseline, glyphs: line }
        })
        .collect()
}

/// RGBA8 raster (straight alpha over white) of one page.
#[derive(Clone, Debug)]
pub struct Raster {
    pub width: usize,
    pub height: usize,
    /// Pixels per PDF point.
    pub scale: f64,
    pub rgba: Vec<u8>,
}

pub fn rasterize(data: &[u8], page_index: usize, dpi: f64) -> Result<Raster, ReadError> {
    let pdf = load(data)?;
    let pages = pdf.pages();
    let page = pages.get(page_index).ok_or(ReadError::NoPages)?;
    let scale = (dpi / 72.0) as f32;
    let cache = RenderCache::new();
    let pixmap = hayro::render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &hayro::PixmapSettings { x_scale: scale, y_scale: scale, ..Default::default() },
    );
    let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let premul = pixmap.data_as_u8_slice();
    let mut rgba = Vec::with_capacity(premul.len());
    for px in premul.chunks_exact(4) {
        // Composite over white.
        let a = px[3] as u32;
        for c in 0..3 {
            rgba.push((px[c] as u32 + (255 - a)).min(255) as u8);
        }
        rgba.push(255);
    }
    Ok(Raster { width: w, height: h, scale: scale as f64, rgba })
}

impl Raster {
    pub fn gray(&self, x: usize, y: usize) -> u8 {
        let o = (y * self.width + x) * 4;
        ((self.rgba[o] as u32 + self.rgba[o + 1] as u32 + self.rgba[o + 2] as u32) / 3) as u8
    }

    pub fn write_png(&self, path: &std::path::Path) -> std::io::Result<()> {
        let file = std::fs::File::create(path)?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), self.width as u32, self.height as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(std::io::Error::other)?;
        w.write_image_data(&self.rgba).map_err(std::io::Error::other)
    }

    /// Ink centroid (points) and ink mass in a region (top-left coordinates, points).
    pub fn ink(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> (f64, f64, f64) {
        let (px0, py0) = ((x0 * self.scale).max(0.0) as usize, (y0 * self.scale).max(0.0) as usize);
        let (px1, py1) = (((x1 * self.scale) as usize).min(self.width), ((y1 * self.scale) as usize).min(self.height));
        let (mut m, mut sx, mut sy) = (0.0, 0.0, 0.0);
        for y in py0..py1 {
            for x in px0..px1 {
                let d = 255.0 - self.gray(x, y) as f64;
                m += d;
                sx += d * x as f64;
                sy += d * y as f64;
            }
        }
        if m == 0.0 { (0.0, 0.0, 0.0) } else { (sx / m / self.scale, sy / m / self.scale, m) }
    }
}
