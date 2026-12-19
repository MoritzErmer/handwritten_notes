//! Handschrift in Text umwandeln.
//!
//! Unter Windows erkennt die Handschrifterkennung von Windows (Windows Ink) die Wörter. Sie arbeitet direkt mit den
//! Strichen (Punkte und Druck), nicht mit einem Bild, läuft ohne Internet und kennt die Sprachen, deren
//! Handschrift-Paket installiert ist. Auf anderen Systemen gibt es keine Erkennung.

pub(crate) use rnote_engine::engine::HandwritingStroke as InkInput;
pub(crate) use rnote_engine::engine::textsearch::RecognizedWord;

#[derive(Debug, thiserror::Error)]
pub(crate) enum RecognitionError {
    #[cfg_attr(windows, allow(dead_code))]
    #[error("handwriting recognition is only available on Windows")]
    Unsupported,
    #[cfg_attr(not(windows), allow(dead_code))]
    #[error("no handwriting recognizer is installed")]
    NoRecognizer,
    #[cfg_attr(not(windows), allow(dead_code))]
    #[error("handwriting recognition failed: {0}")]
    Failed(String),
}

/// Ob dieses System Handschrift erkennen kann.
pub(crate) fn is_supported() -> bool {
    cfg!(windows)
}

/// Erkennt die Wörter in den Strichen. Blockiert, deshalb nur in einem Hintergrund-Thread aufrufen.
///
/// `language` wählt die Erkennung, deren Name das enthält (z. B. "Deutsch"); passt keine, nimmt Windows seine
/// voreingestellte.
pub(crate) fn recognize(
    strokes: &[InkInput],
    language: Option<&str>,
) -> Result<Vec<RecognizedWord>, RecognitionError> {
    if strokes.iter().all(|s| s.points.is_empty()) {
        return Ok(vec![]);
    }
    #[cfg(windows)]
    {
        windows_ink::recognize(strokes, language)
    }
    #[cfg(not(windows))]
    {
        let _ = language;
        Err(RecognitionError::Unsupported)
    }
}

/// Die Namen der installierten Handschrifterkennungen.
#[allow(dead_code)]
pub(crate) fn recognizer_names() -> Vec<String> {
    #[cfg(windows)]
    {
        windows_ink::recognizer_names().unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        vec![]
    }
}

#[cfg(windows)]
mod windows_ink {
    use super::{InkInput, RecognitionError, RecognizedWord};
    use p2d::bounding_volume::Aabb;
    use p2d::math::Vector2;
    use windows::Foundation::Point;
    use windows::UI::Input::Inking::{
        InkPoint, InkRecognitionTarget, InkRecognizer, InkRecognizerContainer, InkStrokeBuilder,
        InkStrokeContainer,
    };
    use windows_collections::IIterable;
    use windows_numerics::Matrix3x2;

    fn failed(e: windows_core::Error) -> RecognitionError {
        RecognitionError::Failed(e.message())
    }

    /// Namen, an denen die deutsche Erkennung zu erkennen ist, falls keine Sprache gewählt ist.
    const GERMAN_NAMES: [&str; 2] = ["Deutsch", "German"];

    pub(super) fn recognizer_names() -> windows_core::Result<Vec<String>> {
        let container = InkRecognizerContainer::new()?;
        let recognizers = container.GetRecognizers()?;
        let mut names = vec![];
        for recognizer in recognizers {
            names.push(recognizer.Name()?.to_string_lossy());
        }
        Ok(names)
    }

    fn pick_recognizer(
        container: &InkRecognizerContainer,
        language: Option<&str>,
    ) -> Result<Option<InkRecognizer>, RecognitionError> {
        let recognizers = container.GetRecognizers().map_err(failed)?;
        if recognizers.Size().map_err(failed)? == 0 {
            return Err(RecognitionError::NoRecognizer);
        }
        let wanted: Vec<String> = match language {
            Some(language) if !language.trim().is_empty() => vec![language.trim().to_lowercase()],
            _ => GERMAN_NAMES.iter().map(|n| n.to_lowercase()).collect(),
        };
        for recognizer in recognizers {
            let name = recognizer
                .Name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if wanted.iter().any(|w| name.contains(w.as_str())) {
                return Ok(Some(recognizer));
            }
        }
        Ok(None)
    }

    pub(super) fn recognize(
        strokes: &[InkInput],
        language: Option<&str>,
    ) -> Result<Vec<RecognizedWord>, RecognitionError> {
        // In Koordinaten nahe am Ursprung rechnen, lange Dokumente haben sehr große y-Werte.
        let (origin_x, origin_y) = strokes
            .iter()
            .flat_map(|s| s.points.iter())
            .fold((f64::MAX, f64::MAX), |(x, y), p| (x.min(p.0), y.min(p.1)));

        let builder = InkStrokeBuilder::new().map_err(failed)?;
        let ink = InkStrokeContainer::new().map_err(failed)?;
        let mut added = 0;
        for stroke in strokes {
            if stroke.points.is_empty() {
                continue;
            }
            let mut points = Vec::with_capacity(stroke.points.len().max(2));
            for &(x, y, pressure) in &stroke.points {
                let point = InkPoint::CreateInkPoint(
                    Point {
                        X: (x - origin_x) as f32,
                        Y: (y - origin_y) as f32,
                    },
                    pressure.clamp(0.05, 1.0) as f32,
                )
                .map_err(failed)?;
                points.push(Some(point));
            }
            if points.len() == 1 {
                // Ein Punkt allein (i-Punkt) braucht einen zweiten, sonst entsteht kein Strich.
                points.push(points[0].clone());
            }
            let iterable = IIterable::<InkPoint>::from(points);
            let ink_stroke = builder
                .CreateStrokeFromInkPoints(&iterable, Matrix3x2::identity())
                .map_err(failed)?;
            ink.AddStroke(&ink_stroke).map_err(failed)?;
            added += 1;
        }
        if added == 0 {
            return Ok(vec![]);
        }

        let recognizer_container = InkRecognizerContainer::new().map_err(failed)?;
        if let Some(recognizer) = pick_recognizer(&recognizer_container, language)? {
            recognizer_container
                .SetDefaultRecognizer(&recognizer)
                .map_err(failed)?;
        }
        let results = recognizer_container
            .RecognizeAsync(&ink, InkRecognitionTarget::All)
            .map_err(failed)?
            .join()
            .map_err(failed)?;

        let mut words = vec![];
        for result in results {
            let candidates: Vec<String> = result
                .GetTextCandidates()
                .map_err(failed)?
                .into_iter()
                .map(|c| c.to_string_lossy())
                .filter(|c| !c.trim().is_empty())
                .collect();
            let Some((text, alternatives)) = candidates.split_first() else {
                continue;
            };
            let rect = result.BoundingRect().map_err(failed)?;
            let min_x = rect.X as f64 + origin_x;
            let min_y = rect.Y as f64 + origin_y;
            words.push(RecognizedWord {
                text: text.clone(),
                alternatives: alternatives
                    .iter()
                    .filter(|a| *a != text)
                    .cloned()
                    .collect(),
                bounds: Aabb::new(
                    Vector2::new(min_x, min_y),
                    Vector2::new(min_x + rect.Width as f64, min_y + rect.Height as f64),
                ),
            });
        }
        Ok(words)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Ein senkrechter Strich und ein Kreis daneben, etwa "lo".
    fn sample_strokes() -> Vec<InkInput> {
        let line = (0..=20)
            .map(|i| (10.0, 10.0 + i as f64 * 2.0, 0.6))
            .collect();
        let circle = (0..=36)
            .map(|i| {
                let a = i as f64 / 36.0 * std::f64::consts::TAU;
                (40.0 + 10.0 * a.cos(), 40.0 + 10.0 * a.sin(), 0.6)
            })
            .collect();
        vec![InkInput { points: line }, InkInput { points: circle }]
    }

    #[test]
    fn windows_recognizes_simple_strokes() {
        let names = recognizer_names();
        println!("installed recognizers: {names:?}");
        assert!(!names.is_empty(), "no handwriting recognizer installed");
        let words = recognize(&sample_strokes(), None).expect("recognition failed");
        println!("recognized: {words:?}");
        assert!(!words.is_empty());
        let bounds = words[0].bounds;
        assert!(
            bounds.mins[0] >= -10.0 && bounds.maxs[0] <= 80.0,
            "{bounds:?}"
        );
    }
}
