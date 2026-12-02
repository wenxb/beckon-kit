use std::{fmt::Write as _, sync::Arc};

use gpui::{
    App, Bounds, ContentMask, Font, Hsla, Path, PathBuilder, Pixels, ShapedLine, SharedString,
    TextAlign, TextRun, Window, fill, outline, point, px, size,
};

use super::{
    Node, Point, Rect, Scene, Stroke, Transform,
    hit::{HitShape, arrow_points},
};

pub(super) struct Compiled {
    pub scene: Arc<Scene>,
    pub font: Font,
    pub alternative: SharedString,
    leaves: Vec<Leaf>,
    paint_origin: gpui::Point<Pixels>,
}

struct Leaf {
    id: String,
    clip: Rect,
    hit: HitShape,
    drawing: Drawing,
}

#[allow(clippy::large_enum_variant)]
enum Drawing {
    Rect {
        rect: Rect,
        fill: Option<Hsla>,
        stroke: Option<Stroke>,
    },
    Paths {
        fill: Option<(Path<Pixels>, Hsla)>,
        stroke: Option<(Path<Pixels>, Hsla)>,
    },
    Text {
        origin: Point,
        line: Box<ShapedLine>,
        height: Pixels,
    },
}

impl Compiled {
    pub fn new(scene: Arc<Scene>, font: Font, window: &mut Window) -> Self {
        let mut compiled = Self {
            scene: scene.clone(),
            font,
            alternative: SharedString::default(),
            leaves: Vec::new(),
            paint_origin: point(px(0.0), px(0.0)),
        };
        let mut alternative = String::new();
        if scene.transform.is_valid() {
            compiled.nodes(
                &scene.children,
                scene.transform,
                scene.viewport(),
                &mut alternative,
                window,
            );
        }
        compiled.alternative = alternative.into();
        compiled
    }

    fn nodes(
        &mut self,
        nodes: &[Node],
        transform: Transform,
        clip: Rect,
        alternative: &mut String,
        window: &mut Window,
    ) {
        for node in nodes {
            match node {
                Node::Group {
                    transform: child,
                    clip: child_clip,
                    children,
                } => {
                    let transform = transform.compose(*child);
                    if !transform.is_valid() {
                        continue;
                    }
                    let clip =
                        child_clip.map_or(clip, |rect| clip.intersection(transform.map_rect(rect)));
                    self.nodes(children, transform, clip, alternative, window);
                }
                Node::Rect {
                    id,
                    rect,
                    fill,
                    stroke,
                } => {
                    let rect = transform.map_rect(*rect);
                    let stroke = stroke.map(|stroke| Stroke {
                        color: stroke.color,
                        width: stroke.width * transform.scale,
                    });
                    self.leaves.push(Leaf {
                        id: id.clone(),
                        clip,
                        hit: HitShape::Rect {
                            rect,
                            filled: fill.is_some(),
                            stroke: stroke.map_or(0.0, |stroke| stroke.width),
                        },
                        drawing: Drawing::Rect {
                            rect,
                            fill: *fill,
                            stroke,
                        },
                    });
                    let _ = write!(alternative, "Rectangle {id}. ");
                }
                Node::Ellipse {
                    id,
                    rect,
                    fill,
                    stroke,
                } => {
                    let rect = transform.map_rect(*rect);
                    if rect.width <= 0.0 || rect.height <= 0.0 {
                        continue;
                    }
                    let stroke_width = stroke.map_or(0.0, |s| s.width * transform.scale);
                    let fill_path = fill.and_then(|color| {
                        let mut builder = PathBuilder::fill();
                        push_ellipse(&mut builder, rect);
                        builder.build().ok().map(|path| (path, color))
                    });
                    let stroke_path = stroke.and_then(|s| {
                        let mut builder = PathBuilder::stroke(px(stroke_width));
                        push_ellipse(&mut builder, rect);
                        builder.build().ok().map(|path| (path, s.color))
                    });
                    self.leaves.push(Leaf {
                        id: id.clone(),
                        clip,
                        hit: HitShape::Ellipse {
                            rect,
                            filled: fill.is_some(),
                            stroke: if stroke.is_some() {
                                stroke_width.max(6.0)
                            } else {
                                0.0
                            },
                        },
                        drawing: Drawing::Paths {
                            fill: fill_path,
                            stroke: stroke_path,
                        },
                    });
                    let _ = write!(alternative, "Ellipse {id}. ");
                }
                Node::Arrow {
                    id,
                    from,
                    to,
                    stroke,
                } => {
                    let Some(points) = arrow_points(*from, *to, stroke.width) else {
                        continue;
                    };
                    let points = points.map(|point| transform.map_point(point));
                    let width = stroke.width * transform.scale;
                    let mut path = PathBuilder::stroke(px(width));
                    let [from, to, left, right] = points.map(gpui_point);
                    path.move_to(from);
                    path.line_to(to);
                    path.move_to(left);
                    path.line_to(to);
                    path.move_to(right);
                    path.line_to(to);
                    self.leaves.push(Leaf {
                        id: id.clone(),
                        clip,
                        hit: HitShape::Arrow {
                            points,
                            tolerance: (width / 2.0).max(3.0),
                        },
                        drawing: Drawing::Paths {
                            fill: None,
                            stroke: Some((path.build().expect("valid canvas arrow"), stroke.color)),
                        },
                    });
                    let _ = write!(alternative, "Arrow {id}. ");
                }
                Node::Path {
                    id,
                    points,
                    closed,
                    fill,
                    stroke,
                } => {
                    if points.len() < 2 {
                        continue;
                    }
                    let mapped: Vec<Point> =
                        points.iter().map(|pt| transform.map_point(*pt)).collect();
                    let stroke_width = stroke.map_or(0.0, |s| s.width * transform.scale);
                    let fill_path =
                        fill.filter(|_| *closed && mapped.len() >= 3)
                            .and_then(|color| {
                                let mut builder = PathBuilder::fill();
                                push_polyline(&mut builder, &mapped, true);
                                builder.build().ok().map(|path| (path, color))
                            });
                    let stroke_path = stroke.and_then(|s| {
                        let mut builder = PathBuilder::stroke(px(stroke_width));
                        push_polyline(&mut builder, &mapped, *closed);
                        builder.build().ok().map(|path| (path, s.color))
                    });
                    self.leaves.push(Leaf {
                        id: id.clone(),
                        clip,
                        hit: HitShape::Path {
                            points: mapped,
                            closed: *closed,
                            filled: fill_path.is_some(),
                            tolerance: if stroke.is_some() {
                                (stroke_width / 2.0).max(3.0)
                            } else {
                                0.0
                            },
                        },
                        drawing: Drawing::Paths {
                            fill: fill_path,
                            stroke: stroke_path,
                        },
                    });
                    let _ = write!(alternative, "Path {id}. ");
                }
                Node::Text {
                    id,
                    origin,
                    text,
                    size,
                    color,
                } => {
                    let origin = transform.map_point(*origin);
                    let line = window.text_system().shape_line(
                        text.clone(),
                        px(*size * transform.scale),
                        &[TextRun {
                            len: text.len(),
                            font: self.font.clone(),
                            color: *color,
                            ..Default::default()
                        }],
                        None,
                    );
                    let height = line.ascent + line.descent;
                    let bounds = Rect {
                        x: origin.x,
                        y: origin.y,
                        width: f32::from(line.width()),
                        height: f32::from(height),
                    };
                    self.leaves.push(Leaf {
                        id: id.clone(),
                        clip,
                        hit: HitShape::Text(bounds),
                        drawing: Drawing::Text {
                            origin,
                            line: Box::new(line),
                            height,
                        },
                    });
                    if !text.is_empty() {
                        alternative.push_str(text);
                        alternative.push_str(". ");
                    }
                }
            }
        }
    }

    pub fn hit_test(&self, point: Point) -> Option<&str> {
        if !self.scene.viewport().contains(point) {
            return None;
        }
        self.leaves
            .iter()
            .rev()
            .find(|leaf| leaf.clip.contains(point) && leaf.hit.contains(point))
            .map(|leaf| leaf.id.as_str())
    }

    pub fn paint_origin(&self) -> gpui::Point<Pixels> {
        self.paint_origin
    }

    pub fn place(&mut self, origin: gpui::Point<Pixels>) {
        let offset = origin - self.paint_origin;
        if offset == point(px(0.0), px(0.0)) {
            return;
        }
        self.paint_origin = origin;
        for leaf in &mut self.leaves {
            if let Drawing::Paths { fill, stroke } = &mut leaf.drawing {
                if let Some((path, _)) = fill {
                    offset_path(path, offset);
                }
                if let Some((path, _)) = stroke {
                    offset_path(path, offset);
                }
            }
        }
    }

    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let viewport = self.scene.viewport();
        let visible = Rect {
            width: f32::from(bounds.size.width).min(viewport.width),
            height: f32::from(bounds.size.height).min(viewport.height),
            ..viewport
        };
        for leaf in &self.leaves {
            let clip = visible.intersection(leaf.clip);
            if clip.width <= 0.0 || clip.height <= 0.0 {
                continue;
            }
            window.with_content_mask(
                Some(ContentMask {
                    bounds: gpui_bounds(clip, bounds.origin),
                }),
                |window| {
                    // Parent surfaces batch primitive kinds; each leaf needs its own draw order.
                    window.paint_layer(gpui_bounds(clip, bounds.origin), |window| {
                        match &leaf.drawing {
                            Drawing::Rect {
                                rect,
                                fill: color,
                                stroke,
                            } => {
                                if let Some(color) = color {
                                    window.paint_quad(fill(
                                        gpui_bounds(*rect, bounds.origin),
                                        *color,
                                    ));
                                }
                                if let Some(stroke) = stroke {
                                    window.paint_quad(
                                        outline(
                                            gpui_bounds(
                                                rect.outset(stroke.width / 2.0),
                                                bounds.origin,
                                            ),
                                            stroke.color,
                                            gpui::BorderStyle::default(),
                                        )
                                        .border_widths(px(stroke.width)),
                                    );
                                }
                            }
                            Drawing::Paths { fill, stroke } => {
                                // GPUI consumes paths; the cached tessellation is only copied for submission.
                                if let Some((path, color)) = fill {
                                    window.paint_path(path.clone(), *color);
                                }
                                if let Some((path, color)) = stroke {
                                    window.paint_path(path.clone(), *color);
                                }
                            }
                            Drawing::Text {
                                origin,
                                line,
                                height,
                            } => {
                                line.paint(
                                    bounds.origin + gpui_point(*origin),
                                    *height,
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                )
                                .expect("paint canvas text");
                            }
                        }
                    });
                },
            );
        }
    }
}

fn gpui_point(value: Point) -> gpui::Point<Pixels> {
    point(px(value.x), px(value.y))
}

fn gpui_bounds(rect: Rect, origin: gpui::Point<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        origin + point(px(rect.x), px(rect.y)),
        size(px(rect.width), px(rect.height)),
    )
}

fn offset_path(path: &mut Path<Pixels>, offset: gpui::Point<Pixels>) {
    path.bounds.origin += offset;
    for vertex in &mut path.vertices {
        vertex.xy_position += offset;
    }
}

fn push_ellipse(builder: &mut PathBuilder, rect: Rect) {
    const KAPPA: f32 = 0.552_284_8;
    let rx = rect.width / 2.0;
    let ry = rect.height / 2.0;
    let cx = rect.x + rx;
    let cy = rect.y + ry;
    let ox = rx * KAPPA;
    let oy = ry * KAPPA;
    builder.move_to(point(px(cx), px(cy - ry)));
    builder.cubic_bezier_to(
        point(px(cx + rx), px(cy)),
        point(px(cx + ox), px(cy - ry)),
        point(px(cx + rx), px(cy - oy)),
    );
    builder.cubic_bezier_to(
        point(px(cx), px(cy + ry)),
        point(px(cx + rx), px(cy + oy)),
        point(px(cx + ox), px(cy + ry)),
    );
    builder.cubic_bezier_to(
        point(px(cx - rx), px(cy)),
        point(px(cx - ox), px(cy + ry)),
        point(px(cx - rx), px(cy + oy)),
    );
    builder.cubic_bezier_to(
        point(px(cx), px(cy - ry)),
        point(px(cx - rx), px(cy - oy)),
        point(px(cx - ox), px(cy - ry)),
    );
    builder.close();
}

fn push_polyline(builder: &mut PathBuilder, points: &[Point], closed: bool) {
    let Some((first, rest)) = points.split_first() else {
        return;
    };
    builder.move_to(gpui_point(*first));
    for pt in rest {
        builder.line_to(gpui_point(*pt));
    }
    if closed {
        builder.close();
    }
}
