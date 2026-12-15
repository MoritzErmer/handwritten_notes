//! Handwriting cleanup: smoothing the jitter out of freshly written strokes and straightening slanted lines of
//! handwriting.

// Imports
use p2d::math::Vector2;
use rnote_compose::penpath::{Element, PenPath, Segment};
use rnote_compose::shapes::CubicBezier;

/// Smooth the elements of a handwritten stroke with a gaussian kernel along the arc length.
///
/// `sigma` is the standard deviation of the kernel in document coordinates. The first and last element stay where
/// they are, and the kernel shrinks towards the ends so that the stroke does not get shorter.
pub(crate) fn smooth_elements(elements: &[Element], sigma: f64) -> Vec<Element> {
    // Drop (nearly) duplicate positions, they would only add weight to resting points.
    let mut deduped: Vec<Element> = Vec::with_capacity(elements.len());
    for el in elements {
        match deduped.last() {
            Some(last) if (last.pos - el.pos).length() < 1e-6 => {}
            _ => deduped.push(*el),
        }
    }
    if deduped.len() < 3 || !sigma.is_finite() || sigma <= 0.0 {
        return deduped;
    }

    let mut arc = Vec::with_capacity(deduped.len());
    let mut s = 0.0;
    arc.push(0.0);
    for w in deduped.windows(2) {
        s += (w[1].pos - w[0].pos).length();
        arc.push(s);
    }
    let total = s;

    let n = deduped.len();
    let mut smoothed = Vec::with_capacity(n);
    smoothed.push(deduped[0]);
    for i in 1..n - 1 {
        let s_i = arc[i];
        // Keep the window symmetric, so the ends don't get pulled inwards.
        let radius = (3.0 * sigma).min(s_i).min(total - s_i);
        if radius <= 0.0 {
            smoothed.push(deduped[i]);
            continue;
        }
        let local_sigma = sigma.min(radius / 2.0).max(1e-9);
        let denom = 2.0 * local_sigma * local_sigma;

        let mut pos_sum = Vector2::ZERO;
        let mut pressure_sum = 0.0;
        let mut weight_sum = 0.0;
        let mut accumulate = |j: usize| {
            let d = arc[j] - s_i;
            let w = (-(d * d) / denom).exp();
            pos_sum += deduped[j].pos * w;
            pressure_sum += deduped[j].pressure * w;
            weight_sum += w;
        };
        accumulate(i);
        let mut j = i;
        while j > 0 && s_i - arc[j - 1] <= radius {
            j -= 1;
            accumulate(j);
        }
        let mut j = i;
        while j + 1 < n && arc[j + 1] - s_i <= radius {
            j += 1;
            accumulate(j);
        }

        smoothed.push(Element::new(
            pos_sum / weight_sum,
            pressure_sum / weight_sum,
        ));
    }
    smoothed.push(deduped[n - 1]);
    smoothed
}

/// Build a pen path through the elements with smooth (catmull-rom) curves between them.
pub(crate) fn smooth_path_from_elements(elements: &[Element]) -> Option<PenPath> {
    let first = *elements.first()?;
    if elements.len() < 3 {
        return PenPath::try_from_elements(elements.iter().copied());
    }
    let n = elements.len();
    let pos = |i: isize| -> Vector2 { elements[i.clamp(0, n as isize - 1) as usize].pos };

    let segments = (0..n - 1).map(|i| {
        let i = i as isize;
        let end = elements[i as usize + 1];
        match CubicBezier::new_w_catmull_rom(pos(i - 1), pos(i), pos(i + 1), pos(i + 2)) {
            Some(cubbez) => Segment::CubBezTo {
                cp1: cubbez.cp1,
                cp2: cubbez.cp2,
                end,
            },
            None => Segment::LineTo { end },
        }
    });

    Some(PenPath::new_w_segments(first, segments))
}

/// The steepest slant (in radians) that is detected and straightened.
pub(crate) const MAX_SKEW_ANGLE: f64 = 25.0 * std::f64::consts::PI / 180.0;
/// Slants smaller than this (in radians) are left alone.
pub(crate) const MIN_SKEW_ANGLE: f64 = 0.3 * std::f64::consts::PI / 180.0;
const SKEW_ANGLE_STEP: f64 = 0.25 * std::f64::consts::PI / 180.0;

/// Estimate the angle (in radians) in which handwriting is slanted, using the projection profile.
///
/// For every candidate angle the points are projected onto the axis perpendicular to that direction. Lines of
/// writing pile up in few, crowded bins when the direction matches the writing direction. `bin_size` is the size of
/// the bins of that histogram in document coordinates and should be a fraction of the line height.
///
/// A positive angle means the writing goes downwards to the right (in document coordinates, y pointing down).
pub(crate) fn estimate_skew(points: &[Vector2], bin_size: f64, max_angle: f64) -> f64 {
    if points.len() < 3 || !bin_size.is_finite() || bin_size <= 0.0 {
        return 0.0;
    }
    let center = points.iter().copied().sum::<Vector2>() / points.len() as f64;

    let score = |angle: f64| -> f64 {
        let (sin, cos) = angle.sin_cos();
        let mut bins: std::collections::HashMap<i64, f64> = std::collections::HashMap::new();
        for p in points {
            let d = *p - center;
            let y = -d.x * sin + d.y * cos;
            *bins.entry((y / bin_size).floor() as i64).or_default() += 1.0;
        }
        bins.values().map(|c| c * c).sum()
    };

    // Search outwards from zero, so that among (nearly) equal scores the smallest correction wins.
    let mut best_angle = 0.0;
    let mut best_score = score(0.0);
    let steps = (max_angle / SKEW_ANGLE_STEP).floor() as i64;
    for k in 1..=steps {
        for angle in [k as f64 * SKEW_ANGLE_STEP, -(k as f64) * SKEW_ANGLE_STEP] {
            let s = score(angle);
            if s > best_score * 1.0001 {
                best_score = s;
                best_angle = angle;
            }
        }
    }
    best_angle
}

/// A piece of handwriting that takes part in straightening.
#[derive(Debug, Clone)]
pub(crate) struct WritingItem {
    pub(crate) points: Vec<Vector2>,
}

impl WritingItem {
    fn projected_range(&self, angle: f64) -> (f64, f64) {
        let (sin, cos) = angle.sin_cos();
        self.points
            .iter()
            .map(|p| -p.x * sin + p.y * cos)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), y| {
                (lo.min(y), hi.max(y))
            })
    }

    fn projected_extent_along(&self, angle: f64) -> (f64, f64) {
        let (sin, cos) = angle.sin_cos();
        self.points
            .iter()
            .map(|p| p.x * cos + p.y * sin)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                (lo.min(x), hi.max(x))
            })
    }
}

/// One line of handwriting that should be rotated by `angle` around `center` to become horizontal.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LineCorrection {
    /// Indices into the items that were passed to [straighten_lines].
    pub(crate) items: Vec<usize>,
    pub(crate) angle: f64,
    pub(crate) center: Vector2,
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    Some(values[values.len() / 2])
}

/// Group the handwriting into lines and work out for each line how it has to be rotated to become horizontal.
///
/// Lines that are already straight are left out.
pub(crate) fn straighten_lines(items: &[WritingItem]) -> Vec<LineCorrection> {
    let items_w_points: Vec<usize> = (0..items.len())
        .filter(|&i| !items[i].points.is_empty())
        .collect();
    if items_w_points.is_empty() {
        return vec![];
    }

    // A typical letter height, from the median stroke height. Small strokes (dots, commas) are left out.
    let heights: Vec<f64> = items_w_points
        .iter()
        .map(|&i| {
            let (lo, hi) = items[i].projected_range(0.0);
            hi - lo
        })
        .collect();
    let max_height = heights.iter().copied().fold(0.0, f64::max);
    let letter_height = median(
        heights
            .iter()
            .copied()
            .filter(|h| *h >= max_height * 0.2)
            .collect(),
    )
    .unwrap_or(max_height)
    .max(1.0);
    let bin_size = (letter_height / 4.0).max(0.5);

    // The overall slant, used to tell the lines apart.
    let all_points: Vec<Vector2> = items_w_points
        .iter()
        .flat_map(|&i| items[i].points.iter().copied())
        .collect();
    let global_angle = estimate_skew(&all_points, bin_size, MAX_SKEW_ANGLE);

    // Strokes belong to the same line when they sit next to each other and overlap across the writing direction.
    // Following neighbors this way also keeps strongly slanted lines together.
    struct Extent {
        item: usize,
        across: (f64, f64),
        along: (f64, f64),
    }
    let extents: Vec<Extent> = items_w_points
        .iter()
        .map(|&i| Extent {
            item: i,
            across: items[i].projected_range(global_angle),
            along: items[i].projected_extent_along(global_angle),
        })
        .collect();
    let is_mark = |e: &Extent| {
        let height = e.across.1 - e.across.0;
        let width = e.along.1 - e.along.0;
        height < letter_height * 0.5 && width < letter_height
    };
    let gap = |a: (f64, f64), b: (f64, f64)| (a.0.max(b.0) - a.1.min(b.1)).max(0.0);
    let overlap = |a: (f64, f64), b: (f64, f64)| (a.1.min(b.1) - a.0.max(b.0)).max(0.0);

    let mut parent: Vec<usize> = (0..extents.len()).collect();
    fn find(parent: &mut [usize], i: usize) -> usize {
        let mut root = i;
        while parent[root] != root {
            root = parent[root];
        }
        let mut i = i;
        while parent[i] != root {
            let next = parent[i];
            parent[i] = root;
            i = next;
        }
        root
    }
    for a in 0..extents.len() {
        if is_mark(&extents[a]) {
            continue;
        }
        for b in a + 1..extents.len() {
            if is_mark(&extents[b]) {
                continue;
            }
            let (ea, eb) = (&extents[a], &extents[b]);
            let min_height = (ea.across.1 - ea.across.0)
                .min(eb.across.1 - eb.across.0)
                .max(1e-6);
            if gap(ea.along, eb.along) <= letter_height * 2.5
                && overlap(ea.across, eb.across) >= min_height * 0.3
            {
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                parent[ra] = rb;
            }
        }
    }
    // Small marks (dots, commas, accents) go with the closest line, so they move along with it.
    for m in 0..extents.len() {
        if !is_mark(&extents[m]) {
            continue;
        }
        let em = &extents[m];
        let closest = (0..extents.len())
            .filter(|&o| !is_mark(&extents[o]))
            .map(|o| {
                let eo = &extents[o];
                let dist = gap(em.across, eo.across).hypot(gap(em.along, eo.along));
                (o, dist)
            })
            .filter(|(_, dist)| *dist <= letter_height)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((o, _)) = closest {
            let (rm, ro) = (find(&mut parent, m), find(&mut parent, o));
            parent[rm] = ro;
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (e, extent) in extents.iter().enumerate() {
        let root = find(&mut parent, e);
        groups.entry(root).or_default().push(extent.item);
    }
    let lines: Vec<Vec<usize>> = groups.into_values().collect();

    lines
        .into_iter()
        .filter_map(|line| {
            let points: Vec<Vector2> = line
                .iter()
                .flat_map(|&i| items[i].points.iter().copied())
                .collect();
            let (lo, hi) = line
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |acc, &i| {
                    let (lo, hi) = items[i].projected_extent_along(global_angle);
                    (acc.0.min(lo), acc.1.max(hi))
                });
            // Short lines (a single letter or word) don't tell their own slant reliably, use the overall one.
            let angle = if hi - lo >= letter_height * 4.0 {
                estimate_skew(&points, bin_size, MAX_SKEW_ANGLE)
            } else {
                global_angle
            };
            if angle.abs() < MIN_SKEW_ANGLE {
                return None;
            }
            let (mins, maxs) = points.iter().fold(
                (
                    Vector2::splat(f64::INFINITY),
                    Vector2::splat(f64::NEG_INFINITY),
                ),
                |(mins, maxs), p| (mins.min(*p), maxs.max(*p)),
            );
            Some(LineCorrection {
                items: line,
                angle: -angle,
                center: (mins + maxs) * 0.5,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rnote_compose::Transformable;

    /// A wavy pseudo handwriting line along the x axis, with letters of height ~10.
    fn handwriting_line(x0: f64, y0: f64, len: f64, angle: f64) -> Vec<WritingItem> {
        let mut items = vec![];
        let mut x = 0.0;
        while x < len {
            // one "letter": a small loop of points
            let mut points = vec![];
            for k in 0..40 {
                let t = k as f64 / 40.0 * std::f64::consts::TAU;
                let p = Vector2::new(x + 3.0 + 3.0 * t.cos(), -5.0 + 5.0 * t.sin());
                points.push(p);
            }
            let center = Vector2::new(x0, y0);
            let points = points
                .into_iter()
                .map(|p| {
                    let mut el = Element::new(p + center, 0.5);
                    el.rotate(angle, center);
                    el.pos
                })
                .collect();
            items.push(WritingItem { points });
            x += 8.0;
        }
        items
    }

    fn rotate_items(items: &mut [WritingItem], corrections: &[LineCorrection]) {
        for c in corrections {
            for &i in &c.items {
                for p in items[i].points.iter_mut() {
                    let mut el = Element::new(*p, 0.5);
                    el.rotate(c.angle, c.center);
                    *p = el.pos;
                }
            }
        }
    }

    #[test]
    fn skew_of_slanted_line_is_found() {
        for deg in [-12.0f64, -5.0, 3.0, 8.0] {
            let items = handwriting_line(0.0, 0.0, 200.0, deg.to_radians());
            let points: Vec<Vector2> = items.iter().flat_map(|i| i.points.clone()).collect();
            let found = estimate_skew(&points, 2.5, MAX_SKEW_ANGLE).to_degrees();
            assert!((found - deg).abs() < 1.0, "expected {deg}, found {found}");
        }
    }

    #[test]
    fn straight_line_stays() {
        let items = handwriting_line(0.0, 0.0, 200.0, 0.0);
        assert!(straighten_lines(&items).is_empty());
    }

    #[test]
    fn two_lines_with_different_slants_are_straightened() {
        let mut items = handwriting_line(0.0, 0.0, 200.0, 6f64.to_radians());
        let first_len = items.len();
        items.extend(handwriting_line(0.0, 60.0, 200.0, -4f64.to_radians()));

        let corrections = straighten_lines(&items);
        assert_eq!(corrections.len(), 2);
        rotate_items(&mut items, &corrections);

        for line in [&items[..first_len], &items[first_len..]] {
            let points: Vec<Vector2> = line.iter().flat_map(|i| i.points.clone()).collect();
            let skew = estimate_skew(&points, 2.5, MAX_SKEW_ANGLE).to_degrees();
            assert!(skew.abs() < 1.0, "line still slanted by {skew}");
        }
    }

    #[test]
    fn dots_move_with_their_line() {
        let mut items = handwriting_line(0.0, 0.0, 200.0, 5f64.to_radians());
        let n = items.len();
        // a dot above the fifth letter
        let mut dot = Element::new(Vector2::new(35.0, -14.0), 0.5);
        dot.rotate(5f64.to_radians(), Vector2::ZERO);
        items.push(WritingItem {
            points: vec![dot.pos, dot.pos + Vector2::new(0.5, 0.5)],
        });

        let corrections = straighten_lines(&items);
        assert_eq!(corrections.len(), 1);
        assert!(corrections[0].items.contains(&n));
    }

    #[test]
    fn smoothing_keeps_ends_and_reduces_jitter() {
        let elements: Vec<Element> = (0..100)
            .map(|i| {
                let jitter = if i % 2 == 0 { 0.8 } else { -0.8 };
                Element::new(Vector2::new(i as f64, jitter), 0.5)
            })
            .collect();
        let smoothed = smooth_elements(&elements, 2.0);
        assert_eq!(smoothed.first().unwrap().pos, elements.first().unwrap().pos);
        assert_eq!(smoothed.last().unwrap().pos, elements.last().unwrap().pos);
        let max_dev = smoothed[10..90]
            .iter()
            .map(|e| e.pos.y.abs())
            .fold(0.0, f64::max);
        assert!(max_dev < 0.1, "jitter left: {max_dev}");
        assert!(smooth_path_from_elements(&smoothed).is_some());
    }

    #[test]
    fn smoothing_short_strokes_is_harmless() {
        let elements = vec![Element::new(Vector2::new(1.0, 1.0), 0.5)];
        assert_eq!(smooth_elements(&elements, 2.0).len(), 1);
        assert!(smooth_path_from_elements(&elements).is_some());
        assert!(smooth_path_from_elements(&[]).is_none());
    }
}
