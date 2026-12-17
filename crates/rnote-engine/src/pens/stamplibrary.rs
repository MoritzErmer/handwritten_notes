//! Stamps saved from the user's own handwriting.
//!
//! A stamp is created from a selection: the selected strokes are turned into one Svg, which is placed as an erasable
//! vector image every time the stamp is used. Every placed image remembers the id of its stamp, so that all places where
//! a stamp is used can be collected (see [`crate::Engine::stamp_usages()`]).

// Imports
use crate::Svg;
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use serde::{Deserialize, Serialize};

/// A stamp made from handwriting.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename = "custom_stamp")]
pub struct CustomStamp {
    /// Unique id, stored on every placed image of this stamp.
    #[serde(rename = "id")]
    pub id: String,
    /// The display name.
    #[serde(rename = "name")]
    pub name: String,
    /// The Svg fragment (without root element). Its content spans from (0, 0) to (width, height).
    #[serde(rename = "svg")]
    pub svg: String,
    #[serde(rename = "width", with = "rnote_compose::serialize::f64_dp3")]
    pub width: f64,
    #[serde(rename = "height", with = "rnote_compose::serialize::f64_dp3")]
    pub height: f64,
}

impl CustomStamp {
    /// The size the stamp was saved with.
    pub fn size(&self) -> Vector2 {
        Vector2::new(self.width.max(1.0), self.height.max(1.0))
    }

    /// The stamp as [Svg], with bounds from (0, 0) to its size.
    pub fn to_svg(&self) -> Svg {
        Svg {
            svg_data: self.svg.clone(),
            bounds: Aabb::new(Vector2::ZERO, self.size()),
        }
    }

    /// A complete Svg document of the stamp, scaled by the given factor.
    pub fn to_svg_document(&self, scale: f64) -> String {
        let size = self.size();
        rnote_compose::utils::add_xml_header(&rnote_compose::utils::wrap_svg_root(
            &self.svg,
            Some(Aabb::new(Vector2::ZERO, size * scale)),
            Some(Aabb::new(Vector2::ZERO, size)),
            false,
        ))
    }

    /// Draws the stamp onto a cairo context, fitted and centered into a `width` x `height` area.
    pub fn draw_fitted_to_cairo(
        &self,
        cx: &cairo::Context,
        width: f64,
        height: f64,
    ) -> anyhow::Result<()> {
        let size = self.size();
        let scale = (width / size.x).min(height / size.y);
        if !scale.is_finite() || scale <= 0.0 {
            return Ok(());
        }
        cx.save()?;
        cx.translate(
            (width - size.x * scale) * 0.5,
            (height - size.y * scale) * 0.5,
        );
        cx.scale(scale, scale);
        let res = self.to_svg().draw_to_cairo(cx);
        cx.restore()?;
        res
    }
}

/// A place where a stamp is used in a document.
#[derive(Debug, Clone)]
pub struct StampUsage {
    /// The id of the stamp.
    pub stamp_id: String,
    /// The bounds of the placed stamp in the document.
    pub bounds: Aabb,
    /// The index of the page the stamp is on, if the document has pages.
    pub page: Option<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_document_is_scaled() {
        let stamp = CustomStamp {
            id: "a".into(),
            name: "A".into(),
            svg: "<path d=\"M 0 0 L 10 20\"/>".into(),
            width: 10.0,
            height: 20.0,
        };
        let doc = stamp.to_svg_document(2.0);
        let tree = usvg::Tree::from_str(&doc, &usvg::Options::default()).unwrap();
        assert!((tree.size().width() - 20.0).abs() < 0.01);
        assert!((tree.size().height() - 40.0).abs() < 0.01);
    }
}
