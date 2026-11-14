use super::{Point, Rect};

pub(super) enum HitShape {
    Rect {
        rect: Rect,
        filled: bool,
        stroke: f32,
    },
    Ellipse {
        rect: Rect,
        filled: bool,
        stroke: f32,
    },
    Arrow {
        points: [Point; 4],
        tolerance: f32,
    },
    Path {
        points: Vec<Point>,
        closed: bool,
        filled: bool,
        tolerance: f32,
    },
    Text(Rect),
}

impl HitShape {
    pub fn contains(&self, position: Point) -> bool {
        match self {
            Self::Rect {
                rect,
                filled,
                stroke,
            } => {
                (*filled && rect.contains(position))
                    || (*stroke > 0.0
                        && rect.outset(*stroke / 2.0).contains(position)
                        && !rect.outset(-*stroke / 2.0).contains(position))
            }
            Self::Ellipse {
                rect,
                filled,
                stroke,
            } => ellipse_contains(*rect, *filled, *stroke, position),
            Self::Arrow { points, tolerance } => {
                let [from, to, left, right] = *points;
                [(from, to), (left, to), (right, to)]
                    .into_iter()
                    .any(|(from, to)| segment_distance(position, from, to) <= *tolerance)
            }
            Self::Path {
                points,
                closed,
                filled,
                tolerance,
            } => path_contains(points, *closed, *filled, *tolerance, position),
            Self::Text(bounds) => bounds.contains(position),
        }
    }
}

fn ellipse_contains(rect: Rect, filled: bool, stroke: f32, position: Point) -> bool {
    let rx = rect.width / 2.0;
    let ry = rect.height / 2.0;
    if rx <= 0.0 || ry <= 0.0 {
        return false;
    }
    let cx = rect.x + rx;
    let cy = rect.y + ry;
    let dx = position.x - cx;
    let dy = position.y - cy;
    let half = stroke.max(0.0) / 2.0;
    let outer_rx = rx + half;
    let outer_ry = ry + half;
    let outer = (dx / outer_rx).powi(2) + (dy / outer_ry).powi(2) <= 1.0;
    if filled {
        return outer;
    }
    if stroke <= 0.0 || !outer {
        return false;
    }
    let inner_rx = rx - half;
    let inner_ry = ry - half;
    if inner_rx <= 0.0 || inner_ry <= 0.0 {
        return true;
    }
    (dx / inner_rx).powi(2) + (dy / inner_ry).powi(2) >= 1.0
}

fn path_contains(
    points: &[Point],
    closed: bool,
    filled: bool,
    tolerance: f32,
    position: Point,
) -> bool {
    if points.len() < 2 {
        return false;
    }
    if tolerance > 0.0 {
        let mut hit = points
            .windows(2)
            .any(|seg| segment_distance(position, seg[0], seg[1]) <= tolerance);
        if !hit
            && closed
            && let (Some(first), Some(last)) = (points.first(), points.last())
        {
            hit = segment_distance(position, *last, *first) <= tolerance;
        }
        if hit {
            return true;
        }
    }
    if closed && filled && points.len() >= 3 {
        return polygon_contains(points, position);
    }
    false
}

fn polygon_contains(points: &[Point], position: Point) -> bool {
    let mut inside = false;
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let pi = points[i];
        let pj = points[j];
        if ((pi.y > position.y) != (pj.y > position.y))
            && (position.x < (pj.x - pi.x) * (position.y - pi.y) / (pj.y - pi.y) + pi.x)
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub(super) fn arrow_points(from: Point, to: Point, width: f32) -> Option<[Point; 4]> {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let length = dx.hypot(dy);
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let head = (width * 4.0).max(8.0).min(length / 2.0);
    let back = Point {
        x: to.x - dx / length * head,
        y: to.y - dy / length * head,
    };
    let side = head * 0.5;
    Some([
        from,
        to,
        Point {
            x: back.x - dy / length * side,
            y: back.y + dx / length * side,
        },
        Point {
            x: back.x + dy / length * side,
            y: back.y - dx / length * side,
        },
    ])
}

fn segment_distance(point: Point, from: Point, to: Point) -> f32 {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let length = dx.hypot(dy);
    if length == 0.0 {
        return (point.x - from.x).hypot(point.y - from.y);
    }
    let ux = dx / length;
    let uy = dy / length;
    let distance = ((point.x - from.x) * ux + (point.y - from.y) * uy).clamp(0.0, length);
    (point.x - from.x - ux * distance).hypot(point.y - from.y - uy * distance)
}
