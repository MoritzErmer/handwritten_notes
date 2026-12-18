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
    /// The name of the folder the stamp is in. Empty: not in a folder.
    #[serde(rename = "folder")]
    pub folder: String,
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

/// The stamps and the folders they are organized in.
///
/// Folders are flat (no folders inside folders). A folder can be empty, so the folder names are stored separately from
/// the stamps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StampLibrary {
    /// All stamps, in the order they were saved.
    pub stamps: Vec<CustomStamp>,
    /// The folder names, in the order they were created.
    pub folders: Vec<String>,
}

impl StampLibrary {
    /// Creates the library, adding folders that stamps refer to but that are missing in the folder list.
    pub fn new(stamps: Vec<CustomStamp>, folders: Vec<String>) -> Self {
        let mut lib = Self { stamps, folders };
        lib.folders.retain(|f| !f.trim().is_empty());
        lib.folders.dedup();
        for stamp in lib.stamps.iter() {
            if !stamp.folder.is_empty() && !lib.folders.contains(&stamp.folder) {
                lib.folders.push(stamp.folder.clone());
            }
        }
        lib
    }

    pub fn stamp(&self, id: &str) -> Option<&CustomStamp> {
        self.stamps.iter().find(|s| s.id == id)
    }

    /// The stamps in a folder. An empty folder name gives the stamps that are not in a folder.
    pub fn stamps_in(&self, folder: &str) -> impl Iterator<Item = &CustomStamp> {
        self.stamps.iter().filter(move |s| s.folder == folder)
    }

    pub fn has_folder(&self, name: &str) -> bool {
        self.folders.iter().any(|f| f == name)
    }

    /// Adds a folder. Returns false if the name is empty or already taken.
    pub fn add_folder(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || self.has_folder(name) {
            return false;
        }
        self.folders.push(name.to_string());
        true
    }

    /// Renames a folder and moves its stamps along. Returns false if the new name is empty or already taken.
    pub fn rename_folder(&mut self, old: &str, new: &str) -> bool {
        let new = new.trim();
        if new == old {
            return true;
        }
        if new.is_empty() || self.has_folder(new) || !self.has_folder(old) {
            return false;
        }
        for f in self.folders.iter_mut().filter(|f| *f == old) {
            *f = new.to_string();
        }
        for s in self.stamps.iter_mut().filter(|s| s.folder == old) {
            s.folder = new.to_string();
        }
        true
    }

    /// Deletes a folder. Its stamps are deleted too if `with_stamps` is set, otherwise they are moved out of the
    /// folder. Returns the ids of the deleted stamps.
    pub fn delete_folder(&mut self, name: &str, with_stamps: bool) -> Vec<String> {
        self.folders.retain(|f| f != name);
        let mut deleted = vec![];
        if with_stamps {
            self.stamps.retain(|s| {
                if s.folder == name {
                    deleted.push(s.id.clone());
                    false
                } else {
                    true
                }
            });
        } else {
            for s in self.stamps.iter_mut().filter(|s| s.folder == name) {
                s.folder.clear();
            }
        }
        deleted
    }

    pub fn add_stamp(&mut self, stamp: CustomStamp) {
        if !stamp.folder.is_empty() && !self.has_folder(&stamp.folder) {
            self.folders.push(stamp.folder.clone());
        }
        self.stamps.push(stamp);
    }

    pub fn remove_stamp(&mut self, id: &str) {
        self.stamps.retain(|s| s.id != id);
    }

    /// Renames a stamp. Returns false if the name is empty.
    pub fn rename_stamp(&mut self, id: &str, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        match self.stamps.iter_mut().find(|s| s.id == id) {
            Some(s) => {
                s.name = name.to_string();
                true
            }
            None => false,
        }
    }

    /// Moves a stamp into a folder (empty name: out of any folder). The folder is created if it does not exist yet.
    pub fn move_stamp(&mut self, id: &str, folder: &str) {
        let folder = folder.trim();
        if !folder.is_empty() && !self.has_folder(folder) {
            self.folders.push(folder.to_string());
        }
        if let Some(s) = self.stamps.iter_mut().find(|s| s.id == id) {
            s.folder = folder.to_string();
        }
    }

    /// Replaces the look of a stamp, keeping its id, name and folder.
    pub fn replace_stamp_content(&mut self, id: &str, content: &CustomStamp) -> bool {
        match self.stamps.iter_mut().find(|s| s.id == id) {
            Some(s) => {
                s.svg = content.svg.clone();
                s.width = content.width;
                s.height = content.height;
                true
            }
            None => false,
        }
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

    fn stamp(id: &str, folder: &str) -> CustomStamp {
        CustomStamp {
            id: id.into(),
            name: id.to_uppercase(),
            folder: folder.into(),
            width: 1.0,
            height: 1.0,
            ..Default::default()
        }
    }

    #[test]
    fn library_adds_missing_folders() {
        let lib = StampLibrary::new(vec![stamp("a", "Mathe"), stamp("b", "")], vec![]);
        assert_eq!(lib.folders, vec!["Mathe".to_string()]);
        assert_eq!(lib.stamps_in("").count(), 1);
        assert_eq!(lib.stamps_in("Mathe").count(), 1);
    }

    #[test]
    fn folders_rename_and_delete() {
        let mut lib = StampLibrary::new(vec![stamp("a", "Mathe"), stamp("b", "Mathe")], vec![]);
        assert!(lib.add_folder("Bio"));
        assert!(!lib.add_folder("Bio"));
        assert!(!lib.add_folder("  "));
        assert!(!lib.rename_folder("Mathe", "Bio"));
        assert!(lib.rename_folder("Mathe", "Physik"));
        assert_eq!(lib.stamps_in("Physik").count(), 2);
        lib.move_stamp("a", "Bio");
        assert_eq!(lib.stamp("a").unwrap().folder, "Bio");
        assert!(lib.delete_folder("Physik", false).is_empty());
        assert_eq!(lib.stamp("b").unwrap().folder, "");
        assert_eq!(lib.delete_folder("Bio", true), vec!["a".to_string()]);
        assert!(lib.stamp("a").is_none());
        assert!(lib.folders.is_empty());
    }

    #[test]
    fn stamp_rename_and_replace() {
        let mut lib = StampLibrary::new(vec![stamp("a", "")], vec![]);
        assert!(!lib.rename_stamp("a", " "));
        assert!(lib.rename_stamp("a", " Haken "));
        assert_eq!(lib.stamp("a").unwrap().name, "Haken");
        let new = CustomStamp {
            svg: "<path/>".into(),
            width: 5.0,
            height: 6.0,
            ..Default::default()
        };
        assert!(lib.replace_stamp_content("a", &new));
        let a = lib.stamp("a").unwrap();
        assert_eq!(
            (a.svg.as_str(), a.width, a.name.as_str()),
            ("<path/>", 5.0, "Haken")
        );
    }

    #[test]
    fn svg_document_is_scaled() {
        let stamp = CustomStamp {
            id: "a".into(),
            name: "A".into(),
            svg: "<path d=\"M 0 0 L 10 20\"/>".into(),
            width: 10.0,
            height: 20.0,
            ..Default::default()
        };
        let doc = stamp.to_svg_document(2.0);
        let tree = usvg::Tree::from_str(&doc, &usvg::Options::default()).unwrap();
        assert!((tree.size().width() - 20.0).abs() < 0.01);
        assert!((tree.size().height() - 40.0).abs() < 0.01);
    }
}
