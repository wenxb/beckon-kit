use super::{ClientFrame, FrameGeometry};
use gpui::{
    AnyElement, App, Bounds, Corners, Edges, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    Pixels, ResizeEdge, RoundedClip, Style, Window, point, px, size,
};

fn snap_bounds_to_device(bounds: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    if !scale.is_finite() || scale <= 0.0 {
        return bounds;
    }
    let snap = |p: Pixels| px((f32::from(p) * scale).round() / scale);
    let left = snap(bounds.left());
    let top = snap(bounds.top());
    let right = snap(bounds.right()).max(left);
    let bottom = snap(bounds.bottom()).max(top);
    Bounds::from_corners(point(left, top), point(right, bottom))
}

fn device_pixel(scale: f32) -> Pixels {
    if scale.is_finite() && scale > 0.0 {
        px(1.0 / scale)
    } else {
        px(1.0)
    }
}

fn snap_outer_width(width: Pixels, inset: Pixels, scale: f32) -> Pixels {
    let clamped = width.min(inset);
    if clamped <= px(0.0) {
        return px(0.0);
    }
    if !scale.is_finite() || scale <= 0.0 {
        return clamped;
    }
    let max_dp = (f32::from(inset) * scale).floor();
    if max_dp <= 0.0 {
        return px(0.0);
    }
    let snapped_dp = (f32::from(clamped) * scale).round().max(1.0).min(max_dp);
    px(snapped_dp / scale)
}

/// Paints a concentric outer keyline outside `visible` (in the shadow band) before the rounded
/// clip runs. Overlaps `1dp` inward under `visible` so the rounded clip AA band never reveals a
/// seam between the window edge and the outer keyline.
#[allow(clippy::too_many_arguments)]
fn paint_outer_border(
    window: &mut Window,
    visible: Bounds<Pixels>,
    radii: Corners<Pixels>,
    insets: Edges<Pixels>,
    width: Pixels,
    color: Hsla,
    scale: f32,
    rounded_clip_supported: bool,
) {
    if color.a <= 0.0 || width <= px(0.0) {
        return;
    }
    let out = Edges {
        top: snap_outer_width(width, insets.top, scale),
        right: snap_outer_width(width, insets.right, scale),
        bottom: snap_outer_width(width, insets.bottom, scale),
        left: snap_outer_width(width, insets.left, scale),
    };
    if out.top <= px(0.0)
        && out.right <= px(0.0)
        && out.bottom <= px(0.0)
        && out.left <= px(0.0)
    {
        return;
    }
    let overlap = if rounded_clip_supported {
        device_pixel(scale)
    } else {
        px(0.0)
    };
    let outer_bounds = Bounds::from_corners(
        point(visible.left() - out.left, visible.top() - out.top),
        point(visible.right() + out.right, visible.bottom() + out.bottom),
    );
    let corner_radius = |r: Pixels, a: Pixels, b: Pixels| {
        if r > px(0.0) && a > px(0.0) && b > px(0.0) {
            r + a.max(b)
        } else {
            r
        }
    };
    let outer_radii = Corners {
        top_left: corner_radius(radii.top_left, out.top, out.left),
        top_right: corner_radius(radii.top_right, out.top, out.right),
        bottom_right: corner_radius(radii.bottom_right, out.bottom, out.right),
        bottom_left: corner_radius(radii.bottom_left, out.bottom, out.left),
    }
    .clamp_radii_for_quad_size(outer_bounds.size);
    let stroke_widths = Edges {
        top: if out.top > px(0.0) {
            out.top + overlap
        } else {
            px(0.0)
        },
        right: if out.right > px(0.0) {
            out.right + overlap
        } else {
            px(0.0)
        },
        bottom: if out.bottom > px(0.0) {
            out.bottom + overlap
        } else {
            px(0.0)
        },
        left: if out.left > px(0.0) {
            out.left + overlap
        } else {
            px(0.0)
        },
    };
    window.paint_quad(
        gpui::outline(outer_bounds, color, Default::default())
            .corner_radii(outer_radii)
            .border_widths(stroke_widths),
    );
}

/// Paints the inner window border inside `with_rounded_clip`, expanded outward by `1dp` so its
/// outer edge is clipped solely by the group rounded clip (preventing underlying canvas bleed on
/// curved corners while preserving the exact inner stroke boundary).
fn paint_clipped_border(
    window: &mut Window,
    visible: Bounds<Pixels>,
    radii: Corners<Pixels>,
    border_widths: Edges<Pixels>,
    border_color: Hsla,
    scale: f32,
) {
    let bleed = device_pixel(scale);
    let dilate = Edges {
        top: if border_widths.top > px(0.0) {
            bleed
        } else {
            px(0.0)
        },
        right: if border_widths.right > px(0.0) {
            bleed
        } else {
            px(0.0)
        },
        bottom: if border_widths.bottom > px(0.0) {
            bleed
        } else {
            px(0.0)
        },
        left: if border_widths.left > px(0.0) {
            bleed
        } else {
            px(0.0)
        },
    };
    let expanded_bounds = Bounds::from_corners(
        point(visible.left() - dilate.left, visible.top() - dilate.top),
        point(visible.right() + dilate.right, visible.bottom() + dilate.bottom),
    );
    let expanded_widths = Edges {
        top: border_widths.top + dilate.top,
        right: border_widths.right + dilate.right,
        bottom: border_widths.bottom + dilate.bottom,
        left: border_widths.left + dilate.left,
    };
    let expand_corner = |r: Pixels, a: Pixels, b: Pixels| {
        if r > px(0.0) && a > px(0.0) && b > px(0.0) {
            r + bleed
        } else {
            r
        }
    };
    let expanded_radii = Corners {
        top_left: expand_corner(radii.top_left, dilate.top, dilate.left),
        top_right: expand_corner(radii.top_right, dilate.top, dilate.right),
        bottom_right: expand_corner(radii.bottom_right, dilate.bottom, dilate.right),
        bottom_left: expand_corner(radii.bottom_left, dilate.bottom, dilate.left),
    };
    window.paint_quad(
        gpui::outline(expanded_bounds, border_color, Default::default())
            .corner_radii(expanded_radii)
            .border_widths(expanded_widths),
    );
}

/// Single paint owner: shadow outside the group clip, content + border inside.
pub(crate) struct Frame {
    geometry: FrameGeometry,
    style: ClientFrame,
    client: bool,
    clip: RoundedClip,
    child: AnyElement,
}
impl Frame {
    pub fn new(
        geometry: FrameGeometry,
        style: ClientFrame,
        client: bool,
        clip: RoundedClip,
        child: impl IntoElement,
    ) -> Self {
        Self {
            geometry,
            style,
            client,
            clip,
            child: child.into_any_element(),
        }
    }
}
impl IntoElement for Frame {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for Frame {
    type RequestLayoutState = (LayoutId, RoundedClip);
    type PrepaintState = Vec<(Vec<Hitbox>, ResizeEdge)>;
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let child = self.child.request_layout(window, cx);
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        let g = &self.geometry;
        style.padding.left = g.insets.left.into();
        style.padding.right = g.insets.right.into();
        style.padding.top = g.insets.top.into();
        style.padding.bottom = g.insets.bottom.into();
        let layout = window.request_layout(style, [child], cx);
        (layout, (child, self.clip.clone()))
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if self.client && window.is_rounded_clip_supported() {
            let visible = snap_bounds_to_device(self.geometry.visible, window.scale_factor());
            state.1.bounds = visible;
            state.1.radii = self
                .geometry
                .corner_radii
                .clamp_radii_for_quad_size(visible.size);
            window.with_rounded_clip(&state.1, |w| self.child.prepaint(w, cx));
        } else {
            self.child.prepaint(window, cx);
        }
        let mut groups = Vec::new();
        let g = &self.geometry;
        let w = g.resize_width;
        let b = g.visible;
        if w <= px(0.0) {
            return groups;
        }
        let e = &g.insets;
        let inward = px(3.0).min(b.size.width * 0.25).min(b.size.height * 0.25);
        let out_t = w.min(e.top);
        let out_b = w.min(e.bottom);
        let out_l = w.min(e.left);
        let out_r = w.min(e.right);
        let max_x = (b.size.width * 0.25).max(inward);
        let max_y = (b.size.height * 0.25).max(inward);
        let span = |r: Pixels, limit: Pixels| r.max(px(14.0)).min(limit);
        let cap =
            |r: Pixels, limit: Pixels| (r * 0.45 + px(0.3)).max(inward).min(px(7.5)).min(limit);
        let r = &g.corner_radii;
        let tl_x = if e.left > px(0.0) && e.top > px(0.0) {
            span(r.top_left, max_x)
        } else {
            px(0.0)
        };
        let tr_x = if e.right > px(0.0) && e.top > px(0.0) {
            span(r.top_right, max_x)
        } else {
            px(0.0)
        };
        let bl_x = if e.left > px(0.0) && e.bottom > px(0.0) {
            span(r.bottom_left, max_x)
        } else {
            px(0.0)
        };
        let br_x = if e.right > px(0.0) && e.bottom > px(0.0) {
            span(r.bottom_right, max_x)
        } else {
            px(0.0)
        };
        let tl_y = if e.left > px(0.0) && e.top > px(0.0) {
            span(r.top_left, max_y)
        } else {
            px(0.0)
        };
        let tr_y = if e.right > px(0.0) && e.top > px(0.0) {
            span(r.top_right, max_y)
        } else {
            px(0.0)
        };
        let bl_y = if e.left > px(0.0) && e.bottom > px(0.0) {
            span(r.bottom_left, max_y)
        } else {
            px(0.0)
        };
        let br_y = if e.right > px(0.0) && e.bottom > px(0.0) {
            span(r.bottom_right, max_y)
        } else {
            px(0.0)
        };

        let mut push_edge = |edge: ResizeEdge, rects: &[Bounds<Pixels>], enabled: bool| {
            if !enabled {
                return;
            }
            let boxes = rects
                .iter()
                .copied()
                .filter(|rect| rect.size.width > px(0.0) && rect.size.height > px(0.0))
                .map(|rect| window.insert_hitbox(rect, HitboxBehavior::BlockMouse))
                .collect::<Vec<_>>();
            if !boxes.is_empty() {
                groups.push((boxes, edge));
            }
        };

        push_edge(
            ResizeEdge::Top,
            &[Bounds::new(
                point(b.left() + tl_x, b.top() - out_t),
                size((b.size.width - tl_x - tr_x).max(px(0.0)), out_t + inward),
            )],
            e.top > px(0.0),
        );
        push_edge(
            ResizeEdge::Bottom,
            &[Bounds::new(
                point(b.left() + bl_x, b.bottom() - inward),
                size((b.size.width - bl_x - br_x).max(px(0.0)), out_b + inward),
            )],
            e.bottom > px(0.0),
        );
        push_edge(
            ResizeEdge::Left,
            &[Bounds::new(
                point(b.left() - out_l, b.top() + tl_y),
                size(out_l + inward, (b.size.height - tl_y - bl_y).max(px(0.0))),
            )],
            e.left > px(0.0),
        );
        push_edge(
            ResizeEdge::Right,
            &[Bounds::new(
                point(b.right() - inward, b.top() + tr_y),
                size(out_r + inward, (b.size.height - tr_y - br_y).max(px(0.0))),
            )],
            e.right > px(0.0),
        );

        let tl_c = cap(r.top_left, max_x.min(max_y));
        push_edge(
            ResizeEdge::TopLeft,
            &[
                Bounds::new(
                    point(b.left() - out_l, b.top() - out_t),
                    size(out_l + tl_x, out_t + inward),
                ),
                Bounds::new(
                    point(b.left() - out_l, b.top() - out_t),
                    size(out_l + inward, out_t + tl_y),
                ),
                Bounds::new(
                    point(b.left() - out_l, b.top() - out_t),
                    size(out_l + tl_c, out_t + tl_c),
                ),
            ],
            e.left > px(0.0) && e.top > px(0.0),
        );
        let tr_c = cap(r.top_right, max_x.min(max_y));
        push_edge(
            ResizeEdge::TopRight,
            &[
                Bounds::new(
                    point(b.right() - tr_x, b.top() - out_t),
                    size(out_r + tr_x, out_t + inward),
                ),
                Bounds::new(
                    point(b.right() - inward, b.top() - out_t),
                    size(out_r + inward, out_t + tr_y),
                ),
                Bounds::new(
                    point(b.right() - tr_c, b.top() - out_t),
                    size(out_r + tr_c, out_t + tr_c),
                ),
            ],
            e.right > px(0.0) && e.top > px(0.0),
        );
        let bl_c = cap(r.bottom_left, max_x.min(max_y));
        push_edge(
            ResizeEdge::BottomLeft,
            &[
                Bounds::new(
                    point(b.left() - out_l, b.bottom() - inward),
                    size(out_l + bl_x, out_b + inward),
                ),
                Bounds::new(
                    point(b.left() - out_l, b.bottom() - bl_y),
                    size(out_l + inward, out_b + bl_y),
                ),
                Bounds::new(
                    point(b.left() - out_l, b.bottom() - bl_c),
                    size(out_l + bl_c, out_b + bl_c),
                ),
            ],
            e.left > px(0.0) && e.bottom > px(0.0),
        );
        let br_c = cap(r.bottom_right, max_x.min(max_y));
        push_edge(
            ResizeEdge::BottomRight,
            &[
                Bounds::new(
                    point(b.right() - br_x, b.bottom() - inward),
                    size(out_r + br_x, out_b + inward),
                ),
                Bounds::new(
                    point(b.right() - inward, b.bottom() - br_y),
                    size(out_r + inward, out_b + br_y),
                ),
                Bounds::new(
                    point(b.right() - br_c, b.bottom() - br_c),
                    size(out_r + br_c, out_b + br_c),
                ),
            ],
            e.right > px(0.0) && e.bottom > px(0.0),
        );
        groups
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        hits: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let g = &self.geometry;
        if self.client {
            let scale = window.scale_factor();
            let visible = snap_bounds_to_device(g.visible, scale);
            let radii = g.corner_radii.clamp_radii_for_quad_size(visible.size);
            let rounded_clip_supported = window.is_rounded_clip_supported();
            if g.insets.top > px(0.0)
                || g.insets.bottom > px(0.0)
                || g.insets.left > px(0.0)
                || g.insets.right > px(0.0)
            {
                window.paint_drop_shadows(visible, radii, &self.style.shadows);
                paint_outer_border(
                    window,
                    visible,
                    radii,
                    g.insets,
                    self.style.outer_border_width,
                    self.style.outer_border_color,
                    scale,
                    rounded_clip_supported,
                );
            }
            let has_border = self.style.border_color.a > 0.0
                && (g.border_widths.top > px(0.0)
                    || g.border_widths.right > px(0.0)
                    || g.border_widths.bottom > px(0.0)
                    || g.border_widths.left > px(0.0));
            if rounded_clip_supported {
                state.1.bounds = visible;
                state.1.radii = radii;
                let border_color = self.style.border_color;
                let border_widths = g.border_widths;
                window.with_rounded_clip(&state.1, |w| {
                    self.child.paint(w, cx);
                    if has_border {
                        paint_clipped_border(w, visible, radii, border_widths, border_color, scale);
                    }
                });
            } else {
                self.child.paint(window, cx);
                if has_border {
                    window.paint_quad(
                        gpui::outline(visible, self.style.border_color, Default::default())
                            .corner_radii(radii)
                            .border_widths(g.border_widths),
                    );
                }
            }
        } else {
            self.child.paint(window, cx);
        }
        if !hits.is_empty() {
            for (boxes, edge) in hits.iter() {
                let cursor = match edge {
                    ResizeEdge::Top | ResizeEdge::Bottom => gpui::CursorStyle::ResizeUpDown,
                    ResizeEdge::Left | ResizeEdge::Right => gpui::CursorStyle::ResizeLeftRight,
                    ResizeEdge::TopLeft | ResizeEdge::BottomRight => {
                        gpui::CursorStyle::ResizeUpLeftDownRight
                    }
                    ResizeEdge::TopRight | ResizeEdge::BottomLeft => {
                        gpui::CursorStyle::ResizeUpRightDownLeft
                    }
                };
                for hitbox in boxes {
                    window.set_cursor_style(cursor, hitbox);
                }
            }
            let hits = std::mem::take(hits);
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase.bubble() && event.button == MouseButton::Left {
                    for (boxes, edge) in &hits {
                        if boxes
                            .iter()
                            .any(|hitbox| hitbox.is_hovered_at(event.position, window))
                        {
                            window.start_window_resize(*edge);
                            cx.stop_propagation();
                            break;
                        }
                    }
                }
            });
        }
    }
}
