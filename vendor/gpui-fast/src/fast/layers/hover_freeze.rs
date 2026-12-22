//! Container-scoped hover suppression while scrolling under a stationary pointer.
//!
//! A wheel (or smooth-scroll glide triggered by a wheel) moves content beneath a
//! stationary pointer without the pointer itself moving. Updating hover on every
//! passing row causes visual flicker and kicks cached scroll layers off their
//! tiles. Conversely, hiding hover *globally* for a fixed timeout breaks and
//! flashes stationary chrome and floating overlays outside the scroller.
//!
//! Instead, we track:
//! 1. The pointer position (`wheel_anchor`) when a wheel event arrives.
//! 2. The exact scroll containers (`frozen_containers`) whose offset actually
//!    moved while the pointer stayed at `wheel_anchor`.
//! 3. The subset of currently hit-tested hitboxes (`frozen_hit_ids`) that fall
//!    inside those frozen containers' scrolled-content hitbox ranges.
//!
//! While drawing, hover is suppressed *only* for `frozen_hit_ids` (and foretold
//! list hit-tests are skipped *only* for frozen containers), leaving ancestor
//! chrome, sibling panes, and floating/`deferred` overlays untouched. Event
//! dispatch is never suppressed so clicks land immediately. Any real pointer
//! movement (`MouseMove` away from `wheel_anchor`) or `MouseExited` ends the
//! freeze at once without periodic timer bounce.
//!
//! Listeners that last heard `true` are tracked in [`HoveredListener`] so rows
//! virtualized out of a scrolling container still receive `false` cleanly.

use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui_util::collections::FxHashSet;
use smallvec::SmallVec;

use crate::{
    App, GlobalElementId, HitTest, Hitbox, HitboxId, HoverListenerMode, MouseDownEvent, Pixels,
    Point, Window,
};

/// Per-window scroll hover-freeze state.
pub(crate) struct HoverFreeze {
    /// Pointer position of the latest wheel event, held until the pointer moves or exits.
    wheel_anchor: Option<Point<Pixels>>,
    /// Scroll containers that actually scrolled while the pointer stayed at `wheel_anchor`.
    frozen_containers: FxHashSet<GlobalElementId>,
    /// Hitboxes in the current `mouse_hit_test` belonging to `frozen_containers`' scrolled children.
    frozen_hit_ids: SmallVec<[HitboxId; 8]>,
    /// Off in `gpui`'s own tests unless explicitly enabled via [`Window::set_hover_freeze`].
    enabled: bool,
    /// Hover listeners that last heard `true`, for releasing virtualized/unmounted rows.
    hovered: Vec<HoveredListener>,
}

impl Default for HoverFreeze {
    fn default() -> Self {
        Self {
            wheel_anchor: None,
            frozen_containers: FxHashSet::default(),
            frozen_hit_ids: SmallVec::new(),
            enabled: !cfg!(test),
            hovered: Vec::new(),
        }
    }
}

/// A hover listener currently in the `hovered = true` state.
#[derive(Clone)]
struct HoveredListener {
    was_hovered: Rc<RefCell<bool>>,
    has_mouse_down: Rc<RefCell<Option<MouseDownEvent>>>,
    listener: Rc<dyn Fn(&bool, &mut Window, &mut App)>,
    hitbox: Hitbox,
    mode: HoverListenerMode,
}

impl HoveredListener {
    fn update(&self, is_hovered: bool, window: &mut Window, cx: &mut App) {
        if is_hovered == *self.was_hovered.borrow() {
            return;
        }
        *self.was_hovered.borrow_mut() = is_hovered;
        self.heard(is_hovered, window);
        (self.listener)(&is_hovered, window, cx);
    }

    fn heard(&self, is_hovered: bool, window: &mut Window) {
        if is_hovered {
            note_hovered(window, self);
        } else {
            let hovered = &mut window.fast_layers.hover_freeze.hovered;
            hovered.retain(|listener| !Rc::ptr_eq(&listener.was_hovered, &self.was_hovered));
        }
    }

    fn still_hovered(&self, window: &Window, cx: &App) -> bool {
        let still_present = window
            .rendered_frame
            .hitboxes
            .iter()
            .any(|hitbox| hitbox.id == self.hitbox.id);
        if !still_present {
            return false;
        }
        if self.has_mouse_down.borrow().is_some() {
            return true;
        }
        !cx.has_active_drag() && self.mode.is_hovered(&self.hitbox, window)
    }
}

/// Wraps an element's `on_hover` listener so it is tracked while hovered.
pub(crate) fn track_listener(
    window: &mut Window,
    was_hovered: &Rc<RefCell<bool>>,
    has_mouse_down: &Rc<RefCell<Option<MouseDownEvent>>>,
    listener: impl Fn(&bool, &mut Window, &mut App) + 'static,
    hitbox: &Hitbox,
    mode: HoverListenerMode,
) -> Rc<dyn Fn(&bool, &mut Window, &mut App)> {
    let tracked = HoveredListener {
        was_hovered: was_hovered.clone(),
        has_mouse_down: has_mouse_down.clone(),
        listener: Rc::new(listener),
        hitbox: hitbox.clone(),
        mode,
    };
    if *was_hovered.borrow() {
        note_hovered(window, &tracked);
    }
    Rc::new(
        move |is_hovered: &bool, window: &mut Window, cx: &mut App| {
            tracked.heard(*is_hovered, window);
            (tracked.listener)(is_hovered, window, cx);
        },
    )
}

fn note_hovered(window: &mut Window, listener: &HoveredListener) {
    let hovered = &mut window.fast_layers.hover_freeze.hovered;
    match hovered
        .iter_mut()
        .find(|held| Rc::ptr_eq(&held.was_hovered, &listener.was_hovered))
    {
        Some(held) => *held = listener.clone(),
        None => hovered.push(listener.clone()),
    }
}

/// Releases tracked hover listeners whose hitbox disappeared (e.g. scrolled out of a
/// virtualized viewport) or is no longer hovered after the frame swapped into place.
pub(crate) fn release_unhovered(window: &mut Window, cx: &mut App) {
    if window.fast_layers.hover_freeze.hovered.is_empty() {
        return;
    }
    for index in 0..window.fast_layers.hover_freeze.hovered.len() {
        let held = &window.fast_layers.hover_freeze.hovered[index];
        if !held.still_hovered(window, cx) {
            let held = held.clone();
            window.defer(cx, move |window, cx| held.update(false, window, cx));
        }
    }
}

/// Whether scroll hover suppression is enabled on `window`.
#[inline]
pub(crate) fn is_enabled(window: &Window) -> bool {
    window.fast_layers.hover_freeze.enabled
}

/// Records the pointer anchor for an incoming wheel event without freezing any container yet.
pub(crate) fn note_wheel_anchor(window: &mut Window) {
    let freeze = &mut window.fast_layers.hover_freeze;
    if !freeze.enabled {
        return;
    }
    freeze.wheel_anchor = Some(window.mouse_position);
}

/// Notes a wheel event at the pointer's position; containers freeze once they scroll.
pub(crate) fn note_wheel(
    window: &mut Window,
    _cx: &mut App,
    _event: &crate::ScrollEvent,
) {
    note_wheel_anchor(window);
}

/// Ends the freeze when the pointer is dragged with a button held.
pub(crate) fn note_pointer(window: &mut Window, event: &crate::PlatformInput) {
    if let crate::PlatformInput::MouseMove(event) = event
        && event.pressed_button.is_some()
    {
        clear(window);
    }
}

/// Whether a wheel event occurred and the pointer has not moved since.
#[inline]
pub(crate) fn has_wheel_anchor(window: &Window) -> bool {
    let freeze = &window.fast_layers.hover_freeze;
    freeze.enabled
        && freeze
            .wheel_anchor
            .is_some_and(|anchor| anchor == window.mouse_position)
}

/// Marks scroll container `id` as frozen after its scroll offset actually changed while the
/// pointer stayed stationary at `wheel_anchor`, and refreshes `frozen_hit_ids` against the
/// currently rendered frame so retained checks and tooltip handlers see it immediately.
pub(crate) fn note_container_scrolled(window: &mut Window, id: &GlobalElementId) {
    if !has_wheel_anchor(window) {
        return;
    }
    let inserted = window
        .fast_layers
        .hover_freeze
        .frozen_containers
        .insert(id.clone());
    if inserted {
        refresh_frozen_hits_from_rendered(window);
    }
}

/// Ends the freeze immediately when the pointer moves to a different position.
pub(crate) fn on_mouse_move(window: &mut Window, position: Point<Pixels>) {
    let freeze = &mut window.fast_layers.hover_freeze;
    if freeze.wheel_anchor.is_some_and(|anchor| anchor != position) {
        let was_frozen = !freeze.frozen_containers.is_empty();
        freeze.wheel_anchor = None;
        freeze.frozen_containers.clear();
        freeze.frozen_hit_ids.clear();
        if was_frozen {
            window.refresh();
        }
    }
}

/// Clears all scroll-freeze state (e.g. when the pointer exits the window).
pub(crate) fn clear(window: &mut Window) {
    let freeze = &mut window.fast_layers.hover_freeze;
    let was_frozen = !freeze.frozen_containers.is_empty();
    freeze.wheel_anchor = None;
    freeze.frozen_containers.clear();
    freeze.frozen_hit_ids.clear();
    if was_frozen {
        window.refresh();
    }
}

/// Recomputes `frozen_hit_ids` for `window.mouse_hit_test` against `window.next_frame`.
pub(crate) fn refresh_frozen_hits_from_next(window: &mut Window) {
    recompute_frozen_hits(
        &mut window.fast_layers.hover_freeze,
        &window.mouse_hit_test,
        &window.next_frame.hitboxes,
        &window.next_frame.scroll_hitbox_ranges,
    );
}

/// Recomputes `frozen_hit_ids` for `window.mouse_hit_test` against `window.rendered_frame`.
pub(crate) fn refresh_frozen_hits_from_rendered(window: &mut Window) {
    recompute_frozen_hits(
        &mut window.fast_layers.hover_freeze,
        &window.mouse_hit_test,
        &window.rendered_frame.hitboxes,
        &window.rendered_frame.scroll_hitbox_ranges,
    );
}

fn recompute_frozen_hits(
    freeze: &mut HoverFreeze,
    hit_test: &HitTest,
    hitboxes: &[Hitbox],
    scroll_ranges: &[(GlobalElementId, Range<usize>)],
) {
    freeze.frozen_hit_ids.clear();
    if !freeze.enabled || freeze.frozen_containers.is_empty() || hit_test.hover_hitbox_count == 0 {
        return;
    }
    let hover_ids = &hit_test.ids[..hit_test.hover_hitbox_count.min(hit_test.ids.len())];
    if hover_ids.is_empty() {
        return;
    }
    for (container_id, range) in scroll_ranges {
        if !freeze.frozen_containers.contains(container_id) {
            continue;
        }
        let end = range.end.min(hitboxes.len());
        let start = range.start.min(end);
        for hitbox in &hitboxes[start..end] {
            if hover_ids.contains(&hitbox.id) && !freeze.frozen_hit_ids.contains(&hitbox.id) {
                freeze.frozen_hit_ids.push(hitbox.id);
                if freeze.frozen_hit_ids.len() == hover_ids.len() {
                    return;
                }
            }
        }
    }
}

/// Copies and shifts scroll container hitbox ranges covered by a reused prepaint segment.
pub(crate) fn copy_scroll_hitbox_ranges(
    rendered_ranges: &[(GlobalElementId, Range<usize>)],
    next_ranges: &mut Vec<(GlobalElementId, Range<usize>)>,
    rendered_hitboxes: Range<usize>,
    next_hitboxes_start: usize,
) {
    for (id, range) in rendered_ranges {
        if range.start >= rendered_hitboxes.start && range.end <= rendered_hitboxes.end {
            let start = range.start - rendered_hitboxes.start + next_hitboxes_start;
            let end = range.end - rendered_hitboxes.start + next_hitboxes_start;
            next_ranges.push((id.clone(), start..end));
        }
    }
}

/// Whether scroll container `id` currently suppresses hover on its scrolled content.
#[inline]
pub(crate) fn is_container_frozen(window: &Window, id: &GlobalElementId) -> bool {
    let freeze = &window.fast_layers.hover_freeze;
    freeze.enabled && freeze.frozen_containers.contains(id)
}

/// Whether any scroll container in `window` is currently holding hover suppressed.
pub(crate) fn frozen(window: &Window) -> bool {
    let freeze = &window.fast_layers.hover_freeze;
    freeze.enabled && !freeze.frozen_containers.is_empty()
}

/// Whether a frame being drawn leaves hover listeners as they were.
pub(crate) fn holds_listeners(window: &Window) -> bool {
    !window.invalidator.not_drawing() && frozen(window)
}

/// Whether `hitbox` currently belongs to a frozen scroll container's scrolled content.
#[inline]
pub(crate) fn is_hitbox_frozen(window: &Window, hitbox: HitboxId) -> bool {
    let freeze = &window.fast_layers.hover_freeze;
    !freeze.frozen_hit_ids.is_empty() && freeze.frozen_hit_ids.contains(&hitbox)
}

/// Whether `hitbox` has hover suppressed during drawing due to container scroll freeze.
#[inline]
pub(crate) fn is_drawing_frozen_hitbox(window: &Window, hitbox: HitboxId) -> bool {
    !window.invalidator.not_drawing() && is_hitbox_frozen(window, hitbox)
}

/// Whether hover reads as `false` for `hitbox` (unless pointer-captured): during
/// keyboard input modality, or while drawing inside a frozen scroll container.
///
/// Event dispatch is not drawing, so clicks under a stationary pointer after
/// scrolling still reach their handler immediately.
#[inline]
pub(crate) fn hides_hover(window: &Window, hitbox: HitboxId) -> bool {
    window.last_input_was_keyboard() || is_drawing_frozen_hitbox(window, hitbox)
}

impl Window {
    /// Turns holding hover still while a wheel scrolls on or off for this window (tests only).
    #[cfg(test)]
    pub(crate) fn set_hover_freeze(&mut self, enabled: bool) {
        let freeze = &mut self.fast_layers.hover_freeze;
        freeze.enabled = enabled;
        freeze.wheel_anchor = None;
        freeze.frozen_containers.clear();
        freeze.frozen_hit_ids.clear();
    }
}
