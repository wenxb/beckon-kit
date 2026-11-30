use std::collections::HashMap;
use std::rc::Rc;

use gpui::Refineable;
use gpui::{
    AnyElement, AnyView, App, ElementId, FocusHandle, IntoElement, ParentElement, RenderOnce, Role,
    SharedString, StyleRefinement, Styled, Window, canvas, div, prelude::*, px,
};

use crate::{
    element::Semantic,
    interaction::control_focus,
    theme::{Theme, control_transition},
};

type TooltipBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

pub struct Segment {
    pub id: SharedString,
    pub label: SharedString,
    pub disabled: bool,
    icon: Option<AnyElement>,
    tooltip: Option<TooltipBuilder>,
}

impl Segment {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            disabled: false,
            icon: None,
            tooltip: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Replace the visible label with a custom icon element while preserving `label` for ARIA.
    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    /// Attach a custom GPUI tooltip view builder to this segment item.
    pub fn tooltip(mut self, builder: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.tooltip = Some(Rc::new(builder));
        self
    }
}

#[derive(Default)]
struct SegSlideLayout {
    track_origin: Option<(f32, f32)>,
    slots: HashMap<SharedString, (f32, f32, f32, f32)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TabVariant {
    #[default]
    Segmented,
    Pills,
    Underline,
}

type ChangeHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// One tab stop, roving arrows; selection stays in the host, not an internal copy.
#[derive(IntoElement)]
pub struct SegmentedControl {
    id: ElementId,
    label: SharedString,
    segments: Vec<Segment>,
    selected: SharedString,
    disabled: bool,
    variant: TabVariant,
    pub(super) tab_semantics: bool,
    focus: Option<FocusHandle>,
    callback: Option<ChangeHandler>,
    style: StyleRefinement,
    item_style: StyleRefinement,
    selected_style: StyleRefinement,
    sliding_indicator: bool,
    indicator_style: StyleRefinement,
}

impl SegmentedControl {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        segments: impl IntoIterator<Item = Segment>,
        selected: impl Into<SharedString>,
    ) -> Self {
        let segments: Vec<_> = segments.into_iter().collect();
        assert!(
            segments.iter().enumerate().all(|(index, segment)| {
                !segments[..index]
                    .iter()
                    .any(|previous| previous.id == segment.id)
            }),
            "segment identities must be unique"
        );
        Self {
            id: id.into(),
            label: label.into(),
            segments,
            selected: selected.into(),
            disabled: false,
            variant: TabVariant::default(),
            tab_semantics: false,
            focus: None,
            callback: None,
            style: StyleRefinement::default(),
            item_style: StyleRefinement::default(),
            selected_style: StyleRefinement::default(),
            sliding_indicator: false,
            indicator_style: StyleRefinement::default(),
        }
    }

    /// Animate a sliding selection pill behind the active segment item.
    pub fn sliding_indicator(mut self, enabled: bool) -> Self {
        self.sliding_indicator = enabled;
        self
    }

    /// Refine the sliding indicator pill (background, shadow, corner radius, top/height).
    pub fn indicator_style(mut self, style: StyleRefinement) -> Self {
        self.indicator_style = style;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Refine each item, including padding, height, corner radius and typography.
    pub fn item_style(mut self, style: StyleRefinement) -> Self {
        self.item_style = style;
        self
    }

    /// Refine the selected item after the shared item style; disabled ink remains disabled.
    pub fn selected_style(mut self, style: StyleRefinement) -> Self {
        self.selected_style = style;
        self
    }

    pub fn variant(mut self, variant: TabVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn focus_handle(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn on_change(
        mut self,
        callback: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.callback = Some(Rc::new(callback));
        self
    }
}

impl Styled for SegmentedControl {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::current(cx);
        let enabled: Vec<_> = self
            .segments
            .iter()
            .filter(|segment| !segment.disabled)
            .map(|segment| segment.id.clone())
            .collect();
        let interactive = !self.disabled && !enabled.is_empty();
        let segmented = self.variant == TabVariant::Segmented;
        let underline = self.variant == TabVariant::Underline;
        let transparent = gpui::transparent_black();
        let focus = control_focus(self.id.clone(), self.focus, window, cx);
        let selector = self.id.to_string();
        let mut container = div()
            .id(self.id.clone())
            .key_context("BeckonKitSegmented")
            .role(if self.tab_semantics {
                Role::TabList
            } else {
                Role::RadioGroup
            })
            .aria_label(self.label)
            .debug_selector(move || selector)
            .relative()
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(if segmented { 3.0 } else { 0.0 }))
            .rounded(px(if underline {
                0.0
            } else {
                theme.metrics.control_radius + 4.0
            }))
            .bg(if segmented {
                theme.colors.canvas
            } else {
                transparent
            });
        let slide_layout = (self.sliding_indicator && !underline).then(|| {
            window.use_keyed_state((self.id.clone(), "seg-slide-layout"), cx, |_, _| {
                SegSlideLayout::default()
            })
        });
        let active_slot = slide_layout
            .as_ref()
            .and_then(|ent| ent.read(cx).slots.get(&self.selected).copied())
            .filter(|&(_, _, w, h)| w > 1.0 && h > 1.0);
        if let Some(layout_ent) = &slide_layout {
            let track_ent = layout_ent.clone();
            container = container.child(
                canvas(
                    move |b, _, cx| {
                        let x = f32::from(b.origin.x);
                        let y = f32::from(b.origin.y);
                        if track_ent
                            .read(cx)
                            .track_origin
                            .is_none_or(|(px0, py0)| (px0 - x).abs() > 0.25 || (py0 - y).abs() > 0.25)
                        {
                            track_ent.update(cx, |st, _| {
                                st.track_origin = Some((x, y));
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
            if let Some((tx, ty, tw, th)) = active_slot {
                let pill_x = control_transition(
                    (self.id.clone(), "seg-slide-x"),
                    tx,
                    self.disabled,
                    window,
                    cx,
                );
                let pill_w = control_transition(
                    (self.id.clone(), "seg-slide-w"),
                    tw,
                    self.disabled,
                    window,
                    cx,
                );
                let mut pill = div()
                    .id((self.id.clone(), "active-pill"))
                    .absolute()
                    .top(px(ty))
                    .left(px(pill_x))
                    .w(px(pill_w))
                    .h(px(th))
                    .rounded(px(theme.metrics.control_radius + 1.0))
                    .bg(theme.colors.selection);
                pill.style().refine(&self.indicator_style);
                container = container.child(pill);
            }
        }
        if interactive {
            let focused = focus.clone();
            let selected = self.selected.clone();
            let callback = self.callback.clone();
            let ring = theme.colors.focus;
            container = container
                .track_focus(&focus)
                .tab_index(0)
                .focus_visible(move |style| {
                    style.shadow(vec![
                        gpui::BoxShadow::new(px(0.0), px(0.0), ring).spread_radius(px(2.0)),
                    ])
                })
                .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                    focused.focus(window, cx)
                })
                .on_key_down(move |event, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let index = enabled.iter().position(|id| id == &selected).unwrap_or(0);
                    let next = match event.keystroke.key.as_str() {
                        "left" | "up" => (index + enabled.len() - 1) % enabled.len(),
                        "right" | "down" => (index + 1) % enabled.len(),
                        "home" => 0,
                        "end" => enabled.len() - 1,
                        _ => return,
                    };
                    if let Some(callback) = &callback {
                        callback(&enabled[next], window, cx);
                    }
                    cx.stop_propagation();
                });
        }
        for segment in self.segments {
            let selected = self.selected == segment.id;
            let disabled = self.disabled || segment.disabled;
            let foreground = if disabled {
                theme.colors.disabled
            } else {
                theme.colors.secondary
            };
            let use_sliding_bg = self.sliding_indicator && !underline && active_slot.is_some();
            let mut item = div()
                .id((self.id.clone(), segment.id.clone()))
                .relative()
                .role(if self.tab_semantics {
                    Role::Tab
                } else {
                    Role::RadioButton
                })
                .aria_label(segment.label.clone())
                .when(self.tab_semantics, |item| item.aria_selected(selected))
                .when(!self.tab_semantics, |item| {
                    item.aria_toggled(if selected {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                })
                .when(selected, |element| element.aria_active_descendant())
                .debug_selector({
                    let id = format!("{}-{}", self.id, segment.id);
                    move || id
                })
                .flex()
                .items_center()
                .justify_center()
                .flex_1()
                .min_w_0()
                .min_h(px(theme.metrics.control_height))
                .px(px(12.0))
                .border_b(px(if underline { 2.0 } else { 0.0 }))
                .border_color(if underline && selected {
                    theme.colors.info
                } else {
                    transparent
                })
                .rounded(px(if underline {
                    0.0
                } else if segmented {
                    theme.metrics.control_radius + 1.0
                } else {
                    999.0
                }))
                .text_color(if selected && !disabled {
                    theme.colors.info
                } else {
                    foreground
                })
                .font_weight(if selected {
                    theme.typography.control_weight
                } else {
                    gpui::FontWeight::NORMAL
                })
                .when(selected && !underline && !use_sliding_bg, |element| {
                    element.bg(theme.colors.selection)
                })
                .when_some(segment.tooltip, |el, tip| {
                    el.tooltip(move |w, cx| tip(w, cx))
                })
                .child(match segment.icon {
                    Some(icon_el) => icon_el,
                    None => div().truncate().child(segment.label).into_any_element(),
                });
            if let Some(layout_ent) = &slide_layout {
                let slot_ent = layout_ent.clone();
                let seg_id = segment.id.clone();
                item = item.child(
                    canvas(
                        move |b, _, cx| {
                            let Some((tx, ty)) = slot_ent.read(cx).track_origin else {
                                return;
                            };
                            let w = f32::from(b.size.width);
                            let h = f32::from(b.size.height);
                            if w <= 1.0 || h <= 1.0 {
                                return;
                            }
                            let rel_x = (f32::from(b.origin.x) - tx).max(0.0);
                            let rel_y = (f32::from(b.origin.y) - ty).max(0.0);
                            let prev = slot_ent.read(cx).slots.get(&seg_id).copied();
                            if prev.is_none_or(|(px0, py0, pw0, ph0)| {
                                (px0 - rel_x).abs() > 0.25
                                    || (py0 - rel_y).abs() > 0.25
                                    || (pw0 - w).abs() > 0.25
                                    || (ph0 - h).abs() > 0.25
                            }) {
                                slot_ent.update(cx, |st, cx| {
                                    st.slots.insert(seg_id.clone(), (rel_x, rel_y, w, h));
                                    cx.notify();
                                });
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                );
            }
            item.style().refine(&self.item_style);
            if selected {
                item.style().refine(&self.selected_style);
                if use_sliding_bg {
                    item.style().background = None;
                    item.style().box_shadow = None;
                }
            }
            if disabled {
                item = item.text_color(theme.colors.disabled);
            }
            if !disabled {
                let callback = self.callback.clone();
                let focused = focus.clone();
                let text = theme.colors.text;
                item = item
                    .cursor_pointer()
                    .when(!selected, |item| {
                        item.hover(move |style| style.text_color(text))
                    })
                    .on_click(move |_, window, cx| {
                        focused.focus(window, cx);
                        if !selected && let Some(callback) = &callback {
                            callback(&segment.id, window, cx);
                        }
                        cx.stop_propagation();
                    });
            }
            container = container.child(Semantic::new(item).disabled(disabled));
        }
        container.style().refine(&self.style);
        Semantic::new(container).disabled(self.disabled)
    }
}
