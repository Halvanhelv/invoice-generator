//! The PDF engine: fonts, layout, rendering, reading, verification and visual comparison.

pub mod fonts;
pub mod layout;
pub mod reader;
pub mod render;
pub mod verify;
pub mod visual;

use crate::model::InvoiceSnapshot;
use fonts::FontSet;
use layout::{Layout, LayoutError};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GenerateError {
    #[error("{0}")]
    Calculation(String),
    #[error("{0}")]
    Layout(#[from] LayoutError),
    #[error("{0}")]
    Render(#[from] render::RenderError),
}

pub struct GeneratedPdf {
    pub data: Vec<u8>,
    pub layout: Layout,
}

/// Anything that turns a snapshot into PDF bytes. Production uses `PdfGenerator`; tests inject
/// faulty generators to prove the verifier blocks bad documents.
pub trait InvoicePdfGenerator: Send + Sync {
    fn generate(&self, snapshot: &InvoiceSnapshot) -> Result<GeneratedPdf, GenerateError>;
    fn fonts(&self) -> &FontSet;
}

pub struct PdfGenerator {
    pub fonts: FontSet,
}

impl PdfGenerator {
    pub fn new(fonts: FontSet) -> Self {
        PdfGenerator { fonts }
    }
}

impl InvoicePdfGenerator for PdfGenerator {
    fn generate(&self, snapshot: &InvoiceSnapshot) -> Result<GeneratedPdf, GenerateError> {
        let totals = snapshot.totals().map_err(|e| GenerateError::Calculation(e.to_string()))?;
        let layout = layout::layout(snapshot, &totals, &self.fonts)?;
        let info = render::PdfInfo { title: format!("Invoice {} – {}", snapshot.number, snapshot.period), author: snapshot.sender.full_name.clone() };
        let data = render::render(&layout, &self.fonts, &info)?;
        Ok(GeneratedPdf { data, layout })
    }

    fn fonts(&self) -> &FontSet {
        &self.fonts
    }
}
