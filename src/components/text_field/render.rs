use std::{ops::Range, time::Duration};

use gpui::{
    Bounds, BoxShadow, ContentMask, Context, CursorStyle, DispatchPhase, ElementId,
    ElementInputHandler, Font, Hsla, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    Render, Role, TextRun, UnderlineStyle, Window, div, fill, point, prelude::*, px, size,
};

use super::{
    TextField, TextFieldRenderCtx, TextFieldVariant,
    display::{DisplayText, split_runs_for_selection},
    extension::{CachedProjection, ProjectionCacheKey},
    layout::{FieldCanvas, FieldLayout},
};
use crate::{
    element::Semantic,
    theme::{Theme, control_transition},
};
use gpui::Refineable;

fn blend_hsla(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.001 {
        return a;
    }
    if t >= 0.999 {
        return b;
    }
    let ra = a.to_rgb();
    let rb = b.to_rgb();
    gpui::Rgba {
        r: ra.r + (rb.r - ra.r) * t,
        g: ra.g + (rb.g - ra.g) * t,
        b: ra.b + (rb.b - ra.b) * t,
        a: ra.a + (rb.a - ra.a) * t,
    }
    .into()
}

impl TextField {
    fn default_display_and_runs(
        &mut self,
        buffer_rev: u64,
        marked_bytes: &Option<Range<usize>>,
        font: &Font,
        ink: Hsla,
        focus_color: Hsla,
    ) -> (DisplayText, Vec<TextRun>) {
        let display = match &self.display_cache {
            Some((rev, masked, cached)) if *rev == buffer_rev && *masked == self.masked => {
                cached.clone()
            }
            _ => {
                let fresh = DisplayText::new(self.buffer.text(), self.masked);
                self.display_cache = Some((buffer_rev, self.masked, fresh.clone()));
                fresh
            }
        };
        let marked = marked_bytes.clone().map(|range| display.range(range));
        let mut runs = Vec::new();
        if let Some(marked) = marked {
            for (range, underline) in [
                (0..marked.start, false),
                (marked.clone(), true),
                (marked.end..display.text.len(), false),
            ] {
                if range.is_empty() {
                    continue;
                }
                runs.push(TextRun {
                    len: range.len(),
                    font: font.clone(),
                    color: ink,
                    underline: underline.then_some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(focus_color),
                        wavy: false,
                    }),
                    ..Default::default()
                });
            }
        } else {
            runs.push(TextRun {
                len: display.text.len(),
                font: font.clone(),
                color: ink,
                ..Default::default()
            });
        }
        (display, runs)
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let blink_only = std::mem::take(&mut self.blink_only_render);
        let theme = Theme::current(cx);
        let enabled = !self.disabled;
        let is_focused = enabled && self.focus.is_focused(window);
        if !is_focused {
            self.last_ime_rect = None;
        }
        let mut text_style = window.text_style().clone();
        let multiline = self.buffer.multiline();
        // Root / ThemeScope already seed window.text_style(); re-applying theme.text_style() here
        // would overwrite ancestor .font_family(), .text_size(), and .text_color() overrides.
        text_style.refine(&self.style.text);
        let ink = if enabled {
            text_style.color
        } else {
            theme.colors.disabled
        };
        let focus = self.focus.clone();
        let entity = cx.entity();
        let paint_entity = entity.clone();
        let label = self.label.clone();
        let placeholder = self.placeholder.clone();
        let selection = self.buffer.selection();
        let head = self.buffer.head();
        let caret_visible = self.sync_caret_blink(is_focused, selection.is_empty(), cx);
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = text_style
            .line_height
            .to_pixels(font_size.into(), window.rem_size());
        let font = text_style.font();
        let text_align = self.text_align;

        let buffer_rev = self.buffer.rev();
        let marked_bytes = self.buffer.marked();
        let (display, mut runs) = if let Some(ext_rc) = self.extension.clone()
            && !self.masked
        {
            let ext_key = ext_rc.borrow().projection_cache_key();
            let cache_key = ProjectionCacheKey {
                buffer_rev,
                selection: selection.clone(),
                marked: marked_bytes.clone(),
                focused: is_focused,
                base_font: font.clone(),
                base_color: ink,
                font_size,
                line_height,
                theme_fingerprint: theme.fingerprint(),
                reduce_motion: cx.reduce_motion(),
                ext_key,
            };
            let now = cx.background_executor().now();
            let allow_unversioned_blink_hit = blink_only
                && self.last_project_at.is_some_and(|t| {
                    now.saturating_duration_since(t) >= Duration::from_millis(100)
                });
            let can_reuse = (ext_key.is_some() || allow_unversioned_blink_hit)
                && self
                    .projection_cache
                    .as_ref()
                    .is_some_and(|cached| cached.key == cache_key);
            if !can_reuse {
                let ctx = TextFieldRenderCtx {
                    text: self.buffer.text(),
                    selection: selection.clone(),
                    marked: marked_bytes.clone(),
                    focused: is_focused,
                    base_font: font.clone(),
                    base_color: ink,
                    font_size,
                    line_height,
                };
                let projection = ext_rc.borrow_mut().project(&ctx, window, cx);
                let display = projection.as_ref().map(DisplayText::from_projection);
                self.last_project_at = Some(now);
                self.projection_cache = Some(CachedProjection {
                    key: cache_key,
                    projection,
                    display,
                });
            }
            if let Some(cached) = &self.projection_cache
                && let (Some(proj), Some(disp)) = (&cached.projection, &cached.display)
            {
                (disp.clone(), proj.runs.clone())
            } else {
                self.default_display_and_runs(
                    buffer_rev,
                    &marked_bytes,
                    &font,
                    ink,
                    theme.colors.focus,
                )
            }
        } else {
            self.default_display_and_runs(buffer_rev, &marked_bytes, &font, ink, theme.colors.focus)
        };

        let text = display.text.clone();
        let empty = text.is_empty();
        let selection_bg = theme.colors.text_selection_bg;
        let selection_fg = theme.colors.text_selection_fg;
        if is_focused && !selection.is_empty() {
            let disp_sel = display.range(selection.clone());
            runs = split_runs_for_selection(runs, disp_sel, selection_fg);
        }

        let paint_focus = focus.clone();
        let placeholder_color = theme.colors.secondary;
        let focus_t = if self.variant == TextFieldVariant::Plain {
            0.0
        } else {
            control_transition(
                (ElementId::from(self.id.clone()), "tf-focus"),
                if is_focused { 1.0_f32 } else { 0.0_f32 },
                false,
                window,
                cx,
            )
        };
        let rest_border = if self.invalid.is_some() {
            theme.colors.danger
        } else if self.variant == TextFieldVariant::Filled {
            theme.colors.border.opacity(0.65)
        } else {
            theme.colors.border
        };
        let active_border = if self.invalid.is_some() {
            theme.colors.danger
        } else {
            theme.colors.focus
        };
        let border_col = blend_hsla(rest_border, active_border, focus_t);

        let cursor_style = self
            .extension
            .as_ref()
            .and_then(|ext| ext.try_borrow().ok().map(|e| e.cursor_style()))
            .unwrap_or(CursorStyle::IBeam);

        let mut element = div()
            .id(self.id.clone())
            .role(if self.masked {
                Role::PasswordInput
            } else {
                Role::TextInput
            })
            .aria_label(label)
            .aria_value(text.clone())
            .aria_placeholder(placeholder.clone())
            .debug_selector(|| self.id.to_string())
            .key_context(if multiline {
                "BeckonKitTextArea"
            } else {
                "BeckonKitTextField"
            })
            .flex()
            .items_center()
            .w_full()
            .min_w(px(16.0))
            .h(px(theme.metrics.control_height).max(line_height + px(10.0)))
            .px(px(10.0))
            .rounded(px(theme.metrics.control_radius))
            .bg(if self.variant == TextFieldVariant::Filled {
                theme.colors.elevated
            } else {
                theme.colors.surface
            })
            .border(px(1.0))
            .border_color(border_col);

        if focus_t > 0.01 && self.variant != TextFieldVariant::Plain {
            element = element.shadow(vec![
                BoxShadow::new(px(0.0), px(0.0), active_border.opacity(0.18 * focus_t))
                    .spread_radius(px(2.0)),
            ]);
        }
        if self.variant == TextFieldVariant::Plain {
            element = element
                .h(line_height)
                .px(px(0.0))
                .border(px(0.0))
                .bg(gpui::transparent_black());
        }
        if multiline {
            element = element.h_auto().flex_col().justify_center();
            if self.variant != TextFieldVariant::Plain {
                element = element.py(px(6.0)).justify_start();
            }
        }
        element.style().refine(&self.style);
        if let Some(message) = &self.invalid {
            element = element.aria_description(message.clone());
        }
        if enabled {
            element = element
                .track_focus(&focus)
                .tab_index(0)
                .cursor(cursor_style)
                .on_key_down(cx.listener(Self::key_down))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |field, event: &gpui::MouseDownEvent, window, cx| {
                        if let Some(ext_rc) = field.extension.clone()
                            && let Some(geom) = field.geometry.clone()
                            && let Ok(mut ext) = ext_rc.try_borrow_mut()
                            && ext.on_mouse_down(event, &geom, field, window, cx)
                        {
                            field.invalidate_projection_cache();
                            cx.stop_propagation();
                            return;
                        }
                        field.begin_mouse_selection(event, window, cx);
                        cx.stop_propagation();
                    }),
                );
            if multiline {
                element = element.on_scroll(cx.listener(
                    |field, event: &gpui::ScrollEvent, _, cx| {
                        if let Some(geometry) = &field.geometry {
                            let delta = event.delta.pixel_delta(geometry.line_height);
                            let maximum =
                                (geometry.height() - geometry.bounds.size.height).max(px(0.0));
                            let next = (field.scroll_y - delta.y).clamp(px(0.0), maximum);
                            if next != field.scroll_y {
                                field.scroll_y = next;
                                field.reveal_caret = false;
                                field.blink_only_render = false;
                                cx.notify();
                                cx.stop_propagation();
                            }
                        }
                    },
                ));
            }
        }

        let paint_ext = self.extension.clone();
        let caret_width = px(self.caret_width);
        let is_plain = self.variant == TextFieldVariant::Plain;

        element = element.child(
            FieldCanvas::new(
                FieldLayout::new(
                    display,
                    placeholder.clone(),
                    runs,
                    TextRun {
                        len: placeholder.len(),
                        font,
                        color: placeholder_color,
                        ..Default::default()
                    },
                    font_size,
                    line_height,
                    text_align,
                    multiline,
                    self.shape_cache.clone(),
                ),
                move |bounds, mut geometry, placeholder, window, cx| {
                    let width = (bounds.size.width - px(2.0)).max(px(1.0));
                    let (geometry, scrolled, ime_moved) = entity.update(cx, |field, _| {
                        let cursor = geometry.position(head) - bounds.origin;
                        if field.reveal_caret {
                            if !multiline {
                                if cursor.x < field.scroll_x {
                                    field.scroll_x = cursor.x;
                                }
                                if cursor.x > field.scroll_x + width {
                                    field.scroll_x = cursor.x - width;
                                }
                            }
                            if cursor.y < field.scroll_y {
                                field.scroll_y = cursor.y;
                            }
                            if cursor.y + line_height > field.scroll_y + bounds.size.height {
                                field.scroll_y = cursor.y + line_height - bounds.size.height;
                            }
                        }
                        field.scroll_x = if multiline {
                            px(0.0)
                        } else {
                            field
                                .scroll_x
                                .clamp(px(0.0), (geometry.width() - width).max(px(0.0)))
                        };
                        field.scroll_y = field.scroll_y.clamp(
                            px(0.0),
                            (geometry.height() - bounds.size.height).max(px(0.0)),
                        );
                        let scrolled = field.scroll_x != px(0.0) || field.scroll_y != px(0.0);
                        geometry.origin -= point(field.scroll_x, field.scroll_y);
                        field.reveal_caret = false;
                        // Push updated caret/composition rect to platform IME only when it moves,
                        // avoiding spurious next-frame callbacks on idle caret blink repaints.
                        let ime_moved = if enabled && field.focus.is_focused(window) {
                            let anchor = marked_bytes.as_ref().map_or(head, |m| m.start);
                            let pos = geometry.position(anchor);
                            let x = pos.x.clamp(geometry.bounds.left(), geometry.bounds.right());
                            let y = pos.y.clamp(
                                geometry.bounds.top(),
                                (geometry.bounds.bottom() - geometry.line_height)
                                    .max(geometry.bounds.top()),
                            );
                            let key = (
                                f32::from(x).round() as i32,
                                f32::from(y).round() as i32,
                                f32::from(geometry.line_height).round() as i32,
                            );
                            if field.last_ime_rect != Some(key) {
                                field.last_ime_rect = Some(key);
                                true
                            } else {
                                false
                            }
                        } else {
                            field.last_ime_rect = None;
                            false
                        };
                        field.geometry = Some(geometry.clone());
                        (geometry, scrolled, ime_moved)
                    });
                    if ime_moved {
                        window.invalidate_character_coordinates();
                    }
                    (geometry, placeholder, scrolled)
                },
                move |bounds, (geometry, placeholder, scrolled), window, cx| {
                    if enabled {
                        window.handle_input(
                            &paint_focus,
                            ElementInputHandler::new(bounds, paint_entity.clone()),
                            cx,
                        );
                    }
                    let mask = (!is_plain || scrolled).then_some(ContentMask { bounds });
                    window.with_content_mask(mask, |window| {
                        let focused = enabled && paint_focus.is_focused(window);
                        if !empty && let Some(ext_rc) = &paint_ext {
                            ext_rc
                                .borrow_mut()
                                .paint_underlay(&geometry, bounds, window, cx);
                        }
                        if focused && !selection.is_empty() {
                            geometry.selection_bounds(selection.clone(), |sel_bounds| {
                                window.paint_quad(fill(sel_bounds, selection_bg));
                            });
                        }
                        if empty {
                            if let Some(placeholder) = placeholder {
                                for line in placeholder.lines.iter() {
                                    let _ = line.line.paint(
                                        bounds.origin + point(px(0.0), line.y),
                                        line_height,
                                        text_align,
                                        None,
                                        window,
                                        cx,
                                    );
                                }
                            }
                        } else {
                            for line in geometry.lines.iter() {
                                let top = geometry.origin.y + line.y;
                                if mask.is_some() {
                                    if top > bounds.bottom() {
                                        break;
                                    }
                                    let height = line.line.size(line_height).height;
                                    if top + height < bounds.top() {
                                        continue;
                                    }
                                }
                                let _ = line.line.paint(
                                    point(geometry.origin.x, top),
                                    line_height,
                                    text_align,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        }
                        if !empty && let Some(ext_rc) = &paint_ext {
                            ext_rc
                                .borrow_mut()
                                .paint_overlay(&geometry, bounds, window, cx);
                        }
                        if focused && selection.is_empty() && caret_visible {
                            let cursor = geometry.position(head) + point(px(0.0), px(2.0));
                            window.paint_quad(fill(
                                Bounds::new(
                                    cursor,
                                    size(caret_width, (line_height - px(4.0)).max(px(1.0))),
                                ),
                                ink,
                            ));
                        }
                    });
                    if !enabled {
                        return;
                    }
                    let move_entity = paint_entity.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        {
                            let field = move_entity.read(cx);
                            if !field.dragging && field.extension.is_none() {
                                return;
                            }
                        }
                        move_entity.update(cx, |field, cx| {
                            if field.dragging {
                                if event.pressed_button == Some(MouseButton::Left) {
                                    field.continue_drag(event.position, cx);
                                } else {
                                    field.dragging = false;
                                    field.drag_origin = None;
                                }
                            } else if let Some(ext_rc) = field.extension.clone()
                                && let Some(geom) = field.geometry.clone()
                                && let Ok(mut ext) = ext_rc.try_borrow_mut()
                            {
                                field.blink_only_render = false;
                                ext.on_mouse_move(event.position, &geom, field, cx);
                            }
                        });
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture
                            && event.button == MouseButton::Left
                            && paint_entity.read(cx).dragging
                        {
                            paint_entity.update(cx, |field, _| {
                                field.dragging = false;
                                field.drag_origin = None;
                            });
                        }
                    });
                },
            )
            .w_full()
            .min_h(line_height),
        );
        Semantic::new(element)
            .disabled(self.disabled)
            .read_only(self.read_only)
            .invalid(self.invalid.is_some())
            .multiline(multiline)
    }
}
