//! Font resolution, shaping and measurement shared by the layout, renderer and verifier.

use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Bold,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FontError {
    #[error("Could not read the font file {0}.")]
    Unreadable(String),
    #[error("The font file {0} is not a usable TrueType/OpenType font.")]
    Invalid(String),
}

pub struct Face {
    pub data: Arc<Vec<u8>>,
    pub index: u32,
    pub postscript_name: String,
    pub units_per_em: f32,
    pub ascender: f32,
    pub descender: f32,
    krilla: krilla::text::Font,
}

impl Face {
    pub fn load(data: Arc<Vec<u8>>, index: u32, label: &str) -> Result<Face, FontError> {
        let face = ttf_parser::Face::parse(&data, index).map_err(|_| FontError::Invalid(label.into()))?;
        let postscript_name = face
            .names()
            .into_iter()
            .find(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME && n.is_unicode())
            .and_then(|n| n.to_string())
            .unwrap_or_else(|| label.to_string());
        let upem = face.units_per_em() as f32;
        let (asc, desc) = (face.ascender() as f32, face.descender() as f32);
        rustybuzz::Face::from_slice(&data, index).ok_or_else(|| FontError::Invalid(label.into()))?;
        let krilla = krilla::text::Font::new(data.clone().into(), index).ok_or_else(|| FontError::Invalid(label.into()))?;
        Ok(Face { data, index, postscript_name, units_per_em: upem, ascender: asc / upem, descender: -desc / upem, krilla })
    }

    pub fn krilla_font(&self) -> krilla::text::Font {
        self.krilla.clone()
    }
}

/// One shaped glyph; advances and offsets in em units (multiply by font size).
#[derive(Clone, Debug)]
pub struct ShapedGlyph {
    pub glyph_id: u32,
    /// Byte range in the shaped text.
    pub cluster: std::ops::Range<usize>,
    pub x_advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
}

/// The PDF fonts: Inter (SIL Open Font License 1.1), bundled with the app so every computer
/// produces the same document. There is no font setting.
pub struct FontSet {
    pub regular: Face,
    pub bold: Face,
}

static BUNDLED_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
static BUNDLED_BOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-Bold.ttf");

/// The first character of `text` the PDF font cannot draw (e.g. Georgian or emoji), if any.
/// Whitespace other than a plain space and line breaks also counts: it cannot be laid out.
pub fn uncovered_char(text: &str) -> Option<char> {
    static FACES: std::sync::LazyLock<(ttf_parser::Face<'static>, ttf_parser::Face<'static>)> = std::sync::LazyLock::new(|| {
        (ttf_parser::Face::parse(BUNDLED_REGULAR, 0).expect("bundled font"), ttf_parser::Face::parse(BUNDLED_BOLD, 0).expect("bundled font"))
    });
    let (regular, bold) = &*FACES;
    text.chars().find(|&c| {
        if c == '\n' || c == '\r' || c == ' ' {
            return false;
        }
        c.is_control() || c.is_whitespace() && c != ' ' || regular.glyph_index(c).is_none() || bold.glyph_index(c).is_none()
    })
}

impl FontSet {
    /// The PDF font (bundled Inter).
    pub fn standard() -> FontSet {
        Self::bundled()
    }

    /// Fonts from files (tests only need this to simulate a font change).
    pub fn from_files(regular: &std::path::Path, bold: &std::path::Path) -> Result<FontSet, FontError> {
        let load = |p: &std::path::Path, name: &str| -> Result<Face, FontError> {
            let label = p.display().to_string();
            let data = Arc::new(std::fs::read(p).map_err(|_| FontError::Unreadable(label.clone()))?);
            Face::load(data, 0, name).map_err(|_| FontError::Invalid(label))
        };
        Ok(FontSet { regular: load(regular, "Regular")?, bold: load(bold, "Bold")? })
    }

    pub fn bundled() -> FontSet {
        FontSet {
            regular: Face::load(Arc::new(BUNDLED_REGULAR.to_vec()), 0, "Inter-Regular").expect("bundled font"),
            bold: Face::load(Arc::new(BUNDLED_BOLD.to_vec()), 0, "Inter-Bold").expect("bundled font"),
        }
    }

    pub fn face(&self, w: Weight) -> &Face {
        match w {
            Weight::Regular => &self.regular,
            Weight::Bold => &self.bold,
        }
    }

    /// Splits text into alternating runs of spaces and non-spaces.
    ///
    /// The reference invoices came from a browser engine that shapes every word separately, so no
    /// kerning applies across a space (", " or " T"). Shaping the same segments separately
    /// reproduces the reference glyph positions.
    pub fn segments(text: &str) -> Vec<(usize, &str)> {
        let mut out = Vec::new();
        let mut start = 0;
        let mut current: Option<bool> = None;
        for (i, c) in text.char_indices() {
            let is_space = c == ' ' || c == '\u{00A0}';
            if current.is_some_and(|s| s != is_space) {
                out.push((start, &text[start..i]));
                start = i;
            }
            current = Some(is_space);
        }
        if start < text.len() {
            out.push((start, &text[start..]));
        }
        out
    }

    /// Shapes a line; glyph clusters index into `text`; x positions are cumulative in em units.
    pub fn shape(&self, text: &str, w: Weight) -> Vec<ShapedGlyph> {
        let face = self.face(w);
        let rb = rustybuzz::Face::from_slice(&face.data, face.index).expect("validated at load");
        let upem = face.units_per_em;
        let mut glyphs = Vec::new();
        for (offset, segment) in Self::segments(text) {
            let mut buffer = rustybuzz::UnicodeBuffer::new();
            buffer.push_str(segment);
            buffer.guess_segment_properties();
            let shaped = rustybuzz::shape(&rb, &[], buffer);
            let infos = shaped.glyph_infos();
            let positions = shaped.glyph_positions();
            for i in 0..infos.len() {
                let start = infos[i].cluster as usize;
                let end = infos.iter().map(|g| g.cluster as usize).filter(|c| *c > start).min().unwrap_or(segment.len());
                glyphs.push(ShapedGlyph {
                    glyph_id: infos[i].glyph_id,
                    cluster: offset + start..offset + end,
                    x_advance: positions[i].x_advance as f32 / upem,
                    x_offset: positions[i].x_offset as f32 / upem,
                    y_offset: positions[i].y_offset as f32 / upem,
                });
            }
        }
        glyphs
    }

    pub fn width(&self, text: &str, w: Weight, size: f32) -> f32 {
        self.shape(text, w).iter().map(|g| g.x_advance).sum::<f32>() * size
    }

    /// Greedy word wrap; spaces hang at line ends (as in browsers). Concatenating the lines
    /// reproduces each paragraph exactly; explicit newlines start new lines.
    pub fn wrap(&self, text: &str, w: Weight, size: f32, max_width: f32) -> Vec<String> {
        let mut result = Vec::new();
        for paragraph in text.split('\n') {
            let mut line = String::new();
            for (_, segment) in Self::segments(paragraph) {
                let is_space = segment.starts_with(' ') || segment.starts_with('\u{00A0}');
                if is_space || line.is_empty() {
                    line.push_str(segment);
                    continue;
                }
                let candidate = format!("{line}{segment}");
                if self.width(&candidate, w, size) <= max_width {
                    line = candidate;
                } else {
                    result.push(std::mem::take(&mut line));
                    line.push_str(segment);
                }
            }
            result.push(line);
        }
        result
    }
}
