//! The catalog of stamps: logic gates, digital building blocks, circuit symbols and simple shapes.
//!
//! Every stamp is described in its own natural coordinate system (see [`StampGeometry::size`]).
//! The geometry can be drawn with piet (for previews) or exported as SVG (for the inserted stroke).

// Imports
use kurbo::{Affine, BezPath, Point, Shape};
use piet::{RenderContext, Text, TextLayout, TextLayoutBuilder};
use rnote_compose::Color;
use serde::{Deserialize, Serialize};

/// The category a stamp belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StampCategory {
    /// Logic gates with distinctive (US / ANSI) shapes.
    GatesAnsi,
    /// Logic gates as rectangular boxes (DIN / IEC 60617).
    GatesIec,
    /// Digital building blocks (MUX, flip-flops, ALU, adders).
    Blocks,
    /// Electrical circuit symbols.
    Circuit,
    /// Arrows and simple shapes.
    Shapes,
}

impl StampCategory {
    pub const ALL: [StampCategory; 5] = [
        Self::GatesAnsi,
        Self::GatesIec,
        Self::Blocks,
        Self::Circuit,
        Self::Shapes,
    ];

    /// All stamps of this category, in display order.
    pub fn stamps(self) -> Vec<StampType> {
        StampType::ALL
            .iter()
            .copied()
            .filter(|s| s.category() == self)
            .collect()
    }
}

/// A stamp that can be placed on the canvas.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    num_derive::FromPrimitive,
    num_derive::ToPrimitive,
)]
#[serde(rename = "stamp_type")]
pub enum StampType {
    // Gates (ANSI)
    #[serde(rename = "and")]
    And,
    #[serde(rename = "or")]
    Or,
    #[serde(rename = "not")]
    Not,
    #[serde(rename = "nand")]
    Nand,
    #[serde(rename = "nor")]
    Nor,
    #[serde(rename = "xor")]
    Xor,
    #[serde(rename = "xnor")]
    Xnor,
    #[serde(rename = "buffer")]
    Buffer,
    // Gates (IEC)
    #[serde(rename = "iec_and")]
    IecAnd,
    #[serde(rename = "iec_or")]
    IecOr,
    #[serde(rename = "iec_not")]
    IecNot,
    #[serde(rename = "iec_nand")]
    IecNand,
    #[serde(rename = "iec_nor")]
    IecNor,
    #[serde(rename = "iec_xor")]
    IecXor,
    #[serde(rename = "iec_xnor")]
    IecXnor,
    // Blocks
    #[serde(rename = "mux")]
    Mux,
    #[serde(rename = "demux")]
    Demux,
    #[serde(rename = "d_flipflop")]
    DFlipFlop,
    #[serde(rename = "alu")]
    Alu,
    #[serde(rename = "half_adder")]
    HalfAdder,
    #[serde(rename = "full_adder")]
    FullAdder,
    // Circuit
    #[serde(rename = "resistor")]
    Resistor,
    #[serde(rename = "capacitor")]
    Capacitor,
    #[serde(rename = "inductor")]
    Inductor,
    #[serde(rename = "diode")]
    Diode,
    #[serde(rename = "voltage_source")]
    VoltageSource,
    #[serde(rename = "ground")]
    Ground,
    #[serde(rename = "switch")]
    Switch,
    #[serde(rename = "lamp")]
    Lamp,
    #[serde(rename = "transistor_npn")]
    TransistorNpn,
    // Shapes
    #[serde(rename = "arrow")]
    Arrow,
    #[serde(rename = "double_arrow")]
    DoubleArrow,
    #[serde(rename = "checkmark")]
    Checkmark,
    #[serde(rename = "cross")]
    Cross,
    #[serde(rename = "star")]
    Star,
    #[serde(rename = "clock_wave")]
    ClockWave,
    #[serde(rename = "junction_dot")]
    JunctionDot,
}

impl Default for StampType {
    fn default() -> Self {
        Self::And
    }
}

impl TryFrom<u32> for StampType {
    type Error = anyhow::Error;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        num_traits::FromPrimitive::from_u32(value)
            .ok_or_else(|| anyhow::anyhow!("StampType try_from::<u32>() for value {value} failed"))
    }
}

/// A piece of text inside a stamp.
#[derive(Debug, Clone)]
pub struct StampText {
    pub text: &'static str,
    /// Center of the text.
    pub center: Point,
    pub font_size: f64,
}

/// A path inside a stamp.
#[derive(Debug, Clone)]
pub struct StampPath {
    pub path: BezPath,
    /// Whether the path is filled with the stroke color.
    pub filled: bool,
}

/// The geometry of a stamp in its natural coordinate system.
#[derive(Debug, Clone, Default)]
pub struct StampGeometry {
    /// The natural size of the stamp (width, height). All coordinates lie in `0..size`.
    pub size: (f64, f64),
    pub paths: Vec<StampPath>,
    pub texts: Vec<StampText>,
}

const KAPPA: f64 = 0.552_284_749_8;

impl StampGeometry {
    fn new(w: f64, h: f64) -> Self {
        Self {
            size: (w, h),
            ..Default::default()
        }
    }

    fn push(&mut self, path: BezPath, filled: bool) {
        self.paths.push(StampPath { path, filled });
    }

    fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        let mut p = BezPath::new();
        p.move_to((x0, y0));
        p.line_to((x1, y1));
        self.push(p, false);
    }

    fn polyline(&mut self, pts: &[(f64, f64)], closed: bool, filled: bool) {
        let mut p = BezPath::new();
        for (i, pt) in pts.iter().enumerate() {
            if i == 0 {
                p.move_to(*pt);
            } else {
                p.line_to(*pt);
            }
        }
        if closed {
            p.close_path();
        }
        self.push(p, filled);
    }

    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        self.polyline(
            &[(x, y), (x + w, y), (x + w, y + h), (x, y + h)],
            true,
            false,
        );
    }

    fn circle(&mut self, cx: f64, cy: f64, r: f64, filled: bool) {
        self.push(kurbo::Circle::new((cx, cy), r).to_path(0.01), filled);
    }

    fn text(&mut self, text: &'static str, cx: f64, cy: f64, font_size: f64) {
        self.texts.push(StampText {
            text,
            center: Point::new(cx, cy),
            font_size,
        });
    }

    /// A filled arrow head with the tip at `to`, pointing in the direction from `from` to `to`.
    fn arrow_head(&mut self, from: (f64, f64), to: (f64, f64), len: f64, half_width: f64) {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let d = (dx * dx + dy * dy).sqrt().max(f64::EPSILON);
        let (ux, uy) = (dx / d, dy / d);
        let base = (to.0 - ux * len, to.1 - uy * len);
        let (nx, ny) = (-uy * half_width, ux * half_width);
        self.polyline(
            &[to, (base.0 + nx, base.1 + ny), (base.0 - nx, base.1 - ny)],
            true,
            true,
        );
    }

    /// Bounds of the geometry including text, in natural coordinates.
    pub fn bounds(&self) -> kurbo::Rect {
        kurbo::Rect::new(0.0, 0.0, self.size.0, self.size.1)
    }

    /// Draws the geometry with piet, mapped by `transform` (natural coordinates -> target coordinates).
    ///
    /// `stroke_width` is given in target coordinates.
    pub fn draw(
        &self,
        cx: &mut impl RenderContext,
        transform: Affine,
        color: Color,
        stroke_width: f64,
    ) {
        let piet_color = piet::Color::from(color);
        let style = piet::StrokeStyle::new()
            .line_cap(piet::LineCap::Round)
            .line_join(piet::LineJoin::Round);
        for p in &self.paths {
            let path = transform * p.path.clone();
            if p.filled {
                cx.fill(&path, &piet_color);
            }
            cx.stroke_styled(&path, &piet_color, stroke_width, &style);
        }
        let scale = transform.as_coeffs()[0].abs();
        for t in &self.texts {
            let font_size = t.font_size * scale;
            if let Ok(layout) = cx
                .text()
                .new_text_layout(t.text)
                .font(piet::FontFamily::SANS_SERIF, font_size)
                .text_color(piet_color)
                .build()
            {
                let size = layout.size();
                let center = transform * t.center;
                cx.draw_text(
                    &layout,
                    (center.x - size.width * 0.5, center.y - size.height * 0.5),
                );
            }
        }
    }

    /// Draws the geometry centered and fitted into a `width` x `height` area of a cairo context.
    ///
    /// Used for previews in the UI.
    pub fn draw_fitted_to_cairo(
        &self,
        cx: &cairo::Context,
        width: f64,
        height: f64,
        color: Color,
        stroke_width: f64,
    ) -> anyhow::Result<()> {
        let margin = stroke_width.max(1.0);
        let (w, h) = self.size;
        let scale = ((width - 2.0 * margin) / w)
            .min((height - 2.0 * margin) / h)
            .max(0.0);
        let transform = Affine::translate(((width - w * scale) * 0.5, (height - h * scale) * 0.5))
            * Affine::scale(scale);
        let mut piet_cx = piet_cairo::CairoRenderContext::new(cx);
        self.draw(&mut piet_cx, transform, color, stroke_width);
        piet_cx.finish().map_err(|e| anyhow::anyhow!("{e:?}"))
    }

    /// Generates a standalone SVG document of the stamp, scaled by `scale`.
    ///
    /// A padding of `pad` (in the scaled coordinates) is added around the stamp so thick strokes are not cut off.
    pub fn to_svg(&self, scale: f64, pad: f64, color: Color, stroke_width: f64) -> String {
        let w = self.size.0 * scale + 2.0 * pad;
        let h = self.size.1 * scale + 2.0 * pad;
        let transform = Affine::translate((pad, pad)) * Affine::scale(scale);
        let rgb = format!(
            "rgb({},{},{})",
            (color.r * 255.0).round() as u8,
            (color.g * 255.0).round() as u8,
            (color.b * 255.0).round() as u8
        );
        let opacity = color.a;

        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.3}\" height=\"{h:.3}\" viewBox=\"0 0 {w:.3} {h:.3}\">"
        );
        svg.push_str(&format!(
            "<g stroke=\"{rgb}\" stroke-opacity=\"{opacity:.3}\" stroke-width=\"{stroke_width:.3}\" stroke-linecap=\"round\" stroke-linejoin=\"round\">"
        ));
        for p in &self.paths {
            let path = transform * p.path.clone();
            let fill = if p.filled {
                format!("fill=\"{rgb}\" fill-opacity=\"{opacity:.3}\"")
            } else {
                String::from("fill=\"none\"")
            };
            svg.push_str(&format!("<path d=\"{}\" {fill}/>", path.to_svg()));
        }
        svg.push_str("</g>");
        for t in &self.texts {
            let center = transform * t.center;
            let font_size = t.font_size * scale;
            // Place the baseline so that capital letters are roughly centered vertically.
            let baseline = center.y + font_size * 0.35;
            svg.push_str(&format!(
                "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"sans-serif\" font-size=\"{:.3}\" text-anchor=\"middle\" fill=\"{rgb}\" fill-opacity=\"{opacity:.3}\">{}</text>",
                center.x,
                baseline,
                font_size,
                xml_escape(t.text)
            ));
        }
        svg.push_str("</svg>");
        svg
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl StampType {
    pub const ALL: [StampType; 37] = [
        Self::And,
        Self::Or,
        Self::Not,
        Self::Nand,
        Self::Nor,
        Self::Xor,
        Self::Xnor,
        Self::Buffer,
        Self::IecAnd,
        Self::IecOr,
        Self::IecNot,
        Self::IecNand,
        Self::IecNor,
        Self::IecXor,
        Self::IecXnor,
        Self::Mux,
        Self::Demux,
        Self::DFlipFlop,
        Self::Alu,
        Self::HalfAdder,
        Self::FullAdder,
        Self::Resistor,
        Self::Capacitor,
        Self::Inductor,
        Self::Diode,
        Self::VoltageSource,
        Self::Ground,
        Self::Switch,
        Self::Lamp,
        Self::TransistorNpn,
        Self::Arrow,
        Self::DoubleArrow,
        Self::Checkmark,
        Self::Cross,
        Self::Star,
        Self::ClockWave,
        Self::JunctionDot,
    ];

    pub fn category(self) -> StampCategory {
        match self {
            Self::And
            | Self::Or
            | Self::Not
            | Self::Nand
            | Self::Nor
            | Self::Xor
            | Self::Xnor
            | Self::Buffer => StampCategory::GatesAnsi,
            Self::IecAnd
            | Self::IecOr
            | Self::IecNot
            | Self::IecNand
            | Self::IecNor
            | Self::IecXor
            | Self::IecXnor => StampCategory::GatesIec,
            Self::Mux
            | Self::Demux
            | Self::DFlipFlop
            | Self::Alu
            | Self::HalfAdder
            | Self::FullAdder => StampCategory::Blocks,
            Self::Resistor
            | Self::Capacitor
            | Self::Inductor
            | Self::Diode
            | Self::VoltageSource
            | Self::Ground
            | Self::Switch
            | Self::Lamp
            | Self::TransistorNpn => StampCategory::Circuit,
            Self::Arrow
            | Self::DoubleArrow
            | Self::Checkmark
            | Self::Cross
            | Self::Star
            | Self::ClockWave
            | Self::JunctionDot => StampCategory::Shapes,
        }
    }

    /// The geometry of the stamp in its natural coordinate system.
    pub fn geometry(self) -> StampGeometry {
        match self {
            Self::And => ansi_and(false),
            Self::Nand => ansi_and(true),
            Self::Or => ansi_or(false, false),
            Self::Nor => ansi_or(false, true),
            Self::Xor => ansi_or(true, false),
            Self::Xnor => ansi_or(true, true),
            Self::Not => ansi_buffer(true),
            Self::Buffer => ansi_buffer(false),
            Self::IecAnd => iec_gate("&", 2, false),
            Self::IecNand => iec_gate("&", 2, true),
            Self::IecOr => iec_gate("≥1", 2, false),
            Self::IecNor => iec_gate("≥1", 2, true),
            Self::IecXor => iec_gate("=1", 2, false),
            Self::IecXnor => iec_gate("=1", 2, true),
            Self::IecNot => iec_gate("1", 1, true),
            Self::Mux => mux(false),
            Self::Demux => mux(true),
            Self::DFlipFlop => d_flipflop(),
            Self::Alu => alu(),
            Self::HalfAdder => adder(false),
            Self::FullAdder => adder(true),
            Self::Resistor => {
                let mut g = StampGeometry::new(80.0, 30.0);
                g.line(0.0, 15.0, 20.0, 15.0);
                g.rect(20.0, 8.0, 40.0, 14.0);
                g.line(60.0, 15.0, 80.0, 15.0);
                g
            }
            Self::Capacitor => {
                let mut g = StampGeometry::new(80.0, 30.0);
                g.line(0.0, 15.0, 36.0, 15.0);
                g.line(36.0, 3.0, 36.0, 27.0);
                g.line(44.0, 3.0, 44.0, 27.0);
                g.line(44.0, 15.0, 80.0, 15.0);
                g
            }
            Self::Inductor => {
                let mut g = StampGeometry::new(80.0, 30.0);
                g.line(0.0, 15.0, 20.0, 15.0);
                let mut p = BezPath::new();
                p.move_to((20.0, 15.0));
                for i in 0..4 {
                    let x = 20.0 + 10.0 * i as f64;
                    p.curve_to((x, 15.0 - 6.67), (x + 10.0, 15.0 - 6.67), (x + 10.0, 15.0));
                }
                g.push(p, false);
                g.line(60.0, 15.0, 80.0, 15.0);
                g
            }
            Self::Diode => {
                let mut g = StampGeometry::new(80.0, 30.0);
                g.line(0.0, 15.0, 30.0, 15.0);
                g.polyline(&[(30.0, 4.0), (30.0, 26.0), (50.0, 15.0)], true, false);
                g.line(50.0, 4.0, 50.0, 26.0);
                g.line(50.0, 15.0, 80.0, 15.0);
                g
            }
            Self::VoltageSource => {
                let mut g = StampGeometry::new(80.0, 30.0);
                g.line(0.0, 15.0, 80.0, 15.0);
                g.circle(40.0, 15.0, 13.0, false);
                g
            }
            Self::Ground => {
                let mut g = StampGeometry::new(40.0, 34.0);
                g.line(20.0, 0.0, 20.0, 18.0);
                g.line(6.0, 18.0, 34.0, 18.0);
                g.line(11.0, 24.0, 29.0, 24.0);
                g.line(16.0, 30.0, 24.0, 30.0);
                g
            }
            Self::Switch => {
                let mut g = StampGeometry::new(80.0, 30.0);
                g.line(0.0, 22.0, 25.0, 22.0);
                g.line(25.0, 22.0, 54.0, 6.0);
                g.line(55.0, 22.0, 80.0, 22.0);
                g.circle(25.0, 22.0, 1.5, true);
                g.circle(55.0, 22.0, 1.5, true);
                g
            }
            Self::Lamp => {
                let mut g = StampGeometry::new(80.0, 30.0);
                g.line(0.0, 15.0, 27.0, 15.0);
                g.circle(40.0, 15.0, 13.0, false);
                let o = 13.0 * std::f64::consts::FRAC_1_SQRT_2;
                g.line(40.0 - o, 15.0 - o, 40.0 + o, 15.0 + o);
                g.line(40.0 - o, 15.0 + o, 40.0 + o, 15.0 - o);
                g.line(53.0, 15.0, 80.0, 15.0);
                g
            }
            Self::TransistorNpn => {
                let mut g = StampGeometry::new(60.0, 60.0);
                g.circle(30.0, 30.0, 20.0, false);
                g.line(0.0, 30.0, 22.0, 30.0);
                g.line(22.0, 17.0, 22.0, 43.0);
                g.polyline(&[(22.0, 24.0), (38.0, 12.0), (38.0, 0.0)], false, false);
                g.polyline(&[(22.0, 36.0), (38.0, 48.0), (38.0, 60.0)], false, false);
                g.arrow_head((22.0, 36.0), (36.0, 46.5), 7.0, 3.5);
                g
            }
            Self::Arrow => {
                let mut g = StampGeometry::new(80.0, 20.0);
                g.line(0.0, 10.0, 70.0, 10.0);
                g.arrow_head((0.0, 10.0), (80.0, 10.0), 12.0, 6.0);
                g
            }
            Self::DoubleArrow => {
                let mut g = StampGeometry::new(80.0, 20.0);
                g.line(10.0, 10.0, 70.0, 10.0);
                g.arrow_head((0.0, 10.0), (80.0, 10.0), 12.0, 6.0);
                g.arrow_head((80.0, 10.0), (0.0, 10.0), 12.0, 6.0);
                g
            }
            Self::Checkmark => {
                let mut g = StampGeometry::new(40.0, 40.0);
                g.polyline(&[(5.0, 22.0), (16.0, 33.0), (36.0, 7.0)], false, false);
                g
            }
            Self::Cross => {
                let mut g = StampGeometry::new(40.0, 40.0);
                g.line(8.0, 8.0, 32.0, 32.0);
                g.line(8.0, 32.0, 32.0, 8.0);
                g
            }
            Self::Star => {
                let mut g = StampGeometry::new(50.0, 48.0);
                let (cx, cy, r_out, r_in) = (25.0, 26.0, 24.0, 10.0);
                let pts: Vec<(f64, f64)> = (0..10)
                    .map(|i| {
                        let r = if i % 2 == 0 { r_out } else { r_in };
                        let a =
                            -std::f64::consts::FRAC_PI_2 + i as f64 * std::f64::consts::PI / 5.0;
                        (cx + r * a.cos(), cy + r * a.sin())
                    })
                    .collect();
                g.polyline(&pts, true, false);
                g
            }
            Self::ClockWave => {
                let mut g = StampGeometry::new(100.0, 30.0);
                g.polyline(
                    &[
                        (0.0, 25.0),
                        (10.0, 25.0),
                        (10.0, 5.0),
                        (30.0, 5.0),
                        (30.0, 25.0),
                        (50.0, 25.0),
                        (50.0, 5.0),
                        (70.0, 5.0),
                        (70.0, 25.0),
                        (90.0, 25.0),
                        (90.0, 5.0),
                        (100.0, 5.0),
                    ],
                    false,
                    false,
                );
                g
            }
            Self::JunctionDot => {
                let mut g = StampGeometry::new(10.0, 10.0);
                g.circle(5.0, 5.0, 3.5, true);
                g
            }
        }
    }
}

/// ANSI AND / NAND gate. Natural size 80x50, inputs at y=15 and y=35, output at y=25.
fn ansi_and(negated: bool) -> StampGeometry {
    let mut g = StampGeometry::new(80.0, 50.0);
    let k = 20.0 * KAPPA;
    let mut p = BezPath::new();
    p.move_to((15.0, 5.0));
    p.line_to((40.0, 5.0));
    p.curve_to((40.0 + k, 5.0), (60.0, 25.0 - k), (60.0, 25.0));
    p.curve_to((60.0, 25.0 + k), (40.0 + k, 45.0), (40.0, 45.0));
    p.line_to((15.0, 45.0));
    p.close_path();
    g.push(p, false);
    g.line(0.0, 15.0, 15.0, 15.0);
    g.line(0.0, 35.0, 15.0, 35.0);
    output_with_bubble(&mut g, 60.0, 25.0, 80.0, negated);
    g
}

/// ANSI OR / NOR / XOR / XNOR gate. Natural size 80x50.
fn ansi_or(exclusive: bool, negated: bool) -> StampGeometry {
    let mut g = StampGeometry::new(80.0, 50.0);
    let x0 = if exclusive { 16.0 } else { 12.0 };
    let mut p = BezPath::new();
    p.move_to((x0, 5.0));
    p.quad_to((x0 + 33.0, 5.0), (x0 + 48.0, 25.0));
    p.quad_to((x0 + 33.0, 45.0), (x0, 45.0));
    p.quad_to((x0 + 10.0, 25.0), (x0, 5.0));
    p.close_path();
    g.push(p, false);
    // The back curve reaches x0 + 3.75 at y = 15 and y = 35.
    let mut input_end = x0 + 3.75;
    if exclusive {
        let xb = x0 - 6.0;
        let mut p = BezPath::new();
        p.move_to((xb, 45.0));
        p.quad_to((xb + 10.0, 25.0), (xb, 5.0));
        g.push(p, false);
        input_end = xb + 3.75;
    }
    g.line(0.0, 15.0, input_end, 15.0);
    g.line(0.0, 35.0, input_end, 35.0);
    output_with_bubble(&mut g, x0 + 48.0, 25.0, 80.0, negated);
    g
}

/// ANSI NOT / buffer. Natural size 80x50.
fn ansi_buffer(negated: bool) -> StampGeometry {
    let mut g = StampGeometry::new(80.0, 50.0);
    g.polyline(&[(18.0, 7.0), (18.0, 43.0), (54.0, 25.0)], true, false);
    g.line(0.0, 25.0, 18.0, 25.0);
    output_with_bubble(&mut g, 54.0, 25.0, 80.0, negated);
    g
}

fn output_with_bubble(g: &mut StampGeometry, x: f64, y: f64, x_end: f64, negated: bool) {
    if negated {
        g.circle(x + 4.0, y, 4.0, false);
        g.line(x + 8.0, y, x_end, y);
    } else {
        g.line(x, y, x_end, y);
    }
}

/// IEC (DIN) gate box. Natural size 70x60.
fn iec_gate(label: &'static str, inputs: u32, negated: bool) -> StampGeometry {
    let mut g = StampGeometry::new(70.0, 60.0);
    g.rect(15.0, 5.0, 40.0, 50.0);
    if inputs == 1 {
        g.line(0.0, 30.0, 15.0, 30.0);
    } else {
        g.line(0.0, 18.0, 15.0, 18.0);
        g.line(0.0, 42.0, 15.0, 42.0);
    }
    output_with_bubble(&mut g, 55.0, 30.0, 70.0, negated);
    g.text(label, 35.0, 18.0, 13.0);
    g
}

/// 2:1 multiplexer / 1:2 demultiplexer. Natural size 70x80.
fn mux(demux: bool) -> StampGeometry {
    let mut g = StampGeometry::new(70.0, 80.0);
    if demux {
        g.polyline(
            &[(20.0, 20.0), (50.0, 5.0), (50.0, 75.0), (20.0, 60.0)],
            true,
            false,
        );
        g.line(0.0, 40.0, 20.0, 40.0);
        g.line(50.0, 25.0, 70.0, 25.0);
        g.line(50.0, 55.0, 70.0, 55.0);
        g.text("0", 43.0, 25.0, 9.0);
        g.text("1", 43.0, 55.0, 9.0);
    } else {
        g.polyline(
            &[(20.0, 5.0), (50.0, 20.0), (50.0, 60.0), (20.0, 75.0)],
            true,
            false,
        );
        g.line(0.0, 25.0, 20.0, 25.0);
        g.line(0.0, 55.0, 20.0, 55.0);
        g.line(50.0, 40.0, 70.0, 40.0);
        g.text("0", 27.0, 25.0, 9.0);
        g.text("1", 27.0, 55.0, 9.0);
    }
    // select line from the middle of the bottom edge
    g.line(35.0, 67.5, 35.0, 80.0);
    g
}

/// D flip-flop. Natural size 80x80.
fn d_flipflop() -> StampGeometry {
    let mut g = StampGeometry::new(80.0, 80.0);
    g.rect(20.0, 5.0, 40.0, 70.0);
    g.line(0.0, 20.0, 20.0, 20.0);
    g.line(0.0, 60.0, 20.0, 60.0);
    g.polyline(&[(20.0, 54.0), (28.0, 60.0), (20.0, 66.0)], false, false);
    g.line(60.0, 20.0, 80.0, 20.0);
    g.line(60.0, 60.0, 80.0, 60.0);
    g.text("D", 27.0, 20.0, 10.0);
    g.text("Q", 53.0, 20.0, 10.0);
    g.text("Q", 53.0, 60.0, 10.0);
    // the bar over the inverted output
    g.line(49.5, 53.0, 56.5, 53.0);
    g
}

/// ALU. Natural size 80x90.
fn alu() -> StampGeometry {
    let mut g = StampGeometry::new(80.0, 90.0);
    g.polyline(
        &[
            (15.0, 5.0),
            (55.0, 25.0),
            (55.0, 65.0),
            (15.0, 85.0),
            (15.0, 55.0),
            (25.0, 45.0),
            (15.0, 35.0),
        ],
        true,
        false,
    );
    g.line(0.0, 20.0, 15.0, 20.0);
    g.line(0.0, 70.0, 15.0, 70.0);
    g.line(55.0, 45.0, 80.0, 45.0);
    g.text("ALU", 40.0, 45.0, 10.0);
    g
}

/// Half adder (HA) or full adder (VA). Natural size 80x70.
fn adder(full: bool) -> StampGeometry {
    let mut g = StampGeometry::new(80.0, 70.0);
    g.rect(20.0, 5.0, 40.0, 60.0);
    g.text(if full { "VA" } else { "HA" }, 40.0, 35.0, 12.0);
    if full {
        for (y, label) in [(17.0, "a"), (35.0, "b"), (53.0, "c")] {
            g.line(0.0, y, 20.0, y);
            g.text(label, 25.0, y, 8.0);
        }
    } else {
        for (y, label) in [(22.0, "a"), (48.0, "b")] {
            g.line(0.0, y, 20.0, y);
            g.text(label, 25.0, y, 8.0);
        }
    }
    for (y, label) in [(22.0, "s"), (48.0, "c")] {
        g.line(60.0, y, 80.0, y);
        g.text(label, 55.0, y, 8.0);
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_stamps_have_geometry_and_valid_svg() {
        for stamp in StampType::ALL {
            let g = stamp.geometry();
            assert!(!g.paths.is_empty(), "{stamp:?} has no paths");
            let svg = g.to_svg(1.5, 2.0, Color::BLACK, 2.0);
            usvg::Tree::from_str(&svg, &usvg::Options::default())
                .unwrap_or_else(|e| panic!("{stamp:?} produced invalid svg: {e}"));
        }
    }

    #[test]
    fn every_stamp_is_in_a_category() {
        let total: usize = StampCategory::ALL.iter().map(|c| c.stamps().len()).sum();
        assert_eq!(total, StampType::ALL.len());
    }
}
