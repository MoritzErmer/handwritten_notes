//! Recognition of simple shapes in hand drawn strokes.
//!
//! Used by the brush for "hold to shape": when the pen is held still at the end of a stroke,
//! the stroke is replaced by a clean line, rectangle, triangle, circle or ellipse.

// Imports
use p2d::math::Vector2;
use std::f64::consts::{PI, TAU};

/// A recognized shape.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RecognizedShape {
    Line {
        start: Vector2,
        end: Vector2,
    },
    /// A closed polygon (triangle or rectangle). The vertices are not repeated at the end.
    Polygon {
        vertices: Vec<Vector2>,
    },
    Ellipse {
        center: Vector2,
        radii: Vector2,
        /// Rotation of the first radius axis, in radians.
        angle: f64,
    },
}

impl RecognizedShape {
    pub(crate) fn kind_name(&self) -> &'static str {
        match self {
            RecognizedShape::Line { .. } => "line",
            RecognizedShape::Polygon { vertices } if vertices.len() == 3 => "triangle",
            RecognizedShape::Polygon { .. } => "rectangle",
            RecognizedShape::Ellipse { radii, .. } if (radii.x - radii.y).abs() < 1e-9 => "circle",
            RecognizedShape::Ellipse { .. } => "ellipse",
        }
    }

    /// The outline of the shape as points. Closed shapes overlap a little at the end, but never end exactly on their first point.
    pub(crate) fn outline(&self) -> Vec<Vector2> {
        match self {
            RecognizedShape::Line { start, end } => vec![*start, *end],
            RecognizedShape::Polygon { vertices } => {
                // Start in the middle of the first edge and end a little past that point.
                // The path must not return exactly to its start position, because the smooth style skips such segments.
                // Starting on an edge also means that all corners are drawn as proper joins, without caps.
                let n = vertices.len();
                if n < 2 {
                    return vertices.clone();
                }
                let (a, b) = (vertices[0], vertices[1]);
                let mut points = vec![a + (b - a) * 0.5];
                points.extend(vertices.iter().skip(1).copied());
                points.push(a);
                points.push(a + (b - a) * 0.52);
                points
            }
            RecognizedShape::Ellipse {
                center,
                radii,
                angle,
            } => {
                const N: usize = 96;
                let rot = Vector2::from_angle(*angle);
                let at = |t: f64| {
                    *center + rot.rotate(Vector2::new(radii.x * t.cos(), radii.y * t.sin()))
                };
                // Overlap by half a step instead of returning exactly to the start, see above.
                (0..N)
                    .map(|i| at(TAU * (i as f64) / (N as f64)))
                    .chain(std::iter::once(at(TAU * (N as f64 + 0.5) / (N as f64))))
                    .collect()
            }
        }
    }
}

/// Adjusting a recognized shape with the pen after it snapped, until the pen is lifted.
///
/// - Line: the start stays, the end follows the pen.
/// - Rectangle: the corner nearest to the pen follows it, the opposite corner stays. The rectangle keeps its
///   orientation but may change its width and height.
/// - Triangle: the vertex nearest to the pen follows it, the vertex farthest from it stays. The triangle is only
///   scaled, so it keeps its proportions.
/// - Circle / ellipse: the center stays, the size follows the distance of the pen to it. The proportions stay.
#[derive(Debug, Clone)]
pub(crate) struct ShapeDrag {
    base: RecognizedShape,
    kind: DragKind,
}

#[derive(Debug, Clone)]
enum DragKind {
    LineEnd,
    RectangleCorner {
        /// Index of the dragged corner.
        grabbed: usize,
        anchor: Vector2,
        /// Direction of the edge from the anchor to the corner after the dragged one.
        dir_u: Vector2,
        /// Direction of the edge from the anchor to the corner before the dragged one.
        dir_v: Vector2,
    },
    Scale {
        anchor: Vector2,
        /// The point that follows the pen, before the drag.
        grab: Vector2,
    },
}

impl ShapeDrag {
    /// The smallest scale factor, so that a shape can't collapse to a point.
    const MIN_SCALE: f64 = 0.05;
    /// The smallest side length of a dragged rectangle.
    const MIN_SIDE: f64 = 1.0;

    /// Start adjusting `shape`, with the pen currently at `pen`.
    pub(crate) fn new(shape: &RecognizedShape, pen: Vector2) -> Self {
        let kind = match shape {
            RecognizedShape::Line { .. } => DragKind::LineEnd,
            RecognizedShape::Polygon { vertices } if vertices.len() == 4 => {
                let grabbed = nearest_index(vertices, pen);
                let anchor = vertices[(grabbed + 2) % 4];
                let after = vertices[(grabbed + 1) % 4];
                let before = vertices[(grabbed + 3) % 4];
                DragKind::RectangleCorner {
                    grabbed,
                    anchor,
                    dir_u: (after - anchor).normalize_or(Vector2::X),
                    dir_v: (before - anchor).normalize_or(Vector2::Y),
                }
            }
            RecognizedShape::Polygon { vertices } => {
                let grabbed = nearest_index(vertices, pen);
                let grab = vertices[grabbed];
                let anchor = vertices
                    .iter()
                    .copied()
                    .max_by(|a, b| (*a - grab).length().total_cmp(&(*b - grab).length()))
                    .unwrap_or(grab);
                DragKind::Scale { anchor, grab }
            }
            RecognizedShape::Ellipse {
                center,
                radii,
                angle,
            } => {
                // Grab the outline in the direction of the pen, so that the size does not jump at the start.
                let dir = (pen - *center).normalize_or(Vector2::from_angle(*angle));
                let local = Vector2::from_angle(-*angle).rotate(dir);
                let r = 1.0 / ((local.x / radii.x).powi(2) + (local.y / radii.y).powi(2)).sqrt();
                DragKind::Scale {
                    anchor: *center,
                    grab: *center + dir * r,
                }
            }
        };
        Self {
            base: shape.clone(),
            kind,
        }
    }

    /// The adjusted shape for the pen at `pen`.
    pub(crate) fn apply(&self, pen: Vector2) -> RecognizedShape {
        match (&self.kind, &self.base) {
            (DragKind::LineEnd, RecognizedShape::Line { start, .. }) => RecognizedShape::Line {
                start: *start,
                end: pen,
            },
            (
                DragKind::RectangleCorner {
                    grabbed,
                    anchor,
                    dir_u,
                    dir_v,
                },
                RecognizedShape::Polygon { .. },
            ) => {
                let d = pen - *anchor;
                let keep_min = |x: f64| {
                    if x.abs() < Self::MIN_SIDE {
                        Self::MIN_SIDE.copysign(x)
                    } else {
                        x
                    }
                };
                let u = *dir_u * keep_min(d.dot(*dir_u));
                let v = *dir_v * keep_min(d.dot(*dir_v));
                let mut vertices = vec![Vector2::ZERO; 4];
                vertices[*grabbed] = *anchor + u + v;
                vertices[(grabbed + 1) % 4] = *anchor + u;
                vertices[(grabbed + 2) % 4] = *anchor;
                vertices[(grabbed + 3) % 4] = *anchor + v;
                RecognizedShape::Polygon { vertices }
            }
            (DragKind::Scale { anchor, grab }, base) => {
                let g = *grab - *anchor;
                let len2 = g.length_squared();
                let factor = if len2 > 0.0 {
                    ((pen - *anchor).dot(g) / len2).max(Self::MIN_SCALE)
                } else {
                    1.0
                };
                scale_shape(base, *anchor, factor)
            }
            _ => self.base.clone(),
        }
    }
}

fn nearest_index(points: &[Vector2], pos: Vector2) -> usize {
    points
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (**a - pos).length().total_cmp(&(**b - pos).length()))
        .map(|(i, _)| i)
        .unwrap_or(0)
}

/// Scale a shape uniformly around `anchor`.
fn scale_shape(shape: &RecognizedShape, anchor: Vector2, factor: f64) -> RecognizedShape {
    let scale = |p: Vector2| anchor + (p - anchor) * factor;
    match shape {
        RecognizedShape::Line { start, end } => RecognizedShape::Line {
            start: scale(*start),
            end: scale(*end),
        },
        RecognizedShape::Polygon { vertices } => RecognizedShape::Polygon {
            vertices: vertices.iter().map(|v| scale(*v)).collect(),
        },
        RecognizedShape::Ellipse {
            center,
            radii,
            angle,
        } => RecognizedShape::Ellipse {
            center: scale(*center),
            radii: *radii * factor,
            angle: *angle,
        },
    }
}

/// Minimum size of a stroke (bounding box diagonal) in surface pixels before it is considered for recognition.
pub(crate) const MIN_SIZE_SURFACE: f64 = 24.0;

/// Try to recognize a shape in the given points of a stroke.
pub(crate) fn recognize(points: &[Vector2]) -> Option<RecognizedShape> {
    let points = dedup(points);
    if points.len() < 2 {
        return None;
    }
    let (mins, maxs) = bounds(&points);
    let extents = maxs - mins;
    let diag = extents.length();
    if diag <= f64::EPSILON {
        return None;
    }
    let length = path_length(&points);
    let first = points[0];
    let last = *points.last().unwrap();
    let endpoint_dist = (last - first).length();

    // Straight line
    if endpoint_dist / length > 0.85 {
        let max_dev = points
            .iter()
            .map(|p| dist_point_segment(*p, first, last))
            .fold(0.0, f64::max);
        if max_dev < (0.1 * endpoint_dist).max(1.0) {
            return Some(RecognizedShape::Line {
                start: first,
                end: last,
            });
        }
        return None;
    }

    // Everything else must be (roughly) closed
    if points.len() < 6 || endpoint_dist > 0.3 * extents.max_element() {
        return None;
    }

    let ellipse = fit_ellipse(&points);
    let ellipse_err = ellipse
        .as_ref()
        .map(|e| mean_dist_to_outline(&points, &e.outline(), true) / diag)
        .unwrap_or(f64::INFINITY);

    let corners = polygon_corners(&points, diag);
    let polygon = match corners.len() {
        3 => Some(RecognizedShape::Polygon { vertices: corners }),
        4 => Some(regularize_rectangle(&corners)),
        _ => None,
    };
    let polygon_err = polygon
        .as_ref()
        .map(|p| mean_dist_to_outline(&points, &p.outline(), true) / diag)
        .unwrap_or(f64::INFINITY);

    const POLYGON_MAX_ERR: f64 = 0.05;
    const ELLIPSE_MAX_ERR: f64 = 0.05;

    if polygon_err < POLYGON_MAX_ERR && polygon_err <= ellipse_err {
        polygon
    } else if ellipse_err < ELLIPSE_MAX_ERR {
        ellipse
    } else if polygon_err < POLYGON_MAX_ERR {
        polygon
    } else {
        None
    }
}

fn dedup(points: &[Vector2]) -> Vec<Vector2> {
    let mut out: Vec<Vector2> = Vec::with_capacity(points.len());
    for p in points {
        if !p.is_finite() {
            continue;
        }
        if out.last().is_none_or(|l| (*l - *p).length() > 1e-6) {
            out.push(*p);
        }
    }
    out
}

fn bounds(points: &[Vector2]) -> (Vector2, Vector2) {
    points.iter().fold(
        (
            Vector2::splat(f64::INFINITY),
            Vector2::splat(f64::NEG_INFINITY),
        ),
        |(mins, maxs), p| (mins.min(*p), maxs.max(*p)),
    )
}

fn path_length(points: &[Vector2]) -> f64 {
    points.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

fn dist_point_segment(p: Vector2, a: Vector2, b: Vector2) -> f64 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= f64::EPSILON {
        return (p - a).length();
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    (p - (a + ab * t)).length()
}

/// The mean distance of the points to the outline (a polyline).
///
/// If `symmetric` is set, the outline is also sampled and its distance to the points is included,
/// so that a shape that only covers part of the stroke (or the other way round) is penalized.
fn mean_dist_to_outline(points: &[Vector2], outline: &[Vector2], symmetric: bool) -> f64 {
    let dist_to_outline = |p: Vector2| {
        outline
            .windows(2)
            .map(|w| dist_point_segment(p, w[0], w[1]))
            .fold(f64::INFINITY, f64::min)
    };
    let forward = points.iter().map(|p| dist_to_outline(*p)).sum::<f64>() / points.len() as f64;
    if !symmetric {
        return forward;
    }
    let samples = resample(outline, 64);
    let dist_to_points = |p: Vector2| {
        points
            .windows(2)
            .map(|w| dist_point_segment(p, w[0], w[1]))
            .fold(f64::INFINITY, f64::min)
    };
    let backward =
        samples.iter().map(|p| dist_to_points(*p)).sum::<f64>() / samples.len().max(1) as f64;
    0.5 * (forward + backward)
}

/// Resample a polyline into `n` points evenly spaced along its length.
fn resample(points: &[Vector2], n: usize) -> Vec<Vector2> {
    let total = path_length(points);
    if points.len() < 2 || total <= f64::EPSILON || n < 2 {
        return points.to_vec();
    }
    let step = total / (n - 1) as f64;
    let mut out = vec![points[0]];
    let mut acc = 0.0;
    let mut target = step;
    for w in points.windows(2) {
        let seg = (w[1] - w[0]).length();
        while seg > 0.0 && acc + seg >= target && out.len() < n {
            let t = (target - acc) / seg;
            out.push(w[0] + (w[1] - w[0]) * t);
            target += step;
        }
        acc += seg;
    }
    while out.len() < n {
        out.push(*points.last().unwrap());
    }
    out
}

/// Fit an ellipse using the principal axes of the evenly resampled outline.
fn fit_ellipse(points: &[Vector2]) -> Option<RecognizedShape> {
    let samples = resample(points, 128);
    let n = samples.len() as f64;
    let center = samples.iter().fold(Vector2::ZERO, |acc, p| acc + *p) / n;
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for p in &samples {
        let d = *p - center;
        sxx += d.x * d.x;
        syy += d.y * d.y;
        sxy += d.x * d.y;
    }
    let angle = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let rot = Vector2::from_angle(-angle);
    let local: Vec<Vector2> = points.iter().map(|p| rot.rotate(*p - center)).collect();
    let (mins, maxs) = bounds(&local);
    let mut radii = (maxs - mins) * 0.5;
    if radii.min_element() <= f64::EPSILON {
        return None;
    }
    // Re-center on the bounding box in the rotated frame, which is more robust than the mean for open ends.
    let local_center = (mins + maxs) * 0.5;
    let center = center + Vector2::from_angle(angle).rotate(local_center);

    // Snap to a circle when the radii are close.
    let mut angle = angle;
    if radii.max_element() / radii.min_element() < 1.2 {
        let r = 0.5 * (radii.x + radii.y);
        radii = Vector2::splat(r);
        angle = 0.0;
    } else {
        // Snap to the axes when close.
        let snapped = (angle / (PI * 0.5)).round() * (PI * 0.5);
        if (angle - snapped).abs() < 8f64.to_radians() {
            angle = snapped;
        }
    }

    Some(RecognizedShape::Ellipse {
        center,
        radii,
        angle,
    })
}

/// Find the corners of a closed stroke.
fn polygon_corners(points: &[Vector2], diag: f64) -> Vec<Vector2> {
    // Split at the point farthest away from the start, so that both halves can be simplified as open paths.
    let first = points[0];
    let far = points
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            (**a - first)
                .length_squared()
                .total_cmp(&(**b - first).length_squared())
        })
        .map(|(i, _)| i)
        .unwrap_or(0);
    if far == 0 || far == points.len() - 1 {
        return vec![];
    }
    let eps = 0.05 * diag;
    let mut verts = rdp(&points[..=far], eps);
    let second = rdp(&points[far..], eps);
    verts.extend_from_slice(&second[1..]);

    // The stroke is closed, so the last vertex coincides (roughly) with the first.
    if verts.len() > 1 {
        verts.pop();
    }

    // Merge vertices that are very close to each other.
    let merge_dist = 0.12 * diag;
    let mut merged: Vec<Vector2> = Vec::new();
    for v in verts {
        if merged
            .last()
            .is_some_and(|l| (*l - v).length() < merge_dist)
        {
            continue;
        }
        merged.push(v);
    }
    while merged.len() > 2 && (merged[0] - *merged.last().unwrap()).length() < merge_dist {
        merged.pop();
    }

    // Remove vertices where the outline is almost straight.
    loop {
        let n = merged.len();
        if n <= 3 {
            break;
        }
        let mut straightest = None;
        let mut straightest_angle = 0.0;
        for i in 0..n {
            let prev = merged[(i + n - 1) % n];
            let cur = merged[i];
            let next = merged[(i + 1) % n];
            let a = prev - cur;
            let b = next - cur;
            let interior = a.angle_to(b).abs();
            if interior > straightest_angle {
                straightest_angle = interior;
                straightest = Some(i);
            }
        }
        match straightest {
            Some(i) if straightest_angle > 150f64.to_radians() => {
                merged.remove(i);
            }
            _ => break,
        }
    }
    merged
}

/// Ramer-Douglas-Peucker simplification of an open polyline.
fn rdp(points: &[Vector2], eps: f64) -> Vec<Vector2> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let first = points[0];
    let last = *points.last().unwrap();
    let (idx, max_dist) = points[1..points.len() - 1]
        .iter()
        .enumerate()
        .map(|(i, p)| (i + 1, dist_point_segment(*p, first, last)))
        .fold((0, 0.0), |acc, x| if x.1 > acc.1 { x } else { acc });
    if max_dist > eps {
        let mut left = rdp(&points[..=idx], eps);
        let right = rdp(&points[idx..], eps);
        left.pop();
        left.extend(right);
        left
    } else {
        vec![first, last]
    }
}

/// Turn four roughly placed corners into a proper rectangle.
fn regularize_rectangle(corners: &[Vector2]) -> RecognizedShape {
    // Average edge direction modulo 90°, using the angle quadrupling trick.
    let mut acc = Vector2::ZERO;
    for i in 0..corners.len() {
        let e = corners[(i + 1) % corners.len()] - corners[i];
        let len = e.length();
        let a = e.y.atan2(e.x);
        acc += Vector2::new((4.0 * a).cos(), (4.0 * a).sin()) * len;
    }
    let mut angle = acc.y.atan2(acc.x) / 4.0;
    if angle.abs() < 8f64.to_radians() {
        angle = 0.0;
    }
    let rot_inv = Vector2::from_angle(-angle);
    let rot = Vector2::from_angle(angle);
    let local: Vec<Vector2> = corners.iter().map(|c| rot_inv.rotate(*c)).collect();
    // Use the mean of the opposing sides instead of the bounding box, so that a single overshooting corner
    // does not inflate the rectangle.
    let mut xs: Vec<f64> = local.iter().map(|p| p.x).collect();
    let mut ys: Vec<f64> = local.iter().map(|p| p.y).collect();
    xs.sort_by(f64::total_cmp);
    ys.sort_by(f64::total_cmp);
    let (x0, x1) = (0.5 * (xs[0] + xs[1]), 0.5 * (xs[2] + xs[3]));
    let (y0, y1) = (0.5 * (ys[0] + ys[1]), 0.5 * (ys[2] + ys[3]));
    let vertices = [
        Vector2::new(x0, y0),
        Vector2::new(x1, y0),
        Vector2::new(x1, y1),
        Vector2::new(x0, y1),
    ]
    .into_iter()
    .map(|p| rot.rotate(p))
    .collect();
    RecognizedShape::Polygon { vertices }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jitter(points: Vec<Vector2>, amount: f64) -> Vec<Vector2> {
        // deterministic pseudo random jitter
        points
            .into_iter()
            .enumerate()
            .map(|(i, p)| {
                let a = (i as f64 * 12.9898).sin() * 43758.5453;
                let b = (i as f64 * 78.233).sin() * 12345.6789;
                p + Vector2::new(a.fract(), b.fract()) * amount
            })
            .collect()
    }

    fn polyline(corners: &[Vector2], per_edge: usize) -> Vec<Vector2> {
        let mut pts = vec![];
        for w in corners.windows(2) {
            for i in 0..per_edge {
                let t = i as f64 / per_edge as f64;
                pts.push(w[0] + (w[1] - w[0]) * t);
            }
        }
        pts.push(*corners.last().unwrap());
        pts
    }

    fn assert_close(a: Vector2, b: Vector2) {
        assert!((a - b).length() < 1e-6, "{a:?} != {b:?}");
    }

    #[test]
    fn drag_line_moves_only_the_end() {
        let line = RecognizedShape::Line {
            start: Vector2::new(0.0, 0.0),
            end: Vector2::new(100.0, 0.0),
        };
        let drag = ShapeDrag::new(&line, Vector2::new(100.0, 0.0));
        let RecognizedShape::Line { start, end } = drag.apply(Vector2::new(50.0, 80.0)) else {
            panic!("not a line");
        };
        assert_close(start, Vector2::new(0.0, 0.0));
        assert_close(end, Vector2::new(50.0, 80.0));
    }

    #[test]
    fn drag_rectangle_corner_keeps_it_a_rectangle() {
        let rect = RecognizedShape::Polygon {
            vertices: vec![
                Vector2::new(0.0, 0.0),
                Vector2::new(100.0, 0.0),
                Vector2::new(100.0, 50.0),
                Vector2::new(0.0, 50.0),
            ],
        };
        // grab near the corner (100, 50)
        let drag = ShapeDrag::new(&rect, Vector2::new(98.0, 52.0));
        let RecognizedShape::Polygon { vertices } = drag.apply(Vector2::new(200.0, 130.0)) else {
            panic!("not a polygon");
        };
        assert_close(vertices[0], Vector2::new(0.0, 0.0));
        assert_close(vertices[1], Vector2::new(200.0, 0.0));
        assert_close(vertices[2], Vector2::new(200.0, 130.0));
        assert_close(vertices[3], Vector2::new(0.0, 130.0));

        // a rotated rectangle stays rotated and rectangular
        let rot = Vector2::from_angle(0.5);
        let rotated = RecognizedShape::Polygon {
            vertices: [(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)]
                .into_iter()
                .map(|(x, y)| rot.rotate(Vector2::new(x, y)))
                .collect(),
        };
        let drag = ShapeDrag::new(&rotated, rot.rotate(Vector2::new(0.0, 50.0)));
        let RecognizedShape::Polygon { vertices } = drag.apply(Vector2::new(-40.0, 140.0)) else {
            panic!("not a polygon");
        };
        assert_close(vertices[1], rot.rotate(Vector2::new(100.0, 0.0)));
        for i in 0..4 {
            let a = vertices[(i + 3) % 4] - vertices[i];
            let b = vertices[(i + 1) % 4] - vertices[i];
            assert!(a.dot(b).abs() < 1e-6, "corner {i} is not a right angle");
        }
    }

    #[test]
    fn drag_triangle_keeps_its_proportions() {
        let tri = RecognizedShape::Polygon {
            vertices: vec![
                Vector2::new(0.0, 0.0),
                Vector2::new(100.0, 0.0),
                Vector2::new(30.0, 60.0),
            ],
        };
        let drag = ShapeDrag::new(&tri, Vector2::new(31.0, 58.0));
        let RecognizedShape::Polygon { vertices } = drag.apply(Vector2::new(60.0, 120.0)) else {
            panic!("not a polygon");
        };
        // the vertex farthest from the grabbed one stays
        assert_close(vertices[1], Vector2::new(100.0, 0.0));
        let ratio = |v: &[Vector2]| (v[1] - v[0]).length() / (v[2] - v[0]).length();
        let orig = [
            Vector2::new(0.0, 0.0),
            Vector2::new(100.0, 0.0),
            Vector2::new(30.0, 60.0),
        ];
        assert!((ratio(&vertices) - ratio(&orig)).abs() < 1e-9);
        assert!((vertices[2] - vertices[1]).length() > (orig[2] - orig[1]).length());
    }

    #[test]
    fn drag_circle_keeps_center() {
        let circle = RecognizedShape::Ellipse {
            center: Vector2::new(50.0, 50.0),
            radii: Vector2::new(20.0, 20.0),
            angle: 0.0,
        };
        let drag = ShapeDrag::new(&circle, Vector2::new(70.0, 50.0));
        let RecognizedShape::Ellipse { center, radii, .. } = drag.apply(Vector2::new(90.0, 50.0))
        else {
            panic!("not an ellipse");
        };
        assert_close(center, Vector2::new(50.0, 50.0));
        assert_close(radii, Vector2::new(40.0, 40.0));
    }

    #[test]
    fn line() {
        let pts = jitter(
            (0..50)
                .map(|i| Vector2::new(i as f64 * 4.0, i as f64 * 1.0))
                .collect(),
            1.5,
        );
        assert_eq!(recognize(&pts).unwrap().kind_name(), "line");
    }

    #[test]
    fn circle() {
        let pts = jitter(
            (0..=80)
                .map(|i| {
                    let t = TAU * i as f64 / 78.0;
                    Vector2::new(100.0 + 50.0 * t.cos(), 100.0 + 52.0 * t.sin())
                })
                .collect(),
            2.0,
        );
        assert_eq!(recognize(&pts).unwrap().kind_name(), "circle");
    }

    #[test]
    fn ellipse() {
        let pts = jitter(
            (0..=80)
                .map(|i| {
                    let t = TAU * i as f64 / 80.0;
                    Vector2::new(100.0 + 90.0 * t.cos(), 100.0 + 40.0 * t.sin())
                })
                .collect(),
            2.0,
        );
        assert_eq!(recognize(&pts).unwrap().kind_name(), "ellipse");
    }

    #[test]
    fn rectangle() {
        let corners = [
            Vector2::new(10.0, 10.0),
            Vector2::new(210.0, 12.0),
            Vector2::new(208.0, 110.0),
            Vector2::new(12.0, 108.0),
            Vector2::new(14.0, 14.0),
        ];
        let pts = jitter(polyline(&corners, 20), 2.0);
        let shape = recognize(&pts).unwrap();
        assert_eq!(shape.kind_name(), "rectangle");
        let RecognizedShape::Polygon { vertices } = shape else {
            unreachable!()
        };
        // snapped to the axes
        assert!((vertices[0].y - vertices[1].y).abs() < 1e-6);
    }

    #[test]
    fn rectangle_starting_mid_edge() {
        let corners = [
            Vector2::new(100.0, 10.0),
            Vector2::new(200.0, 10.0),
            Vector2::new(200.0, 150.0),
            Vector2::new(10.0, 150.0),
            Vector2::new(10.0, 10.0),
            Vector2::new(95.0, 12.0),
        ];
        let pts = jitter(polyline(&corners, 20), 1.5);
        assert_eq!(recognize(&pts).unwrap().kind_name(), "rectangle");
    }

    #[test]
    fn triangle() {
        let corners = [
            Vector2::new(100.0, 10.0),
            Vector2::new(190.0, 160.0),
            Vector2::new(10.0, 158.0),
            Vector2::new(98.0, 14.0),
        ];
        let pts = jitter(polyline(&corners, 25), 2.0);
        assert_eq!(recognize(&pts).unwrap().kind_name(), "triangle");
    }

    #[test]
    fn scribble_is_not_recognized() {
        let pts: Vec<Vector2> = (0..120)
            .map(|i| {
                let t = i as f64 * 0.3;
                Vector2::new(t * 10.0 + 20.0 * (t * 1.7).sin(), 30.0 * (t * 0.9).cos())
            })
            .collect();
        assert!(recognize(&pts).is_none());
    }

    #[test]
    fn handwriting_like_open_curve_is_not_recognized() {
        // a "u" shape
        let pts: Vec<Vector2> = (0..=60)
            .map(|i| {
                let t = PI * i as f64 / 60.0;
                Vector2::new(50.0 * t.cos(), 50.0 * t.sin())
            })
            .collect();
        assert!(recognize(&pts).is_none());
    }

    #[test]
    fn closed_outlines_do_not_end_on_their_start() {
        let shapes = [
            RecognizedShape::Polygon {
                vertices: vec![
                    Vector2::new(0.0, 0.0),
                    Vector2::new(10.0, 0.0),
                    Vector2::new(10.0, 5.0),
                    Vector2::new(0.0, 5.0),
                ],
            },
            RecognizedShape::Ellipse {
                center: Vector2::ZERO,
                radii: Vector2::new(5.0, 5.0),
                angle: 0.0,
            },
        ];
        for shape in shapes {
            let outline = shape.outline();
            // the smooth style skips segments that end exactly on the start
            assert!(outline[1..].iter().all(|p| *p != outline[0]));
        }
    }
}
