//! Pure function from a snapshot to positioned page elements.
//!
//! Every coordinate was measured from the reference invoice (PDF points, top-left origin).
//! Longer addresses push the payment block, table and summary down; content that cannot fit is
//! rejected instead of being clipped.

use super::fonts::{FontSet, Weight};
use crate::model::{InvoiceSnapshot, InvoiceTotals, PaymentField};
use std::fmt;

pub const PAGE_WIDTH: f32 = 594.96;
pub const PAGE_HEIGHT: f32 = 841.92;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub const BLACK: Rgb = Rgb(0, 0, 0);
/// #4F575E — secondary text.
pub const GRAY: Rgb = Rgb(0x4F, 0x57, 0x5E);
/// #DEE2E6 — table header and summary background.
pub const FILL: Rgb = Rgb(0xDE, 0xE2, 0xE6);
pub const WHITE: Rgb = Rgb(255, 255, 255);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FieldKey {
    SenderHeader,
    InvoiceTitle,
    IssuedOn,
    DueBy,
    FromLabel,
    ToLabel,
    From(&'static str, usize),
    To(&'static str, usize),
    PaymentHeader,
    Payment(PaymentField),
    TableHeader(&'static str),
    ProductTitle,
    ProductDescription(usize),
    ServicePeriod,
    Quantity,
    UnitPrice,
    LineTax,
    LineTotal,
    SummaryHeader,
    SummaryLabel(&'static str),
    Subtotal,
    SummaryTax,
    SummaryTotal,
    PageNumber,
    /// Only used by tests that inject extra content.
    Extra,
}

impl FieldKey {
    pub fn is_payment(&self) -> bool {
        matches!(self, FieldKey::Payment(_))
    }
}

impl fmt::Display for FieldKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldKey::From(k, i) => write!(f, "from.{k}.{i}"),
            FieldKey::To(k, i) => write!(f, "to.{k}.{i}"),
            FieldKey::Payment(p) => write!(f, "payment.{}", p.key()),
            FieldKey::TableHeader(s) => write!(f, "table_header.{s}"),
            FieldKey::ProductDescription(i) => write!(f, "product_description.{i}"),
            FieldKey::SummaryLabel(s) => write!(f, "summary_label.{s}"),
            other => write!(f, "{other:?}"),
        }
    }
}

/// One line of text. `x` is the left edge, `baseline` the baseline (top-left page coordinates).
#[derive(Clone, Debug, PartialEq)]
pub struct TextElement {
    pub key: FieldKey,
    pub text: String,
    pub weight: Weight,
    pub size: f32,
    pub color: Rgb,
    pub x: f32,
    pub baseline: f32,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

impl TextElement {
    /// (min_x, min_y, max_x, max_y) in top-left coordinates.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        (self.x, self.baseline - self.ascent, self.x + self.width, self.baseline + self.descent)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corners {
    pub top_left: bool,
    pub top_right: bool,
    pub bottom_left: bool,
    pub bottom_right: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// x, y (top), width, height, corner radius and which corners are rounded.
    Rect { x: f32, y: f32, w: f32, h: f32, radius: f32, corners: Corners, color: Rgb },
    /// Font Awesome 4 "bar-chart" (SIL OFL 1.1) at `size`, origin (x, baseline).
    BarChartIcon { x: f32, baseline: f32, size: f32, color: Rgb },
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub shapes: Vec<Shape>,
    pub texts: Vec<TextElement>,
}

impl Layout {
    pub fn element(&self, key: &FieldKey) -> Option<&TextElement> {
        self.texts.iter().find(|t| &t.key == key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    #[error("“{0}” is too long to fit in the invoice layout. Shorten it.")]
    DoesNotFit(String),
    #[error("The invoice content does not fit on one page. Shorten the addresses or the description.")]
    PageOverflow,
}

const LEFT: f32 = 28.0;
const RIGHT: f32 = 568.0;
const TO_X: f32 = 310.0;
const FROM_WIDTH: f32 = 262.0;
const TO_WIDTH: f32 = 258.0;
const LINE: f32 = 15.75;
const CONTACT_GAP: f32 = 18.75;
const COLUMNS: [f32; 6] = [28.0, 287.5, 358.0, 445.75, 483.25, 568.0];
const MAX_CONTENT_BASELINE: f32 = 780.0;
const RADIUS: f32 = 6.0;

struct Builder<'a> {
    fonts: &'a FontSet,
    texts: Vec<TextElement>,
}

enum Anchor {
    Left(f32),
    Right(f32),
}

impl Builder<'_> {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        key: FieldKey,
        text: &str,
        weight: Weight,
        size: f32,
        color: Rgb,
        anchor: Anchor,
        baseline: f32,
        max_width: Option<(f32, &str)>,
    ) -> Result<(), LayoutError> {
        let width = self.fonts.width(text, weight, size);
        if let Some((max, label)) = max_width {
            if width > max + 0.01 {
                return Err(LayoutError::DoesNotFit(label.to_string()));
            }
        }
        let x = match anchor {
            Anchor::Left(x) => x,
            Anchor::Right(r) => r - width,
        };
        let face = self.fonts.face(weight);
        self.texts.push(TextElement {
            key,
            text: text.to_string(),
            weight,
            size,
            color,
            x,
            baseline,
            width,
            ascent: face.ascender * size,
            descent: face.descender * size,
        });
        Ok(())
    }
}

fn corners(tl: bool, tr: bool, bl: bool, br: bool) -> Corners {
    Corners { top_left: tl, top_right: tr, bottom_left: bl, bottom_right: br }
}

pub fn layout(snapshot: &InvoiceSnapshot, totals: &InvoiceTotals, fonts: &FontSet) -> Result<Layout, LayoutError> {
    use Weight::{Bold, Regular};
    let mut b = Builder { fonts, texts: Vec::new() };
    let mut shapes = Vec::new();

    // Header
    b.add(FieldKey::SenderHeader, &snapshot.sender.full_name, Regular, 15.0, BLACK, Anchor::Left(LEFT), 64.0, Some((300.0, "Sender name")))?;
    b.add(FieldKey::InvoiceTitle, &format!("Invoice: {}", snapshot.number), Regular, 24.0, BLACK, Anchor::Right(RIGHT), 49.75, Some((230.0, "Invoice number")))?;
    b.add(FieldKey::IssuedOn, &format!("Issued on: {}", snapshot.dates.issue_date.iso()), Regular, 9.0, GRAY, Anchor::Right(RIGHT), 70.0, None)?;
    b.add(FieldKey::DueBy, &format!("Due by: {}", snapshot.dates.due_date.iso()), Regular, 9.0, GRAY, Anchor::Right(RIGHT), 86.5, None)?;

    b.add(FieldKey::FromLabel, "From", Bold, 10.5, BLACK, Anchor::Left(LEFT), 125.5, None)?;
    b.add(FieldKey::ToLabel, "To", Bold, 10.5, BLACK, Anchor::Left(TO_X), 125.5, None)?;

    // (kind, value, starts the contact group)
    fn block(
        b: &mut Builder,
        to: bool,
        x: f32,
        width: f32,
        lines: &[(&'static str, &str, bool)],
    ) -> Result<f32, LayoutError> {
        let mut baseline = 141.25 - LINE;
        let mut first = true;
        for &(kind, value, contact) in lines {
            if value.is_empty() {
                continue;
            }
            for (i, part) in b.fonts.wrap(value, Weight::Regular, 10.5, width).into_iter().enumerate() {
                baseline += if contact && i == 0 && !first { CONTACT_GAP } else { LINE };
                first = false;
                if b.fonts.width(part.trim_end(), Weight::Regular, 10.5) > width + 0.01 {
                    return Err(LayoutError::DoesNotFit(value.to_string()));
                }
                let key = if to { FieldKey::To(kind, i) } else { FieldKey::From(kind, i) };
                b.add(key, &part, Weight::Regular, 10.5, BLACK, Anchor::Left(x), baseline, None)?;
            }
        }
        Ok(baseline)
    }

    let s = &snapshot.sender;
    let from_bottom = block(
        &mut b,
        false,
        LEFT,
        FROM_WIDTH,
        &[("name", &s.full_name, false), ("address", &s.address, false), ("country", &s.country, false), ("email", &s.email, true), ("phone", &s.phone, s.email.is_empty())],
    )?;
    let r = &snapshot.recipient;
    let to_bottom = block(
        &mut b,
        true,
        TO_X,
        TO_WIDTH,
        &[("name", &r.company_name, false), ("address", &r.address, false), ("country", &r.country, false), ("email", &r.email, true)],
    )?;

    // Payment details
    let payment_header = from_bottom.max(to_bottom) + 48.0;
    b.add(FieldKey::PaymentHeader, "Payment details", Bold, 12.0, BLACK, Anchor::Left(LEFT), payment_header, None)?;
    let mut pb = payment_header + 21.75;
    for (i, f) in PaymentField::ALL.into_iter().enumerate() {
        if i > 0 {
            pb += 31.5;
        }
        b.add(FieldKey::Payment(f), &snapshot.payment.pdf_line(f), Regular, 10.5, BLACK, Anchor::Left(LEFT), pb, Some((RIGHT - LEFT, f.title())))?;
    }

    // Product table
    let table_top = pb + 35.25;
    let header_bottom = table_top + 36.0;
    let c = COLUMNS;
    for i in 0..5 {
        shapes.push(Shape::Rect {
            x: c[i],
            y: table_top,
            w: c[i + 1] - c[i],
            h: 36.0,
            radius: RADIUS,
            corners: corners(i == 0, i == 4, false, false),
            color: FILL,
        });
    }
    let hb = table_top + 20.25;
    b.add(FieldKey::TableHeader("Product"), "Product", Bold, 9.0, GRAY, Anchor::Left(c[0] + 3.0), hb, None)?;
    b.add(FieldKey::TableHeader("Quantity"), "Quantity", Bold, 9.0, GRAY, Anchor::Right(c[2] - 6.0), hb, None)?;
    b.add(FieldKey::TableHeader("Unit Price"), "Unit Price", Bold, 9.0, GRAY, Anchor::Right(c[3] - 6.0), hb, None)?;
    b.add(FieldKey::TableHeader("Tax"), "Tax", Bold, 9.0, GRAY, Anchor::Right(c[4] - 6.0), hb, None)?;
    b.add(FieldKey::TableHeader("Total"), "Total", Bold, 9.0, GRAY, Anchor::Right(c[5] - 3.0), hb, None)?;

    let product_width = c[1] - c[0] - 6.0;
    b.add(FieldKey::ProductTitle, &snapshot.line_item.title, Bold, 10.5, BLACK, Anchor::Left(c[0] + 3.0), header_bottom + 23.25, Some((product_width, "Product title")))?;
    let mut detail = header_bottom + 23.25 + 14.25;
    let description = &snapshot.line_item.description;
    let desc_lines = if description.is_empty() { Vec::new() } else { fonts.wrap(description, Regular, 9.0, product_width) };
    if desc_lines.len() > 4 {
        return Err(LayoutError::DoesNotFit("Product description".into()));
    }
    for (i, part) in desc_lines.iter().enumerate() {
        if i > 0 {
            detail += 13.5;
        }
        if fonts.width(part.trim_end(), Regular, 9.0) > product_width + 0.01 {
            return Err(LayoutError::DoesNotFit("Product description".into()));
        }
        b.add(FieldKey::ProductDescription(i), part, Regular, 9.0, GRAY, Anchor::Left(c[0] + 3.0), detail, None)?;
    }
    if !desc_lines.is_empty() {
        detail += 13.5;
    }
    b.add(FieldKey::ServicePeriod, &snapshot.dates.service_period_string(), Regular, 9.0, GRAY, Anchor::Left(c[0] + 3.0), detail, None)?;
    let extra = (desc_lines.len().saturating_sub(1)) as f32 * 13.5;
    let row_bottom = header_bottom + 67.5 + extra;

    let vb = header_bottom + 36.75;
    b.add(FieldKey::Quantity, &totals.quantity.normalize().to_string(), Regular, 10.5, BLACK, Anchor::Right(c[2] - 6.0 + 0.01), vb, Some((c[2] - c[1] - 9.0, "Quantity")))?;
    b.add(FieldKey::UnitPrice, &totals.unit_price.invoice(), Regular, 10.5, BLACK, Anchor::Right(c[3] - 6.0 + 0.01), vb, Some((c[3] - c[2] - 9.0, "Unit price")))?;
    if totals.tax_amount.is_positive() {
        // The narrow Tax column shows the rate; the amount appears in the summary.
        let rate = format!("{}%", totals.tax_rate_percent.normalize());
        b.add(FieldKey::LineTax, &rate, Regular, 10.5, BLACK, Anchor::Right(c[4] - 6.0), vb, Some((c[4] - c[3] - 3.0, "Tax rate")))?;
    }
    b.add(FieldKey::LineTotal, &totals.total.invoice(), Regular, 10.5, BLACK, Anchor::Right(c[5] - 3.0 + 0.01), vb, Some((c[5] - c[4] - 6.0, "Total")))?;

    for i in 0..5 {
        shapes.push(Shape::Rect {
            x: c[i],
            y: header_bottom,
            w: c[i + 1] - c[i],
            h: row_bottom - header_bottom,
            radius: RADIUS,
            corners: corners(false, false, i == 0, i == 4),
            color: WHITE,
        });
    }
    for i in 0..5 {
        let no = corners(false, false, false, false);
        shapes.push(Shape::Rect { x: c[i], y: row_bottom, w: c[i + 1] - c[i], h: 0.75, radius: 0.0, corners: no, color: FILL });
        shapes.push(Shape::Rect { x: c[i], y: header_bottom, w: c[i + 1] - c[i], h: 0.75, radius: 0.0, corners: no, color: FILL });
    }

    // Summary
    let box_top = row_bottom + 12.75;
    shapes.push(Shape::Rect { x: 391.75, y: box_top, w: RIGHT - 391.75, h: 35.25, radius: RADIUS, corners: corners(true, true, true, true), color: FILL });
    shapes.push(Shape::BarChartIcon { x: 398.0, baseline: box_top + 24.0, size: 21.0, color: GRAY });
    b.add(FieldKey::SummaryHeader, "Invoice Summary", Bold, 12.0, GRAY, Anchor::Right(562.0), box_top + 24.0, None)?;
    let mut sb = box_top + 48.75;
    for (label, key, money) in [("Subtotal", FieldKey::Subtotal, totals.subtotal), ("Tax", FieldKey::SummaryTax, totals.tax_amount), ("Total", FieldKey::SummaryTotal, totals.total)] {
        b.add(FieldKey::SummaryLabel(label), label, Regular, 10.5, BLACK, Anchor::Left(392.0), sb, None)?;
        b.add(key, &money.invoice(), Regular, 10.5, BLACK, Anchor::Right(567.5), sb, Some((100.0, label)))?;
        sb += 18.75;
    }
    if sb - 18.75 > MAX_CONTENT_BASELINE {
        return Err(LayoutError::PageOverflow);
    }
    b.add(FieldKey::PageNumber, "1 / 1", Regular, 9.0, BLACK, Anchor::Right(RIGHT), 807.96, None)?;

    Ok(Layout { shapes, texts: b.texts })
}
