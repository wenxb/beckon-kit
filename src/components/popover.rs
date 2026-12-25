use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, Display, Element, ElementId, Entity, FocusHandle, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, MouseButton, ParentElement, Pixels, Position,
    Refineable, RenderOnce, Role, SharedString, Style, StyleRefinement, Styled, Window, canvas,
    deferred, div, point, prelude::*, px,
};

use crate::{
    components::Surface,
    material::{Backdrop, Material},
    overlay::{FocusRestore, OverlayAlign, OverlayPlacement, OverlaySide, resolve_overlay_bounds},
    theme::Theme,
};

pub type PopoverSide = OverlaySide;
pub type PopoverAlign = OverlayAlign;

type CloseHandler = Rc<dyn Fn(&(), &mut Window, &mut App)>;
type ContentBuilder = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;

struct PopoverState {
    was_open: bool,
    focus_restore: FocusRestore,
    popup_focus: FocusHandle,
    trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl PopoverState {
    fn new(cx: &mut App) -> Self {
        Self {
            was_open: false,
            focus_restore: FocusRestore::new(),
            popup_focus: cx.focus_handle().tab_stop(false),
            trigger_bounds: Rc::new(Cell::new(None)),
        }
    }
}

/// Controlled anchored overlay supporting inline triggers or explicit anchor bounds,
/// 4-way viewport-aware placement, solid or frosted surfaces, Escape/outside dismissal,
/// and deterministic keyboard focus restoration.
#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    open: bool,
    label: Option<SharedString>,
    trigger: Option<AnyElement>,
    anchor_bounds: Option<Bounds<Pixels>>,
    placement: OverlayPlacement,
    material: Material,
    backdrop: Option<Rc<dyn Backdrop>>,
    focus: Option<FocusHandle>,
    auto_focus: bool,
    restore_focus: bool,
    dismiss_on_escape: bool,
    dismiss_on_outside_click: bool,
    ignore_trigger_on_outside_click: bool,
    keep_mounted: bool,
    use_default_surface: bool,
    extra_toggle_bounds: Option<Rc<Cell<Bounds<Pixels>>>>,
    extra_inside_bounds: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    panel_bounds_sink: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    on_close: Option<CloseHandler>,
    children: Vec<AnyElement>,
    content_builders: Vec<ContentBuilder>,
    style: StyleRefinement,
}

impl Popover {
    pub fn new(id: impl Into<ElementId>, open: bool) -> Self {
        Self {
            id: id.into(),
            open,
            label: None,
            trigger: None,
            anchor_bounds: None,
            placement: OverlayPlacement::default(),
            material: Material::Solid,
            backdrop: None,
            focus: None,
            auto_focus: true,
            restore_focus: true,
            dismiss_on_escape: true,
            dismiss_on_outside_click: true,
            ignore_trigger_on_outside_click: true,
            keep_mounted: false,
            use_default_surface: true,
            extra_toggle_bounds: None,
            extra_inside_bounds: None,
            panel_bounds_sink: None,
            on_close: None,
            children: Vec::new(),
            content_builders: Vec::new(),
            style: StyleRefinement::default(),
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    pub fn anchor_bounds(mut self, bounds: Bounds<Pixels>) -> Self {
        self.anchor_bounds = Some(bounds);
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.children.push(content.into_any_element());
        self
    }

    /// Lazily builds body content only when `open || keep_mounted`, avoiding work while hidden.
    pub fn content_with<E: IntoElement>(
        mut self,
        build: impl FnOnce(&mut Window, &mut App) -> E + 'static,
    ) -> Self {
        self.content_builders.push(Box::new(move |window, cx| {
            build(window, cx).into_any_element()
        }));
        self
    }

    pub fn placement(mut self, placement: OverlayPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn side(mut self, side: OverlaySide) -> Self {
        self.placement.side = side;
        self
    }

    pub fn align(mut self, align: OverlayAlign) -> Self {
        self.placement.align = align;
        self
    }

    pub fn gap(mut self, gap: Pixels) -> Self {
        self.placement.gap = gap;
        self
    }

    pub fn viewport_margin(mut self, margin: Pixels) -> Self {
        self.placement.viewport_margin = margin;
        self
    }

    pub fn flip(mut self, flip: bool) -> Self {
        self.placement.flip = flip;
        self
    }

    pub fn material(mut self, material: Material) -> Self {
        self.material = material;
        self
    }

    pub fn frosted(self) -> Self {
        self.material(Material::Frosted)
    }

    pub fn backdrop(mut self, backdrop: impl Backdrop) -> Self {
        self.backdrop = Some(Rc::new(backdrop));
        self
    }

    pub fn focus_handle(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Control whether opening the popover automatically moves focus into its panel.
    pub fn auto_focus(mut self, enabled: bool) -> Self {
        self.auto_focus = enabled;
        self
    }

    /// Keep the positioned panel mounted while `open == false` (e.g. for exit transitions).
    pub fn keep_mounted(mut self, keep: bool) -> Self {
        self.keep_mounted = keep;
        self
    }

    /// Disable the built-in `Surface` wrapper when the caller renders its own panel container.
    pub fn use_default_surface(mut self, enabled: bool) -> Self {
        self.use_default_surface = enabled;
        self
    }

    /// Exclude an auxiliary toggle container rect from outside-click dismissal.
    pub fn extra_toggle_bounds(mut self, bounds: Rc<Cell<Bounds<Pixels>>>) -> Self {
        self.extra_toggle_bounds = Some(bounds);
        self
    }

    /// Exclude an auxiliary floating rect (e.g. a sibling submenu) from outside-click dismissal.
    pub fn extra_inside_bounds(mut self, bounds: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        self.extra_inside_bounds = Some(bounds);
        self
    }

    /// Publish the prepainted window bounds of the popover surface for submenu anchoring.
    pub fn panel_bounds_sink(mut self, bounds: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        self.panel_bounds_sink = Some(bounds);
        self
    }

    pub fn restore_focus(mut self, enabled: bool) -> Self {
        self.restore_focus = enabled;
        self
    }

    pub fn dismiss_on_escape(mut self, enabled: bool) -> Self {
        self.dismiss_on_escape = enabled;
        self
    }

    pub fn dismiss_on_outside_click(mut self, enabled: bool) -> Self {
        self.dismiss_on_outside_click = enabled;
        self
    }

    pub fn ignore_trigger_on_outside_click(mut self, ignore: bool) -> Self {
        self.ignore_trigger_on_outside_click = ignore;
        self
    }

    pub fn on_close(mut self, callback: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(callback));
        self
    }
}

impl Styled for Popover {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for Popover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

fn close_and_restore(
    state_entity: &Entity<PopoverState>,
    restore_focus: bool,
    auto_focus: bool,
    popup_focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let saved = state_entity.update(cx, |state, _| {
        state.was_open = false;
        let saved = state.focus_restore.saved().cloned();
        state.focus_restore.clear();
        saved
    });
    if restore_focus
        && (auto_focus || popup_focus.contains_focused(window, cx))
        && let Some(handle) = saved
    {
        handle.focus(window, cx);
    }
}

fn dismiss_popover(
    state_entity: &Entity<PopoverState>,
    restore_focus: bool,
    auto_focus: bool,
    popup_focus: &FocusHandle,
    on_close: &Option<CloseHandler>,
    window: &mut Window,
    cx: &mut App,
) {
    close_and_restore(
        state_entity,
        restore_focus,
        auto_focus,
        popup_focus,
        window,
        cx,
    );
    if let Some(callback) = on_close {
        callback(&(), window, cx);
    }
    window.refresh();
}

fn escape_dismiss_handler(
    state: Entity<PopoverState>,
    restore_focus: bool,
    auto_focus: bool,
    focus: FocusHandle,
    on_close: Option<CloseHandler>,
) -> impl Fn(&gpui::KeyDownEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        if !event.keystroke.modifiers.modified() && event.keystroke.key.as_str() == "escape" {
            dismiss_popover(
                &state,
                restore_focus,
                auto_focus,
                &focus,
                &on_close,
                window,
                cx,
            );
            window.prevent_default();
            cx.stop_propagation();
        }
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state_entity =
            window.use_keyed_state((self.id.clone(), "popover-state"), cx, |_, cx| {
                PopoverState::new(cx)
            });
        let mounted = self.open || self.keep_mounted;
        let was_open = state_entity.read(cx).was_open;
        let popup_focus = (mounted || was_open).then(|| {
            self.focus
                .clone()
                .unwrap_or_else(|| state_entity.read(cx).popup_focus.clone())
                .tab_stop(false)
        });
        let trigger_sink = state_entity.read(cx).trigger_bounds.clone();

        if self.open {
            if !was_open {
                state_entity.update(cx, |state, inner_cx| {
                    if self.restore_focus {
                        state.focus_restore.capture(window, inner_cx);
                    }
                    state.was_open = true;
                });
                let focus = popup_focus.as_ref().expect("popup_focus when open");
                if self.auto_focus && !focus.contains_focused(window, cx) {
                    focus.focus(window, cx);
                }
            }
        } else if was_open {
            let focus = popup_focus.as_ref().expect("popup_focus when closing");
            close_and_restore(
                &state_entity,
                self.restore_focus,
                self.auto_focus,
                focus,
                window,
                cx,
            );
        }

        let has_trigger = self.trigger.is_some();
        let mut anchor_box = div().id((self.id.clone(), "anchor"));
        if let Some(trigger) = self.trigger {
            anchor_box = anchor_box.relative().flex().items_center().child(trigger);
            if mounted {
                let sink = trigger_sink.clone();
                anchor_box = anchor_box.child(
                    canvas(move |bounds, _, _| sink.set(Some(bounds)), |_, _, _, _| {})
                        .absolute()
                        .inset_0(),
                );
            }
        } else {
            trigger_sink.set(None);
            anchor_box = anchor_box.absolute().size_0();
        }

        if self.open && self.dismiss_on_escape && has_trigger {
            let key_focus = popup_focus.clone().expect("popup_focus when open");
            anchor_box = anchor_box.key_context("BeckonKitPopover").capture_key_down(
                escape_dismiss_handler(
                    state_entity.clone(),
                    self.restore_focus,
                    self.auto_focus,
                    key_focus,
                    self.on_close.clone(),
                ),
            );
        }

        if mounted {
            let theme = Theme::current(cx);
            let popup_focus = popup_focus.expect("popup_focus when mounted");
            let mut children = self.children;
            if !self.content_builders.is_empty() {
                children.reserve(self.content_builders.len());
                for build in self.content_builders {
                    children.push(build(window, cx));
                }
            }
            let content_node: AnyElement = if self.use_default_surface {
                let mut surface = Surface::new((self.id.clone(), "surface"))
                    .material(self.material)
                    .gap(px(4.0))
                    .p(px(6.0))
                    .rounded(px(theme.metrics.control_radius.max(8.0)))
                    .children(children);
                if let Some(backdrop) = self.backdrop {
                    surface = surface.shared_backdrop(backdrop);
                }
                surface.style().refine(&self.style);
                surface.into_any_element()
            } else {
                let mut raw = div().children(children);
                raw.style().refine(&self.style);
                raw.into_any_element()
            };
            let content_node: AnyElement = if let Some(sink) = self.panel_bounds_sink {
                div()
                    .relative()
                    .child(content_node)
                    .child(
                        canvas(move |b, _, _| sink.set(Some(b)), |_, _, _, _| {})
                            .absolute()
                            .inset_0(),
                    )
                    .into_any_element()
            } else {
                content_node
            };

            let mut panel = div()
                .id(self.id.clone())
                .debug_selector(|| self.id.to_string())
                .key_context("BeckonKitPopover")
                .role(Role::Dialog)
                .track_focus(&popup_focus)
                .when_some(self.label, |el, label| el.aria_label(label))
                .child(content_node);

            if self.open {
                panel = panel
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_scroll(|_, _, cx| cx.stop_propagation());

                if self.dismiss_on_escape {
                    panel = panel.capture_key_down(escape_dismiss_handler(
                        state_entity.clone(),
                        self.restore_focus,
                        self.auto_focus,
                        popup_focus.clone(),
                        self.on_close.clone(),
                    ));
                }

                if self.dismiss_on_outside_click {
                    let out_state = state_entity;
                    let restore_focus = self.restore_focus;
                    let auto_focus = self.auto_focus;
                    let out_focus = popup_focus;
                    let ignore_trigger = self.ignore_trigger_on_outside_click;
                    let explicit_anchor = self.anchor_bounds;
                    let measured_trigger = trigger_sink.clone();
                    let extra_toggle = self.extra_toggle_bounds;
                    let extra_inside = self.extra_inside_bounds;
                    let on_close = self.on_close;
                    panel = panel.on_mouse_down_out(move |event, window, cx| {
                        let trigger_rect = explicit_anchor.or_else(|| measured_trigger.get());
                        if ignore_trigger
                            && trigger_rect.is_some_and(|rect| rect.contains(&event.position))
                        {
                            return;
                        }
                        if extra_toggle
                            .as_ref()
                            .is_some_and(|b| b.get().contains(&event.position))
                        {
                            return;
                        }
                        if extra_inside
                            .as_ref()
                            .and_then(|b| b.get())
                            .is_some_and(|b| b.contains(&event.position))
                        {
                            return;
                        }
                        dismiss_popover(
                            &out_state,
                            restore_focus,
                            auto_focus,
                            &out_focus,
                            &on_close,
                            window,
                            cx,
                        );
                        window.prevent_default();
                    });
                }
            }

            anchor_box = anchor_box.child(
                deferred(PositionedOverlay {
                    child: panel.into_any_element(),
                    explicit_anchor: self.anchor_bounds,
                    measured_trigger: trigger_sink,
                    placement: self.placement,
                })
                .with_priority(10),
            );
        } else if let Some(sink) = self.panel_bounds_sink {
            sink.set(None);
        }

        anchor_box
    }
}

struct PositionedOverlay {
    child: AnyElement,
    explicit_anchor: Option<Bounds<Pixels>>,
    measured_trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    placement: OverlayPlacement,
}

impl Element for PositionedOverlay {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let child_id = self.child.request_layout(window, cx);
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            ..Style::default()
        };
        let layout_id = window.request_layout(style, [child_id], cx);
        (layout_id, child_id)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child_id: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let child_bounds = window.layout_bounds(*child_id);
        let anchor = self
            .explicit_anchor
            .or_else(|| self.measured_trigger.get())
            .unwrap_or_default();
        let client_inset = if window.is_maximized() || window.is_fullscreen() {
            Pixels::ZERO
        } else {
            window
                .client_inset()
                .unwrap_or(Pixels::ZERO)
                .max(Pixels::ZERO)
        };
        let mut effective = self.placement;
        effective.viewport_margin = effective.viewport_margin.max(Pixels::ZERO) + client_inset;
        let resolved =
            resolve_overlay_bounds(anchor, child_bounds.size, window.viewport_size(), effective);

        let delta = resolved.bounds.origin - child_bounds.origin;
        let offset = point(delta.x.round(), delta.y.round());
        window.with_element_offset(offset, |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
