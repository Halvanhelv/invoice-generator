//! Draws a `Layout` into a one-page PDF with krilla: real text with embedded font subsets
//! and ToUnicode maps, vector shapes, no rasterization. Output bytes are deterministic.

use super::fonts::{FontSet, Weight};
use super::layout::{Corners, Layout, PAGE_HEIGHT, PAGE_WIDTH, Rgb, Shape};
use krilla::Document;
use krilla::geom::{PathBuilder, Point};
use krilla::metadata::Metadata;
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{Fill, FillRule};
use krilla::text::{GlyphId, KrillaGlyph};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("The PDF could not be written: {0}")]
pub struct RenderError(pub String);

fn fill(c: Rgb) -> Fill {
    Fill { paint: krilla::color::rgb::Color::new(c.0, c.1, c.2).into(), opacity: NormalizedF32::ONE, rule: FillRule::NonZero }
}

pub struct PdfInfo {
    pub title: String,
    pub author: String,
}

pub fn render(layout: &Layout, fonts: &FontSet, info: &PdfInfo) -> Result<Vec<u8>, RenderError> {
    let mut document = Document::new();
    document.set_metadata(
        Metadata::new().title(info.title.clone()).authors(vec![info.author.clone()]).creator("Invoice Generator".into()),
    );
    {
        let settings = PageSettings::from_wh(PAGE_WIDTH, PAGE_HEIGHT).ok_or_else(|| RenderError("invalid page size".into()))?;
        let mut page = document.start_page_with(settings);
        let mut surface = page.surface();
        for shape in &layout.shapes {
            match shape {
                Shape::Rect { x, y, w, h, radius, corners, color } => {
                    if let Some(path) = rounded_rect(*x, *y, *w, *h, *radius, *corners) {
                        surface.set_fill(Some(fill(*color)));
                        surface.draw_path(&path);
                    }
                }
                Shape::BarChartIcon { x, baseline, size, color } => {
                    if let Some(path) = bar_chart_icon(*x, *baseline, *size) {
                        surface.set_fill(Some(fill(*color)));
                        surface.draw_path(&path);
                    }
                }
            }
        }
        for t in &layout.texts {
            draw_text_line(&mut surface, fonts, &t.text, t.weight, t.size, t.color, t.x, t.baseline);
        }
        surface.finish();
        page.finish();
    }
    document.finish().map_err(|e| RenderError(format!("{e:?}")))
}

#[allow(clippy::too_many_arguments)]
pub fn draw_text_line(surface: &mut krilla::surface::Surface, fonts: &FontSet, text: &str, weight: Weight, size: f32, color: Rgb, x: f32, baseline: f32) {
    if text.is_empty() {
        return;
    }
    let glyphs: Vec<KrillaGlyph> = fonts
        .shape(text, weight)
        .into_iter()
        .map(|g| KrillaGlyph {
            glyph_id: GlyphId::new(g.glyph_id),
            text_range: g.cluster,
            x_advance: g.x_advance,
            x_offset: g.x_offset,
            y_offset: -g.y_offset,
            y_advance: 0.0,
            location: None,
        })
        .collect();
    surface.set_fill(Some(fill(color)));
    surface.draw_glyphs(Point::from_xy(x, baseline), &glyphs, fonts.face(weight).krilla_font(), text, size, false);
}

const KAPPA: f32 = 0.552_284_8;

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32, c: Corners) -> Option<krilla::geom::Path> {
    let (tl, tr, bl, br) = (
        if c.top_left { r } else { 0.0 },
        if c.top_right { r } else { 0.0 },
        if c.bottom_left { r } else { 0.0 },
        if c.bottom_right { r } else { 0.0 },
    );
    let (x1, y1) = (x + w, y + h);
    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x1 - tr, y);
    if tr > 0.0 {
        pb.cubic_to(x1 - tr + tr * KAPPA, y, x1, y + tr - tr * KAPPA, x1, y + tr);
    }
    pb.line_to(x1, y1 - br);
    if br > 0.0 {
        pb.cubic_to(x1, y1 - br + br * KAPPA, x1 - br + br * KAPPA, y1, x1 - br, y1);
    }
    pb.line_to(x + bl, y1);
    if bl > 0.0 {
        pb.cubic_to(x + bl - bl * KAPPA, y1, x, y1 - bl + bl * KAPPA, x, y1 - bl);
    }
    pb.line_to(x, y + tl);
    if tl > 0.0 {
        pb.cubic_to(x, y + tl - tl * KAPPA, x + tl - tl * KAPPA, y, x + tl, y);
    }
    pb.close();
    pb.finish()
}

/// Font Awesome 4.7 "bar-chart" (U+F080) outline in font units (1792/em), SIL OFL 1.1.
const BAR_CHART: [&[(f32, f32)]; 5] = [
    &[(640.0, 640.0), (640.0, 128.0), (384.0, 128.0), (384.0, 640.0)],
    &[(1024.0, 1152.0), (1024.0, 128.0), (768.0, 128.0), (768.0, 1152.0)],
    &[(2048.0, 0.0), (2048.0, -128.0), (0.0, -128.0), (0.0, 1408.0), (128.0, 1408.0), (128.0, 0.0)],
    &[(1408.0, 896.0), (1408.0, 128.0), (1152.0, 128.0), (1152.0, 896.0)],
    &[(1792.0, 1280.0), (1792.0, 128.0), (1536.0, 128.0), (1536.0, 1280.0)],
];

fn bar_chart_icon(x: f32, baseline: f32, size: f32) -> Option<krilla::geom::Path> {
    let s = size / 1792.0;
    let mut pb = PathBuilder::new();
    for poly in BAR_CHART {
        for (i, (gx, gy)) in poly.iter().enumerate() {
            let (px, py) = (x + gx * s, baseline - gy * s);
            if i == 0 { pb.move_to(px, py) } else { pb.line_to(px, py) }
        }
        pb.close();
    }
    pb.finish()
}
