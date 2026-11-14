//! Pure anchored-overlay geometry solver, focus restoration and submenu keep-alive corridor.

use gpui::{App, Bounds, FocusHandle, Pixels, Point, Size, Window, point, px, size};

/// Preferred side of an anchored overlay relative to its trigger bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverlaySide {
    #[default]
    Bottom,
    Top,
    Right,
    Left,
}

impl OverlaySide {
    pub const fn opposite(self) -> Self {
        match self {
            Self::Bottom => Self::Top,
            Self::Top => Self::Bottom,
            Self::Right => Self::Left,
            Self::Left => Self::Right,
        }
    }

    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Bottom | Self::Top)
    }

    pub const fn is_horizontal(self) -> bool {
        matches!(self, Self::Right | Self::Left)
    }
}

/// Cross-axis alignment of an anchored overlay relative to its trigger bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverlayAlign {
    #[default]
    Start,
    Center,
    End,
}

/// Configuration for [`resolve_overlay_bounds`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayPlacement {
    pub side: OverlaySide,
    pub align: OverlayAlign,
    pub gap: Pixels,
    pub viewport_margin: Pixels,
    pub flip: bool,
}

impl Default for OverlayPlacement {
    fn default() -> Self {
        Self {
            side: OverlaySide::Bottom,
            align: OverlayAlign::Start,
            gap: px(4.0),
            viewport_margin: px(8.0),
            flip: true,
        }
    }
}

impl OverlayPlacement {
    pub fn new() -> Self {
        Self::default()
    }

    pub const fn side(mut self, side: OverlaySide) -> Self {
        self.side = side;
        self
    }

    pub const fn align(mut self, align: OverlayAlign) -> Self {
        self.align = align;
        self
    }

    pub const fn gap(mut self, gap: Pixels) -> Self {
        self.gap = gap;
        self
    }

    pub const fn viewport_margin(mut self, viewport_margin: Pixels) -> Self {
        self.viewport_margin = viewport_margin;
        self
    }

    pub const fn flip(mut self, flip: bool) -> Self {
        self.flip = flip;
        self
    }
}

/// Final resolved side and clamped window bounds for an anchored overlay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedOverlay {
    pub side: OverlaySide,
    pub bounds: Bounds<Pixels>,
}

/// Resolves anchored popup bounds with 4-way primary-axis overflow flipping and margin clamping.
pub fn resolve_overlay_bounds(
    trigger: Bounds<Pixels>,
    popup_size: Size<Pixels>,
    viewport: Size<Pixels>,
    placement: OverlayPlacement,
) -> ResolvedOverlay {
    let margin = placement.viewport_margin.max(Pixels::ZERO);
    let mut side = placement.side;
    let mut origin = desired_origin(trigger, popup_size, side, placement.align, placement.gap);

    if placement.flip {
        let primary_overflow = side_overflow(side, origin, popup_size, viewport, margin);
        if primary_overflow > Pixels::ZERO {
            let opposite = side.opposite();
            let opposite_origin = desired_origin(
                trigger,
                popup_size,
                opposite,
                placement.align,
                placement.gap,
            );
            let opposite_overflow =
                side_overflow(opposite, opposite_origin, popup_size, viewport, margin);
            if opposite_overflow < primary_overflow {
                side = opposite;
                origin = opposite_origin;
            }
        }
    }

    let max_x = (viewport.width - margin - popup_size.width).max(margin);
    let max_y = (viewport.height - margin - popup_size.height).max(margin);
    origin.x = origin.x.clamp(margin, max_x);
    origin.y = origin.y.clamp(margin, max_y);

    ResolvedOverlay {
        side,
        bounds: Bounds::new(origin, popup_size),
    }
}

fn desired_origin(
    trigger: Bounds<Pixels>,
    popup_size: Size<Pixels>,
    side: OverlaySide,
    align: OverlayAlign,
    gap: Pixels,
) -> Point<Pixels> {
    match side {
        OverlaySide::Bottom => point(
            align_axis(trigger.left(), trigger.size.width, popup_size.width, align),
            trigger.bottom() + gap,
        ),
        OverlaySide::Top => point(
            align_axis(trigger.left(), trigger.size.width, popup_size.width, align),
            trigger.top() - gap - popup_size.height,
        ),
        OverlaySide::Right => point(
            trigger.right() + gap,
            align_axis(trigger.top(), trigger.size.height, popup_size.height, align),
        ),
        OverlaySide::Left => point(
            trigger.left() - gap - popup_size.width,
            align_axis(trigger.top(), trigger.size.height, popup_size.height, align),
        ),
    }
}

fn align_axis(
    start: Pixels,
    trigger_len: Pixels,
    popup_len: Pixels,
    align: OverlayAlign,
) -> Pixels {
    match align {
        OverlayAlign::Start => start,
        OverlayAlign::Center => start + (trigger_len - popup_len) * 0.5,
        OverlayAlign::End => start + trigger_len - popup_len,
    }
}

fn side_overflow(
    side: OverlaySide,
    origin: Point<Pixels>,
    popup_size: Size<Pixels>,
    viewport: Size<Pixels>,
    margin: Pixels,
) -> Pixels {
    let (pos, len, viewport_len) = if side.is_vertical() {
        (origin.y, popup_size.height, viewport.height)
    } else {
        (origin.x, popup_size.width, viewport.width)
    };
    let min_edge = margin;
    let max_edge = (viewport_len - margin).max(margin);
    (min_edge - pos).max(Pixels::ZERO) + ((pos + len) - max_edge).max(Pixels::ZERO)
}

/// Captures keyboard focus when an overlay opens and restores it deterministically on close.
#[derive(Clone, Debug, Default)]
pub struct FocusRestore {
    saved: Option<FocusHandle>,
    captured: bool,
}

impl FocusRestore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `window.focused(cx)` on transition from closed to open (idempotent while open).
    pub fn capture(&mut self, window: &Window, cx: &App) {
        if !self.captured {
            self.saved = window.focused(cx);
            self.captured = true;
        }
    }

    /// Restores the saved [`FocusHandle`], if any, so dismissal never drops keyboard focus.
    pub fn restore(&mut self, window: &mut Window, cx: &mut App) {
        self.captured = false;
        if let Some(handle) = self.saved.take() {
            handle.focus(window, cx);
        }
    }

    /// Clears the saved handle without restoring focus (for explicit focus transfer).
    pub fn clear(&mut self) {
        self.saved = None;
        self.captured = false;
    }

    pub fn saved(&self) -> Option<&FocusHandle> {
        self.saved.as_ref()
    }

    pub const fn is_captured(&self) -> bool {
        self.captured
    }
}

/// Diagonal pointer keep-alive region linking a submenu's parent row to its open popup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubmenuCorridor {
    pub trigger_row: Bounds<Pixels>,
    pub submenu: Bounds<Pixels>,
    pub side: OverlaySide,
}

impl SubmenuCorridor {
    pub const fn new(
        trigger_row: Bounds<Pixels>,
        submenu: Bounds<Pixels>,
        side: OverlaySide,
    ) -> Self {
        Self {
            trigger_row,
            submenu,
            side,
        }
    }

    pub fn contains(&self, pointer: Point<Pixels>) -> bool {
        is_in_submenu_corridor(pointer, self.trigger_row, self.submenu, self.side)
    }
}

/// Returns `true` when `pointer` lies inside `trigger_row`, `submenu` expanded by `4px`,
/// or the convex diagonal corridor from `trigger_row` to the near edge of `submenu`.
pub fn is_in_submenu_corridor(
    pointer: Point<Pixels>,
    trigger_row: Bounds<Pixels>,
    submenu: Bounds<Pixels>,
    side: OverlaySide,
) -> bool {
    if rect_contains(trigger_row, pointer) {
        return true;
    }
    if submenu.size.width <= Pixels::ZERO || submenu.size.height <= Pixels::ZERO {
        return false;
    }
    let pad = px(4.0);
    let expanded = Bounds::new(
        point(submenu.left() - pad, submenu.top() - pad),
        size(
            submenu.size.width + pad * 2.0,
            submenu.size.height + pad * 2.0,
        ),
    );
    if rect_contains(expanded, pointer) {
        return true;
    }
    if trigger_row.size.width <= Pixels::ZERO || trigger_row.size.height <= Pixels::ZERO {
        return false;
    }

    let (exit_a, exit_b, near_a, near_b) = match side {
        OverlaySide::Right => (
            point(trigger_row.right(), trigger_row.top()),
            point(trigger_row.right(), trigger_row.bottom()),
            point(submenu.left(), expanded.top()),
            point(submenu.left(), expanded.bottom()),
        ),
        OverlaySide::Left => (
            point(trigger_row.left(), trigger_row.top()),
            point(trigger_row.left(), trigger_row.bottom()),
            point(submenu.right(), expanded.top()),
            point(submenu.right(), expanded.bottom()),
        ),
        OverlaySide::Bottom => (
            point(trigger_row.left(), trigger_row.bottom()),
            point(trigger_row.right(), trigger_row.bottom()),
            point(expanded.left(), submenu.top()),
            point(expanded.right(), submenu.top()),
        ),
        OverlaySide::Top => (
            point(trigger_row.left(), trigger_row.top()),
            point(trigger_row.right(), trigger_row.top()),
            point(expanded.left(), submenu.bottom()),
            point(expanded.right(), submenu.bottom()),
        ),
    };

    let apex = trigger_row.center();
    point_in_triangle(pointer, apex, near_a, near_b)
        || point_in_triangle(pointer, exit_a, exit_b, near_a)
        || point_in_triangle(pointer, exit_b, near_b, near_a)
}

fn rect_contains(bounds: Bounds<Pixels>, p: Point<Pixels>) -> bool {
    bounds.size.width > Pixels::ZERO
        && bounds.size.height > Pixels::ZERO
        && p.x >= bounds.left()
        && p.x <= bounds.right()
        && p.y >= bounds.top()
        && p.y <= bounds.bottom()
}

fn point_in_triangle(
    p: Point<Pixels>,
    a: Point<Pixels>,
    b: Point<Pixels>,
    c: Point<Pixels>,
) -> bool {
    let cross = |p1: Point<Pixels>, p2: Point<Pixels>, p3: Point<Pixels>| -> f32 {
        (f32::from(p1.x) - f32::from(p3.x)) * (f32::from(p2.y) - f32::from(p3.y))
            - (f32::from(p2.x) - f32::from(p3.x)) * (f32::from(p1.y) - f32::from(p3.y))
    };
    let d1 = cross(p, a, b);
    let d2 = cross(p, b, c);
    let d3 = cross(p, c, a);
    let eps = 0.01;
    (d1 >= -eps && d2 >= -eps && d3 >= -eps) || (d1 <= eps && d2 <= eps && d3 <= eps)
}
