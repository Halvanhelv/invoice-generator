//! Pixel comparison of two rendered pages with per-region statistics (visual regression).

use super::reader::Raster;

#[derive(Clone, Debug)]
pub struct RegionDiff {
    pub name: String,
    pub total: usize,
    pub differing: usize,
    pub max_delta: u8,
}

impl RegionDiff {
    pub fn ratio(&self) -> f64 {
        if self.total == 0 { 0.0 } else { self.differing as f64 / self.total as f64 }
    }
}

impl std::fmt::Display for RegionDiff {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:<22} {:>8} px  differing {:>7} ({:.3}%)  maxΔ {:>3}", self.name, self.total, self.differing, self.ratio() * 100.0, self.max_delta)
    }
}

/// (name, x0, y0, x1, y1) in points, top-left origin.
pub type Region = (&'static str, f64, f64, f64, f64);

pub const STATIC_REGIONS: [Region; 9] = [
    ("Sender header", 20.0, 40.0, 320.0, 80.0),
    ("From", 20.0, 110.0, 300.0, 235.0),
    ("To", 302.0, 110.0, 577.0, 205.0),
    ("Payment details", 20.0, 255.0, 580.0, 435.0),
    ("Table header", 20.0, 450.0, 580.0, 494.0),
    ("Product text", 20.0, 494.0, 290.0, 520.0),
    ("Summary header", 385.0, 565.0, 575.0, 610.0),
    ("Summary labels", 385.0, 606.0, 445.0, 666.0),
    ("Page number", 520.0, 795.0, 580.0, 815.0),
];

pub const DYNAMIC_REGIONS: [Region; 5] = [
    ("Invoice number", 400.0, 15.0, 575.0, 65.0),
    ("Issue/Due dates", 400.0, 58.0, 575.0, 93.0),
    ("Service period", 20.0, 529.0, 220.0, 545.0),
    ("Line values", 290.0, 512.0, 575.0, 534.0),
    ("Summary values", 450.0, 606.0, 575.0, 666.0),
];

/// A pixel differs when any channel differs by more than `tolerance`.
pub fn compare(a: &Raster, b: &Raster, regions: &[Region], tolerance: u8) -> Option<(Vec<RegionDiff>, RegionDiff, Raster)> {
    if a.width != b.width || a.height != b.height {
        return None;
    }
    let n = a.width * a.height;
    let mut delta = vec![0u8; n];
    let mut img = vec![255u8; n * 4];
    for i in 0..n {
        let o = i * 4;
        let d = (0..3).map(|c| (a.rgba[o + c] as i32 - b.rgba[o + c] as i32).unsigned_abs() as u8).max().unwrap();
        delta[i] = d;
        if d > tolerance {
            img[o..o + 3].copy_from_slice(&[230, 20, 20]);
        } else {
            let lum = 155 + (a.rgba[o] as u32 * 100 / 255) as u8;
            img[o..o + 3].copy_from_slice(&[lum, lum, lum]);
        }
    }
    let stats = |name: &str, x0: f64, y0: f64, x1: f64, y1: f64| {
        let s = a.scale;
        let (px0, py0, px1, py1) = ((x0 * s) as usize, (y0 * s) as usize, ((x1 * s) as usize).min(a.width), ((y1 * s) as usize).min(a.height));
        let (mut total, mut differing, mut max_delta) = (0, 0, 0u8);
        for y in py0..py1 {
            for x in px0..px1 {
                let d = delta[y * a.width + x];
                total += 1;
                if d > tolerance {
                    differing += 1;
                }
                max_delta = max_delta.max(d);
            }
        }
        RegionDiff { name: name.to_string(), total, differing, max_delta }
    };
    let per: Vec<RegionDiff> = regions.iter().map(|r| stats(r.0, r.1, r.2, r.3, r.4)).collect();
    let overall = stats("Whole page", 0.0, 0.0, a.width as f64 / a.scale, a.height as f64 / a.scale);
    Some((per, overall, Raster { width: a.width, height: a.height, scale: a.scale, rgba: img }))
}
