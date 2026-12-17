//! Following links of imported PDF pages and reading their table of contents.

// Imports
use super::Engine;
use crate::strokes::Stroke;
use crate::strokes::pdflinks::{PdfLinkTarget, PdfPageInfo};
use p2d::bounding_volume::Aabb;
use p2d::math::Vector2;
use rnote_compose::shapes::Rectangle;

/// What happens when a link is followed.
#[derive(Debug, Clone, PartialEq)]
pub enum PdfLinkAction {
    /// Open a web address or another URI outside the app.
    OpenUri(String),
    /// Scroll to this position in the document.
    GoTo(Vector2),
}

/// An entry of the table of contents, ready to be shown.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfOutlineItem {
    pub title: String,
    pub level: u32,
    /// `None` when the target page was not imported or was deleted.
    pub action: Option<PdfLinkAction>,
}

/// The table of contents of one imported PDF.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfOutline {
    /// The title of the PDF, if it has one.
    pub title: Option<String>,
    pub items: Vec<PdfOutlineItem>,
}

/// The PDF information and the shape of a page stroke.
fn page_parts(stroke: &Stroke) -> Option<(&PdfPageInfo, &Rectangle)> {
    match stroke {
        Stroke::VectorImage(image) if image.pdf_page => {
            Some((image.pdf_info.as_deref()?, &image.rectangle))
        }
        Stroke::BitmapImage(image) if image.pdf_page => {
            Some((image.pdf_info.as_deref()?, &image.rectangle))
        }
        _ => None,
    }
}

/// Maps a document position to the position relative to the page (0.0 to 1.0), undoing moves, scaling and
/// rotation of the page.
fn page_relative(rectangle: &Rectangle, pos: Vector2) -> Option<(f64, f64)> {
    let half = rectangle.cuboid.half_extents;
    if half[0] <= 0.0 || half[1] <= 0.0 {
        return None;
    }
    let local = rectangle.affine.inverse().transform_point2(pos);
    Some((
        (local[0] + half[0]) / (2.0 * half[0]),
        (local[1] + half[1]) / (2.0 * half[1]),
    ))
}

/// Maps a page relative position to the document.
fn doc_pos(rectangle: &Rectangle, u: f64, v: f64) -> Vector2 {
    let half = rectangle.cuboid.half_extents;
    rectangle.affine.transform_point2(Vector2::new(
        (u * 2.0 - 1.0) * half[0],
        (v * 2.0 - 1.0) * half[1],
    ))
}

impl Engine {
    /// The link of an imported PDF page at the given document position, if there is one.
    pub fn pdf_link_at(&self, pos: Vector2) -> Option<PdfLinkAction> {
        let probe = Aabb::new(pos, pos);
        let keys = self
            .store
            .stroke_keys_as_rendered_intersecting_bounds(probe);
        // The topmost page wins.
        for key in keys.into_iter().rev() {
            let Some(stroke) = self.store.get_stroke_ref(key) else {
                continue;
            };
            let Some((info, rectangle)) = page_parts(stroke) else {
                continue;
            };
            let Some((u, v)) = page_relative(rectangle, pos) else {
                continue;
            };
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                continue;
            }
            let link = info.links.iter().find(|link| link.contains(u, v))?;
            return self.pdf_link_action(info.source_id, &link.target);
        }
        None
    }

    fn pdf_link_action(&self, source_id: u64, target: &PdfLinkTarget) -> Option<PdfLinkAction> {
        match target {
            PdfLinkTarget::Uri(uri) => Some(PdfLinkAction::OpenUri(uri.clone())),
            PdfLinkTarget::Page { page, y } => {
                let rectangle = self
                    .store
                    .stroke_keys_unordered()
                    .into_iter()
                    .find_map(|key| {
                        let (info, rectangle) = page_parts(self.store.get_stroke_ref(key)?)?;
                        (info.source_id == source_id && info.page_index == *page)
                            .then_some(*rectangle)
                    })?;
                // Scroll so that the target sits a little below the top of the view.
                let bounds = rectangle_bounds(&rectangle);
                let target_y = y
                    .map(|y| doc_pos(&rectangle, 0.0, y)[1].max(bounds.mins[1]))
                    .unwrap_or(bounds.mins[1]);
                let margin = if y.is_some() { 24.0 } else { 0.0 };
                Some(PdfLinkAction::GoTo(Vector2::new(
                    bounds.mins[0],
                    (target_y - margin).max(bounds.mins[1]),
                )))
            }
        }
    }

    /// The tables of contents of all imported PDFs in the document, from top to bottom.
    pub fn pdf_outlines(&self) -> Vec<PdfOutline> {
        let mut found: Vec<(f64, &PdfPageInfo)> = self
            .store
            .stroke_keys_unordered()
            .into_iter()
            .filter_map(|key| {
                let stroke = self.store.get_stroke_ref(key)?;
                let (info, rectangle) = page_parts(stroke)?;
                (!info.outline.is_empty()).then(|| (rectangle_bounds(rectangle).mins[1], info))
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found
            .into_iter()
            .map(|(_, info)| PdfOutline {
                title: info.title.clone(),
                items: info
                    .outline
                    .iter()
                    .map(|entry| PdfOutlineItem {
                        title: entry.title.clone(),
                        level: entry.level,
                        action: self.pdf_link_action(info.source_id, &entry.target),
                    })
                    .collect(),
            })
            .collect()
    }

    /// Whether any imported PDF page in the document has a table of contents.
    pub fn has_pdf_outline(&self) -> bool {
        self.store.stroke_keys_unordered().into_iter().any(|key| {
            self.store
                .get_stroke_ref(key)
                .and_then(page_parts)
                .is_some_and(|(info, _)| !info.outline.is_empty())
        })
    }
}

fn rectangle_bounds(rectangle: &Rectangle) -> Aabb {
    use rnote_compose::shapes::Shapeable;
    rectangle.bounds()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strokes::VectorImage;
    use crate::strokes::pdflinks::{PdfLink, PdfOutlineEntry};
    use rnote_compose::Transformable;

    fn page(mins: Vector2, size: Vector2, info: PdfPageInfo) -> Stroke {
        let mut image = VectorImage {
            intrinsic_size: size,
            rectangle: Rectangle::from_half_extents(mins + size * 0.5, size * 0.5),
            ..Default::default()
        };
        image.pdf_page = true;
        image.pdf_info = Some(Box::new(info));
        Stroke::VectorImage(image)
    }

    fn engine() -> Engine {
        let mut engine = Engine::default();
        let first = PdfPageInfo {
            source_id: 7,
            title: Some("Skript".into()),
            page_index: 0,
            links: vec![
                PdfLink {
                    rect: [0.0, 0.0, 0.5, 0.1],
                    target: PdfLinkTarget::Uri("https://example.org".into()),
                },
                PdfLink {
                    rect: [0.0, 0.5, 0.5, 0.6],
                    target: PdfLinkTarget::Page {
                        page: 1,
                        y: Some(0.5),
                    },
                },
            ],
            outline: vec![
                PdfOutlineEntry {
                    title: "Einleitung".into(),
                    level: 0,
                    target: PdfLinkTarget::Page { page: 0, y: None },
                },
                PdfOutlineEntry {
                    title: "Fehlt".into(),
                    level: 1,
                    target: PdfLinkTarget::Page { page: 5, y: None },
                },
            ],
        };
        let second = PdfPageInfo {
            source_id: 7,
            page_index: 1,
            ..Default::default()
        };
        engine.store.insert_stroke(
            page(Vector2::new(0.0, 0.0), Vector2::new(100.0, 200.0), first),
            None,
        );
        engine.store.insert_stroke(
            page(Vector2::new(0.0, 200.0), Vector2::new(100.0, 200.0), second),
            None,
        );
        engine
    }

    #[test]
    fn finds_links() {
        let engine = engine();
        assert_eq!(
            engine.pdf_link_at(Vector2::new(10.0, 10.0)),
            Some(PdfLinkAction::OpenUri("https://example.org".into()))
        );
        assert_eq!(engine.pdf_link_at(Vector2::new(80.0, 10.0)), None);
        match engine.pdf_link_at(Vector2::new(10.0, 110.0)) {
            Some(PdfLinkAction::GoTo(pos)) => {
                assert!((pos[1] - (300.0 - 24.0)).abs() < 1e-6, "{pos:?}");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn links_follow_rotation() {
        let mut engine = engine();
        let key = engine.store.stroke_keys_as_rendered()[0];
        let stroke = engine.store.get_stroke_mut(key).unwrap();
        // turn the first page by 180 degrees around its center: the top left link is now at the bottom right
        stroke.rotate(std::f64::consts::PI, Vector2::new(50.0, 100.0));
        assert_eq!(engine.pdf_link_at(Vector2::new(10.0, 10.0)), None);
        assert_eq!(
            engine.pdf_link_at(Vector2::new(90.0, 190.0)),
            Some(PdfLinkAction::OpenUri("https://example.org".into()))
        );
    }

    #[test]
    fn outline_resolves_pages() {
        let engine = engine();
        assert!(engine.has_pdf_outline());
        let outlines = engine.pdf_outlines();
        assert_eq!(outlines.len(), 1);
        assert_eq!(outlines[0].title.as_deref(), Some("Skript"));
        assert_eq!(
            outlines[0].items[0].action,
            Some(PdfLinkAction::GoTo(Vector2::new(0.0, 0.0)))
        );
        assert_eq!(outlines[0].items[1].action, None);
    }
}
