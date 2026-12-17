// Imports
use crate::pens::stamplibrary::CustomStamp;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename = "stamp_config")]
pub struct StampConfig {
    /// The stamp that is placed. `None` until a stamp was saved from handwriting and chosen.
    ///
    /// Named differently than the predefined stamps of older versions, so that old configs load without it.
    #[serde(rename = "custom_stamp")]
    pub stamp: Option<CustomStamp>,
    /// The size factor relative to the size the stamp was saved with, used when the stamp is placed with a click.
    #[serde(rename = "scale", with = "rnote_compose::serialize::f64_dp3")]
    pub scale: f64,
}

impl Default for StampConfig {
    fn default() -> Self {
        Self {
            stamp: None,
            scale: 1.0,
        }
    }
}

impl StampConfig {
    pub const SCALE_MIN: f64 = 0.25;
    pub const SCALE_MAX: f64 = 8.0;
}
