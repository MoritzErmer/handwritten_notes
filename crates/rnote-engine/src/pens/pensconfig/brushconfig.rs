// Imports
use crate::store::chrono_comp::StrokeLayer;
use rand::{RngExt, SeedableRng};
use rnote_compose::Style;
use rnote_compose::builders::PenPathBuilderType;
use rnote_compose::style::PressureCurve;
use rnote_compose::style::smooth::SmoothOptions;
use rnote_compose::style::textured::TexturedOptions;
use serde::{Deserialize, Serialize};

#[derive(
    Debug,
    Copy,
    Clone,
    Eq,
    PartialEq,
    Serialize,
    Deserialize,
    num_derive::FromPrimitive,
    num_derive::ToPrimitive,
)]
#[serde(rename = "brush_style")]
pub enum BrushStyle {
    #[serde(rename = "marker")]
    Marker = 0,
    #[serde(rename = "solid")]
    Solid,
    #[serde(rename = "textured")]
    Textured,
}

impl Default for BrushStyle {
    fn default() -> Self {
        Self::Solid
    }
}

impl TryFrom<u32> for BrushStyle {
    type Error = anyhow::Error;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        num_traits::FromPrimitive::from_u32(value).ok_or_else(|| {
            anyhow::anyhow!("BrushStyle try_from::<u32>() for value {} failed", value)
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename = "marker_options")]
pub struct MarkerOptions(SmoothOptions);

impl Default for MarkerOptions {
    fn default() -> Self {
        let mut options = SmoothOptions::default();
        options.pressure_curve = PressureCurve::Const;
        options.stroke_width = 16.0;
        // Classic highlighter yellow. The transparency is applied separately, see `BrushConfig::highlighter_opacity`.
        options.stroke_color = Some(rnote_compose::Color::new(1.0, 0.92, 0.0, 1.0));

        Self(options)
    }
}

impl std::ops::Deref for MarkerOptions {
    type Target = SmoothOptions;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for MarkerOptions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename = "solid_options")]
pub struct SolidOptions(SmoothOptions);

impl Default for SolidOptions {
    fn default() -> Self {
        Self(SmoothOptions::default())
    }
}

impl std::ops::Deref for SolidOptions {
    type Target = SmoothOptions;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for SolidOptions {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename = "brush_config")]
pub struct BrushConfig {
    #[serde(rename = "builder_type")]
    pub builder_type: PenPathBuilderType,
    #[serde(rename = "style")]
    pub style: BrushStyle,
    #[serde(rename = "marker_options")]
    pub marker_options: MarkerOptions,
    #[serde(rename = "solid_options")]
    pub solid_options: SolidOptions,
    #[serde(rename = "textured_options")]
    pub textured_options: TexturedOptions,
    /// The opacity of highlighter (marker) strokes, between 0.0 and 1.0.
    ///
    /// It replaces the alpha of the chosen marker color, so that the highlighter is always translucent and the
    /// content below stays readable, regardless of the picked color.
    #[serde(rename = "highlighter_opacity")]
    pub highlighter_opacity: f64,
    /// Whether holding the pen still at the end of a stroke turns it into a recognized shape
    /// (straight line, rectangle, triangle, circle or ellipse).
    #[serde(rename = "shape_recognition")]
    pub shape_recognition: bool,
    /// How long the pen must be held still, in milliseconds, before the stroke is turned into a shape.
    #[serde(rename = "shape_recognition_hold_ms")]
    pub shape_recognition_hold_ms: u32,
    /// Whether finished strokes are smoothed.
    #[serde(rename = "smoothing_enabled")]
    pub smoothing_enabled: bool,
    /// How strongly finished strokes are smoothed, from 0 (off) to [Self::SMOOTHING_MAX].
    #[serde(rename = "smoothing")]
    pub smoothing: u32,
}

impl Default for BrushConfig {
    fn default() -> Self {
        Self {
            builder_type: PenPathBuilderType::default(),
            style: BrushStyle::default(),
            marker_options: MarkerOptions::default(),
            solid_options: SolidOptions::default(),
            textured_options: TexturedOptions::default(),
            highlighter_opacity: Self::HIGHLIGHTER_OPACITY_DEFAULT,
            shape_recognition: true,
            shape_recognition_hold_ms: Self::SHAPE_RECOGNITION_HOLD_MS_DEFAULT,
            smoothing_enabled: true,
            smoothing: Self::SMOOTHING_DEFAULT,
        }
    }
}

impl BrushConfig {
    pub const STROKE_WIDTH_MIN: f64 = 0.1;
    pub const STROKE_WIDTH_MAX: f64 = 500.0;
    pub const HIGHLIGHTER_OPACITY_DEFAULT: f64 = 0.4;
    pub const SHAPE_RECOGNITION_HOLD_MS_DEFAULT: u32 = 600;
    pub const SHAPE_RECOGNITION_HOLD_MS_MIN: u32 = 150;
    pub const SHAPE_RECOGNITION_HOLD_MS_MAX: u32 = 5000;
    pub const SMOOTHING_DEFAULT: u32 = 3;
    pub const SMOOTHING_MAX: u32 = 10;
    /// The smoothing kernel width (in surface pixels) per smoothing level.
    const SMOOTHING_SIGMA_SURFACE_PER_LEVEL: f64 = 0.7;

    /// The width of the smoothing kernel in document coordinates for the given zoom, or None if smoothing is off.
    pub(crate) fn smoothing_sigma(&self, total_zoom: f64) -> Option<f64> {
        let level = self.smoothing.min(Self::SMOOTHING_MAX);
        if !self.smoothing_enabled || level == 0 || total_zoom <= 0.0 {
            return None;
        }
        Some(f64::from(level) * Self::SMOOTHING_SIGMA_SURFACE_PER_LEVEL / total_zoom)
    }

    pub(crate) fn shape_recognition_hold_duration(&self) -> std::time::Duration {
        std::time::Duration::from_millis(u64::from(self.shape_recognition_hold_ms.clamp(
            Self::SHAPE_RECOGNITION_HOLD_MS_MIN,
            Self::SHAPE_RECOGNITION_HOLD_MS_MAX,
        )))
    }

    pub(crate) fn layer_for_current_options(&self) -> StrokeLayer {
        match &self.style {
            BrushStyle::Marker => StrokeLayer::Highlighter,
            BrushStyle::Solid | BrushStyle::Textured => StrokeLayer::UserLayer(0),
        }
    }

    /// A new seed for new shapes
    pub(crate) fn new_style_seeds(&mut self) {
        let seed = Some(rand_pcg::Pcg64::from_rng(&mut rand::rng()).random());
        self.textured_options.seed = seed;
    }

    pub(crate) fn style_for_current_options(&self) -> Style {
        match &self.style {
            BrushStyle::Marker => {
                let MarkerOptions(mut options) = self.marker_options.clone();
                let opacity = if self.highlighter_opacity.is_finite() {
                    self.highlighter_opacity.clamp(0.05, 1.0)
                } else {
                    Self::HIGHLIGHTER_OPACITY_DEFAULT
                };
                options.stroke_color = options.stroke_color.map(|mut c| {
                    c.a = opacity;
                    c
                });

                Style::Smooth(options)
            }
            BrushStyle::Solid => {
                let SolidOptions(options) = self.solid_options.clone();

                Style::Smooth(options)
            }
            BrushStyle::Textured => {
                let options = self.textured_options.clone();

                Style::Textured(options)
            }
        }
    }
}
