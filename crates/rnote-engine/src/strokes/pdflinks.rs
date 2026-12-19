//! Links and the table of contents (outline) of imported PDF pages.
//!
//! The PDF itself is not kept in the document, only the rendered pages. So the links and the outline are read
//! on import and stored on the page strokes. Positions are stored relative to the page (0.0 to 1.0, before any
//! rotation in the app), so they stay correct when the page is moved, scaled or rotated.

// Imports
use hayro::hayro_syntax;
use hayro_syntax::Pdf;
use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Rect};
use hayro_syntax::page::Page;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Upper bound for outline entries, protects against broken or cyclic outlines.
const MAX_OUTLINE_ENTRIES: usize = 10_000;
/// Upper bound for the depth when walking name trees and outlines.
const MAX_DEPTH: usize = 64;

/// Where a link or an outline entry leads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename = "pdf_link_target")]
pub enum PdfLinkTarget {
    /// A web address or another URI, opened outside the app.
    #[serde(rename = "uri")]
    Uri(String),
    /// A page of the same PDF.
    #[serde(rename = "page")]
    Page {
        /// The index of the page in the PDF, starting at 0.
        #[serde(rename = "page")]
        page: u32,
        /// The position on the page to scroll to, relative to the page height (0.0 is the top).
        #[serde(rename = "y", default, skip_serializing_if = "Option::is_none")]
        y: Option<f64>,
    },
}

/// A link area on a PDF page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename = "pdf_link")]
pub struct PdfLink {
    /// The area of the link relative to the page: min x, min y, max x, max y, each from 0.0 to 1.0, y pointing down.
    #[serde(rename = "rect")]
    pub rect: [f64; 4],
    #[serde(rename = "target")]
    pub target: PdfLinkTarget,
}

impl PdfLink {
    /// Whether the link contains the point given relative to the page.
    pub fn contains(&self, u: f64, v: f64) -> bool {
        u >= self.rect[0] && u <= self.rect[2] && v >= self.rect[1] && v <= self.rect[3]
    }
}

/// An entry of the table of contents of a PDF.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename = "pdf_outline_entry")]
pub struct PdfOutlineEntry {
    #[serde(rename = "title")]
    pub title: String,
    /// The nesting level, 0 for top level entries.
    #[serde(rename = "level")]
    pub level: u32,
    #[serde(rename = "target")]
    pub target: PdfLinkTarget,
}

/// What is known about an imported PDF page besides its picture.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename = "pdf_page_info")]
pub struct PdfPageInfo {
    /// Identifies the import the page came from. Pages imported together share it, so links between pages
    /// of the same PDF can be followed.
    #[serde(rename = "source_id")]
    pub source_id: u64,
    /// The title of the PDF, or its file name, if known. Only set on the first imported page.
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The index of the page in the PDF, starting at 0.
    #[serde(rename = "page_index")]
    pub page_index: u32,
    #[serde(rename = "links", skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<PdfLink>,
    /// The table of contents of the whole PDF. Only set on the first imported page.
    #[serde(rename = "outline", skip_serializing_if = "Vec::is_empty")]
    pub outline: Vec<PdfOutlineEntry>,
}

/// Reads the links of the pages in the range and the outline of the PDF.
///
/// Returns one entry per page in the range that exists in the PDF, in order. The outline goes on the first one.
pub fn extract_pdf_page_infos(pdf: &Pdf, page_range: Range<usize>) -> Vec<PdfPageInfo> {
    let pages = pdf.pages();
    let source_id = rand::random::<u64>();
    let page_ids: HashMap<ObjectIdentifier, usize> = pages
        .iter()
        .enumerate()
        .filter_map(|(i, page)| page.raw().obj_id().map(|id| (id, i)))
        .collect();
    let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id());
    let resolver = DestResolver {
        pages,
        page_ids: &page_ids,
        catalog: catalog.clone(),
    };

    let mut infos: Vec<PdfPageInfo> = page_range
        .filter_map(|page_i| {
            let page = pages.get(page_i)?;
            Some(PdfPageInfo {
                source_id,
                title: None,
                page_index: page_i as u32,
                links: page_links(page, &resolver),
                outline: vec![],
            })
        })
        .collect();

    if let Some(first) = infos.first_mut() {
        if let Some(catalog) = catalog.as_ref() {
            first.outline = outline(catalog, &resolver);
        }
        first.title = pdf
            .metadata()
            .title
            .as_ref()
            .map(|t| decode_text_string(t))
            .filter(|t| !t.trim().is_empty());
    }
    infos
}

struct DestResolver<'a, 'p> {
    pages: &'p [Page<'a>],
    page_ids: &'p HashMap<ObjectIdentifier, usize>,
    catalog: Option<Dict<'a>>,
}

impl<'a> DestResolver<'a, '_> {
    /// Resolves an action dictionary (`/A`).
    fn action(&self, action: &Dict<'a>) -> Option<PdfLinkTarget> {
        let kind = action.get::<Name<'_>>(b"S")?;
        match kind.as_ref() {
            b"URI" => {
                let uri = action.get::<hayro_syntax::object::String<'_>>(b"URI")?;
                let uri = String::from_utf8_lossy(uri.as_bytes()).trim().to_string();
                (!uri.is_empty()).then_some(PdfLinkTarget::Uri(uri))
            }
            b"GoTo" => self.dest(action.get::<Object<'_>>(b"D")?, 0),
            _ => None,
        }
    }

    /// Resolves a destination: an explicit array, a named destination, or a dict with `/D`.
    fn dest(&self, dest: Object<'a>, depth: usize) -> Option<PdfLinkTarget> {
        if depth > 4 {
            return None;
        }
        match dest {
            Object::Array(array) => self.explicit_dest(&array),
            Object::Dict(dict) => self.dest(dict.get::<Object<'_>>(b"D")?, depth + 1),
            Object::Name(name) => {
                let dests = self.catalog.as_ref()?.get::<Dict<'_>>(b"Dests")?;
                self.dest(dests.get::<Object<'_>>(name.as_ref())?, depth + 1)
            }
            Object::String(string) => {
                let tree = self
                    .catalog
                    .as_ref()?
                    .get::<Dict<'_>>(b"Names")?
                    .get::<Dict<'_>>(b"Dests")?;
                let found = lookup_name_tree(&tree, string.as_bytes(), 0)?;
                self.dest(found, depth + 1)
            }
            _ => None,
        }
    }

    /// `[page /XYZ left top zoom]`, `[page /FitH top]`, `[page /FitR left bottom right top]`, ...
    fn explicit_dest(&self, array: &Array<'a>) -> Option<PdfLinkTarget> {
        let mut items = array.raw_iter();
        let page_index = match items.next()? {
            MaybeRef::Ref(r) => *self.page_ids.get(&ObjectIdentifier::from(r))?,
            // Some files use the page number instead of a reference.
            MaybeRef::NotRef(Object::Number(n)) => usize::try_from(n.as_i64()).ok()?,
            MaybeRef::NotRef(Object::Dict(d)) => *self.page_ids.get(&d.obj_id()?)?,
            _ => return None,
        };
        if page_index >= self.pages.len() {
            return None;
        }
        let kind = match items.next() {
            Some(MaybeRef::NotRef(Object::Name(name))) => name.as_ref().to_vec(),
            _ => vec![],
        };
        let numbers: Vec<Option<f64>> = items
            .map(|item| match item {
                MaybeRef::NotRef(Object::Number(n)) => Some(n.as_f64()),
                _ => None,
            })
            .collect();
        let top = match kind.as_slice() {
            b"XYZ" => numbers.get(1).copied().flatten(),
            b"FitH" | b"FitBH" => numbers.first().copied().flatten(),
            b"FitR" => numbers.get(3).copied().flatten(),
            _ => None,
        };
        let y = top.and_then(|top| {
            let page = &self.pages[page_index];
            let (_, v) = page_relative(page, 0.0, top)?;
            Some(v.clamp(0.0, 1.0))
        });
        Some(PdfLinkTarget::Page {
            page: page_index as u32,
            y,
        })
    }
}

/// Maps a point from PDF user space to the page relative coordinates of the rendered page.
fn page_relative(page: &Page<'_>, x: f64, y: f64) -> Option<(f64, f64)> {
    let [a, b, c, d, e, f] = page.initial_transform(true).as_coeffs();
    let (width, height) = page.render_dimensions();
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let rx = a * x + c * y + e;
    let ry = b * x + d * y + f;
    Some((rx / width as f64, ry / height as f64))
}

fn page_links<'a>(page: &Page<'a>, resolver: &DestResolver<'a, '_>) -> Vec<PdfLink> {
    let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else {
        return vec![];
    };
    annots
        .iter::<Dict<'_>>()
        .filter_map(|annot| {
            if annot.get::<Name<'_>>(b"Subtype")?.as_ref() != b"Link" {
                return None;
            }
            let target = if let Some(action) = annot.get::<Dict<'_>>(b"A") {
                resolver.action(&action)?
            } else {
                resolver.dest(annot.get::<Object<'_>>(b"Dest")?, 0)?
            };
            let rect = annot.get::<Rect>(b"Rect")?;
            let (u0, v0) = page_relative(page, rect.x0, rect.y0)?;
            let (u1, v1) = page_relative(page, rect.x1, rect.y1)?;
            let rect = [u0.min(u1), v0.min(v1), u0.max(u1), v0.max(v1)];
            if !rect.iter().all(|c| c.is_finite()) || rect[2] <= rect[0] || rect[3] <= rect[1] {
                return None;
            }
            Some(PdfLink { rect, target })
        })
        .collect()
}

fn outline<'a>(catalog: &Dict<'a>, resolver: &DestResolver<'a, '_>) -> Vec<PdfOutlineEntry> {
    let mut entries = vec![];
    let Some(outlines) = catalog.get::<Dict<'_>>(b"Outlines") else {
        return entries;
    };
    let mut visited = HashSet::new();
    if let Some(first) = outlines.get::<Dict<'_>>(b"First") {
        outline_level(first, 0, resolver, &mut visited, &mut entries);
    }
    entries
}

fn outline_level<'a>(
    first: Dict<'a>,
    level: u32,
    resolver: &DestResolver<'a, '_>,
    visited: &mut HashSet<ObjectIdentifier>,
    entries: &mut Vec<PdfOutlineEntry>,
) {
    if level as usize > MAX_DEPTH {
        return;
    }
    let mut item = Some(first);
    while let Some(dict) = item {
        if entries.len() >= MAX_OUTLINE_ENTRIES {
            return;
        }
        if let Some(id) = dict.obj_id()
            && !visited.insert(id)
        {
            return;
        }
        let title = dict
            .get::<hayro_syntax::object::String<'_>>(b"Title")
            .map(|t| decode_text_string(t.as_bytes()))
            .unwrap_or_default();
        let target = if let Some(action) = dict.get::<Dict<'_>>(b"A") {
            resolver.action(&action)
        } else {
            dict.get::<Object<'_>>(b"Dest")
                .and_then(|dest| resolver.dest(dest, 0))
        };
        let title = title.trim().to_string();
        if let Some(target) = target
            && !title.is_empty()
        {
            entries.push(PdfOutlineEntry {
                title,
                level,
                target,
            });
        }
        if let Some(child) = dict.get::<Dict<'_>>(b"First") {
            outline_level(child, level + 1, resolver, visited, entries);
        }
        item = dict.get::<Dict<'_>>(b"Next");
    }
}

/// Finds a key in a name tree (`/Names` with key value pairs, `/Kids` with subtrees).
fn lookup_name_tree<'a>(node: &Dict<'a>, key: &[u8], depth: usize) -> Option<Object<'a>> {
    if depth > MAX_DEPTH {
        return None;
    }
    if let Some(names) = node.get::<Array<'_>>(b"Names") {
        let mut iter = names.iter::<Object<'_>>();
        while let Some(name) = iter.next() {
            let value = iter.next()?;
            if let Object::String(name) = name
                && name.as_bytes() == key
            {
                return Some(value);
            }
        }
    }
    if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
        for kid in kids.iter::<Dict<'_>>() {
            if let Some(limits) = kid.get::<Array<'_>>(b"Limits") {
                let limits: Vec<_> = limits.iter::<hayro_syntax::object::String<'_>>().collect();
                if limits.len() == 2 && (key < limits[0].as_bytes() || key > limits[1].as_bytes()) {
                    continue;
                }
            }
            if let Some(found) = lookup_name_tree(&kid, key, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

/// Decodes a PDF text string: UTF-16BE or UTF-8 with byte order mark, otherwise PDFDocEncoding.
pub(crate) fn decode_text_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else {
        // PDFDocEncoding matches Latin-1 for the printable characters that matter here.
        bytes
            .iter()
            .map(|&b| match b {
                0x18..=0x1F | 0x7F..=0xA0 => pdfdoc_special(b),
                _ => b as char,
            })
            .collect()
    }
}

fn pdfdoc_special(b: u8) -> char {
    match b {
        0x80 => '•',
        0x81 => '†',
        0x82 => '‡',
        0x83 => '…',
        0x84 => '—',
        0x85 => '–',
        0x86 => 'ƒ',
        0x87 => '⁄',
        0x88 => '‹',
        0x89 => '›',
        0x8A => '−',
        0x8B => '‰',
        0x8C => '„',
        0x8D => '“',
        0x8E => '”',
        0x8F => '‘',
        0x90 => '’',
        0x91 => '‚',
        0x92 => '™',
        0x93 => 'ﬁ',
        0x94 => 'ﬂ',
        0x95 => 'Ł',
        0x96 => 'Œ',
        0x97 => 'Š',
        0x98 => 'Ÿ',
        0x99 => 'Ž',
        0x9A => 'ı',
        0x9B => 'ł',
        0x9C => 'œ',
        0x9D => 'š',
        0x9E => 'ž',
        0xA0 => '€',
        _ => ' ',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_text_strings() {
        assert_eq!(decode_text_string(b"Kapitel 1"), "Kapitel 1");
        assert_eq!(
            decode_text_string(&[0xFE, 0xFF, 0x00, 0xC4, 0x00, 0x62]),
            "Äb"
        );
        assert_eq!(decode_text_string(&[0x84]), "—");
        assert_eq!(decode_text_string(&[0xE4]), "ä");
    }

    #[test]
    fn reads_links_and_outline() {
        let bytes = include_bytes!("testdata/pdf-links.pdf").to_vec();
        let pdf = Pdf::new(std::sync::Arc::new(bytes)).unwrap();
        let infos = extract_pdf_page_infos(&pdf, 0..2);
        assert_eq!(infos.len(), 2);
        let first = &infos[0];
        assert_eq!(first.title.as_deref(), Some("Testskript"));
        assert_eq!(first.page_index, 0);
        assert_eq!(infos[1].page_index, 1);
        assert_eq!(first.source_id, infos[1].source_id);
        assert!(infos[1].outline.is_empty());

        assert_eq!(first.links.len(), 2);
        let web = first
            .links
            .iter()
            .find(|l| matches!(l.target, PdfLinkTarget::Uri(_)))
            .unwrap();
        assert_eq!(
            web.target,
            PdfLinkTarget::Uri("https://example.org/".into())
        );
        // drawn at 72pt from the left, 60 to 80pt below the top of an A4 page
        assert!(
            (web.rect[0] - 72.0 / 595.2756).abs() < 1e-3,
            "{:?}",
            web.rect
        );
        assert!(
            (web.rect[1] - 60.0 / 841.8898).abs() < 1e-3,
            "{:?}",
            web.rect
        );
        let goto = first
            .links
            .iter()
            .find(|l| matches!(l.target, PdfLinkTarget::Page { .. }))
            .unwrap();
        match goto.target {
            PdfLinkTarget::Page { page, y } => {
                assert_eq!(page, 1);
                let y = y.unwrap();
                assert!((y - (1.0 - 440.9449 / 841.8898)).abs() < 1e-3, "{y}");
            }
            _ => unreachable!(),
        }

        let titles: Vec<(&str, u32)> = first
            .outline
            .iter()
            .map(|e| (e.title.as_str(), e.level))
            .collect();
        assert_eq!(
            titles,
            vec![
                ("Einleitung", 0),
                ("Kapitel 2 – Über", 0),
                ("Unterpunkt", 1)
            ]
        );
    }

    #[test]
    fn link_contains() {
        let link = PdfLink {
            rect: [0.1, 0.2, 0.3, 0.4],
            target: PdfLinkTarget::Uri("https://example.org".into()),
        };
        assert!(link.contains(0.2, 0.3));
        assert!(!link.contains(0.05, 0.3));
        assert!(!link.contains(0.2, 0.5));
    }
}
