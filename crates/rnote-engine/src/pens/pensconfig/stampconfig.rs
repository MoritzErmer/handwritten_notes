// Imports
use crate::pens::stampcatalog::StampType;
use rnote_compose::Color;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename = "stamp_config")]
pub struct StampConfig {
    /// The stamp that is placed.
    #[serde(rename = "stamp")]
    pub stamp: StampType,
    #[serde(rename = "stroke_color")]
    pub stroke_color: Color,
    #[serde(rename = "stroke_width", with = "rnote_compose::serialize::f64_dp3")]
    pub stroke_width: f64,
    /// The size factor relative to the natural stamp size, used when the stamp is placed with a click.
    #[serde(rename = "scale", with = "rnote_compose::serialize::f64_dp3")]
    pub scale: f64,
}

impl Default for StampConfig {
    fn default() -> Self {
        Self {
            stamp: StampType::default(),
            stroke_color: Color::BLACK,
            stroke_width: 2.0,
            scale: 1.0,
        }
    }
}

impl StampConfig {
    pub const STROKE_WIDTH_MIN: f64 = 0.5;
    pub const STROKE_WIDTH_MAX: f64 = 20.0;
    pub const SCALE_MIN: f64 = 0.25;
    pub const SCALE_MAX: f64 = 8.0;
}
