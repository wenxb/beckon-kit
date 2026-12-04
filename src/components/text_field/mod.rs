use std::{
    cell::RefCell,
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, MouseDownEvent, Pixels, Point,
    SharedString, StyleRefinement, Task, TextAlign, Window, px,
};

use crate::text::TextBuffer;

mod display;
mod extension;
mod geometry;
mod input;
mod keyboard;
mod layout;
mod render;

pub use display::{TextProjection, TextProjectionSegment, split_runs_for_selection};
pub use extension::{TextFieldExtension, TextFieldRenderCtx};
pub use geometry::{FieldGeometry, LayoutLine, VisualRowSlice};

pub(super) const CARET_BLINK_MS: u128 = 530;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextFieldEvent {
    Changed {
        value: SharedString,
        composing: bool,
    },
    Submitted(SharedString),
}

/// Outline is bordered; Filled uses a subtle tinted box; Plain keeps editing without chrome.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TextFieldVariant {
    #[default]
    Outline,
    Filled,
    Plain,
}

/// Unified text editor with native IME, grapheme editing, wrapping, bounded undo, blinking caret,
/// web-style selection contrast, and optional rich-projection extensions.
pub struct TextField {
    id: SharedString,
    label: SharedString,
    placeholder: SharedString,
    focus: FocusHandle,
    buffer: TextBuffer,
    disabled: bool,
    read_only: bool,
    invalid: Option<SharedString>,
    geometry: Option<FieldGeometry>,
    scroll_x: Pixels,
    scroll_y: Pixels,
    preferred_x: Option<Pixels>,
    reveal_caret: bool,
    dragging: bool,
    drag_origin: Option<Point<Pixels>>,
    masked: bool,
    variant: TextFieldVariant,
    text_align: TextAlign,
    caret_width: f32,
    style: StyleRefinement,
    extension: Option<Rc<RefCell<Box<dyn TextFieldExtension>>>>,
    projection_cache: Option<extension::CachedProjection>,
    display_cache: Option<(u64, bool, display::DisplayText)>,
    shape_cache: Rc<RefCell<Option<layout::CachedShape>>>,
    blink_origin: Instant,
    blink_task: Option<Task<()>>,
    blink_only_render: bool,
    last_project_at: Option<Instant>,
    was_focused: bool,
    last_ime_rect: Option<(i32, i32, i32)>,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextField {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let now = cx.background_executor().now();
        Self {
            id: id.into(),
            label: label.into(),
            placeholder: SharedString::default(),
            focus: cx.focus_handle().tab_stop(true),
            buffer: TextBuffer::default(),
            disabled: false,
            read_only: false,
            invalid: None,
            geometry: None,
            scroll_x: px(0.0),
            scroll_y: px(0.0),
            preferred_x: None,
            reveal_caret: true,
            dragging: false,
            drag_origin: None,
            masked: false,
            variant: TextFieldVariant::default(),
            text_align: TextAlign::Left,
            caret_width: 1.0,
            style: StyleRefinement::default(),
            extension: None,
            projection_cache: None,
            display_cache: None,
            shape_cache: Rc::new(RefCell::new(None)),
            blink_origin: now,
            blink_task: None,
            blink_only_render: false,
            last_project_at: None,
            was_focused: false,
            last_ime_rect: None,
        }
    }

    pub(super) fn invalidate_projection_cache(&mut self) {
        self.projection_cache = None;
        self.blink_only_render = false;
    }

    /// Visual overrides use the same GPUI style vocabulary as stateless controls.
    pub fn set_style(&mut self, style: StyleRefinement, cx: &mut Context<Self>) {
        if self.style != style {
            self.style = style;
            self.blink_only_render = false;
            cx.notify();
        }
    }

    pub fn set_variant(&mut self, variant: TextFieldVariant, cx: &mut Context<Self>) {
        if self.variant != variant {
            self.variant = variant;
            self.blink_only_render = false;
            cx.notify();
        }
    }

    pub fn set_text_align(&mut self, align: TextAlign, cx: &mut Context<Self>) {
        if self.text_align != align {
            self.text_align = align;
            self.blink_only_render = false;
            cx.notify();
        }
    }

    pub fn set_caret_width(&mut self, width: f32, cx: &mut Context<Self>) {
        let w = width.clamp(1.0, 3.0);
        if (self.caret_width - w).abs() > f32::EPSILON {
            self.caret_width = w;
            self.blink_only_render = false;
            cx.notify();
        }
    }

    pub fn set_preserve_tabs(&mut self, preserve: bool) {
        self.buffer.set_preserve_tabs(preserve);
    }

    /// Attaches or replaces a custom projection/painting/input extension on this field.
    pub fn set_extension(
        &mut self,
        extension: Option<Box<dyn TextFieldExtension>>,
        cx: &mut Context<Self>,
    ) {
        if self.extension.is_none() && extension.is_none() {
            return;
        }
        self.extension = extension.map(|ext| Rc::new(RefCell::new(ext)));
        self.invalidate_projection_cache();
        self.last_project_at = None;
        cx.notify();
    }

    /// Mutates the attached extension of concrete type `T` in place; notifies when `f` returns `true`.
    pub fn update_extension<T: TextFieldExtension>(
        &mut self,
        f: impl FnOnce(&mut T) -> bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ext_rc) = self.extension.clone() else {
            return false;
        };
        let mut ext = ext_rc.borrow_mut();
        let Some(typed) = ext.as_any_mut().downcast_mut::<T>() else {
            return false;
        };
        let changed = f(typed);
        drop(ext);
        if changed {
            self.invalidate_projection_cache();
            cx.notify();
        }
        true
    }

    /// Multiline wraps and sizes to content; explicit height/max-height bounds its viewport.
    /// Enter inserts a newline; Ctrl/Cmd+Enter submits.
    pub fn set_multiline(&mut self, multiline: bool, cx: &mut Context<Self>) {
        if self.buffer.multiline() != multiline {
            self.buffer.set_multiline(multiline);
            if !multiline {
                self.placeholder = crate::text::single_line(&self.placeholder).into();
            }
            self.geometry = None;
            self.shape_cache.borrow_mut().take();
            self.invalidate_projection_cache();
            self.scroll_x = px(0.0);
            self.scroll_y = px(0.0);
            self.preferred_x = None;
            self.reveal_caret = true;
            cx.notify();
        }
    }

    pub fn is_multiline(&self) -> bool {
        self.buffer.multiline()
    }

    /// Password mode masks painting and accessibility, and disables clipboard export.
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        if self.masked != masked {
            self.masked = masked;
            self.invalidate_projection_cache();
            cx.notify();
        }
    }

    pub fn set_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        let label = label.into();
        if self.label != label {
            self.label = label;
            self.blink_only_render = false;
            cx.notify();
        }
    }

    pub fn value(&self) -> &str {
        self.buffer.text()
    }
    pub fn is_composing(&self) -> bool {
        self.buffer.composing()
    }
    pub fn selection_bytes(&self) -> Range<usize> {
        self.buffer.selection()
    }
    pub fn head_byte(&self) -> usize {
        self.buffer.head()
    }
    pub fn anchor_byte(&self) -> usize {
        self.buffer.anchor()
    }
    pub fn marked_bytes(&self) -> Option<Range<usize>> {
        self.buffer.marked()
    }
    pub fn selected_range_utf16(&self) -> Range<usize> {
        self.buffer.selection_utf16()
    }
    pub fn geometry(&self) -> Option<&FieldGeometry> {
        self.geometry.as_ref()
    }

    pub fn selected_text(&self) -> Option<String> {
        let sel = self.buffer.selection();
        (!sel.is_empty()).then(|| self.buffer.text()[sel].to_owned())
    }

    pub fn set_selection_bytes(&mut self, anchor: usize, head: usize, cx: &mut Context<Self>) {
        let prev = (self.buffer.anchor(), self.buffer.head());
        self.buffer.select(anchor, head);
        if (self.buffer.anchor(), self.buffer.head()) == prev {
            return;
        }
        self.preferred_x = None;
        self.reveal_caret = true;
        self.reset_caret_blink(cx);
        cx.notify();
    }

    pub fn set_selection_utf16(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let prev = (self.buffer.anchor(), self.buffer.head());
        self.buffer.select_utf16(range);
        if (self.buffer.anchor(), self.buffer.head()) == prev {
            return;
        }
        self.preferred_x = None;
        self.reveal_caret = true;
        self.reset_caret_blink(cx);
        cx.notify();
    }

    /// Replaces a UTF-8 byte slice directly (for structural extension edits such as list wrapping).
    pub fn replace_bytes(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        record_undo: bool,
        emit_changed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.disabled || self.read_only {
            return false;
        }
        let changed = self.buffer.replace_bytes(range, replacement, record_undo);
        if changed {
            self.preferred_x = None;
            self.reveal_caret = true;
            self.reset_caret_blink(cx);
            self.invalidate_projection_cache();
            if emit_changed {
                cx.emit(TextFieldEvent::Changed {
                    value: self.buffer.text().to_owned().into(),
                    composing: self.buffer.composing(),
                });
            }
            cx.notify();
        }
        changed
    }

    pub fn cut_selection(&mut self, cx: &mut Context<Self>) -> Option<String> {
        if self.disabled || self.read_only {
            return None;
        }
        let sel = self.buffer.selection();
        if sel.is_empty() {
            return None;
        }
        let text = self.buffer.text()[sel].to_owned();
        if self.buffer.replace(None, "") {
            self.changed(cx);
        }
        Some(text)
    }

    pub fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if self.disabled || self.read_only {
            return false;
        }
        if self.buffer.replace(None, text) {
            self.changed(cx);
            true
        } else {
            false
        }
    }

    /// Programmatic replacement clears history and does not emit an input event.
    pub fn set_value(&mut self, value: impl AsRef<str>, cx: &mut Context<Self>) {
        let was_anchor = self.buffer.anchor();
        let was_head = self.buffer.head();
        let was_marked = self.buffer.marked();
        let text_changed = self.buffer.set_text(value.as_ref());
        let state_changed = text_changed
            || self.buffer.anchor() != was_anchor
            || self.buffer.head() != was_head
            || self.buffer.marked() != was_marked
            || self.scroll_x != px(0.0)
            || self.scroll_y != px(0.0)
            || self.dragging;
        if !state_changed {
            return;
        }
        self.scroll_x = px(0.0);
        self.scroll_y = px(0.0);
        self.preferred_x = None;
        self.reveal_caret = true;
        self.dragging = false;
        self.drag_origin = None;
        self.reset_caret_blink(cx);
        if text_changed {
            self.invalidate_projection_cache();
            self.notify_extension_text_changed(cx);
        }
        cx.notify();
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        let placeholder = if self.buffer.multiline() {
            placeholder
        } else {
            crate::text::single_line(&placeholder).into()
        };
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            self.blink_only_render = false;
            cx.notify();
        }
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled == disabled {
            return;
        }
        self.disabled = disabled;
        self.blink_only_render = false;
        if disabled {
            self.dragging = false;
            self.drag_origin = None;
            self.blink_task = None;
            self.buffer.unmark();
        }
        cx.notify();
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.read_only == read_only {
            return;
        }
        self.read_only = read_only;
        self.blink_only_render = false;
        if read_only {
            self.buffer.unmark();
        }
        cx.notify();
    }

    pub fn set_invalid(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        if self.invalid != message {
            self.invalid = message;
            self.blink_only_render = false;
            cx.notify();
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        if !self.disabled {
            self.focus.focus(window, cx);
            window.invalidate_character_coordinates();
        }
    }

    pub fn focus_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let len = self.buffer.text().len();
        self.buffer.select(len, len);
        self.preferred_x = None;
        self.reveal_caret = true;
        self.last_ime_rect = None;
        self.reset_caret_blink(cx);
        self.focus.focus(window, cx);
        window.invalidate_character_coordinates();
        cx.notify();
    }

    /// Arms drag-selection immediately after an external preview `MouseDown` mounts this field
    /// (with a 3px deadzone against click jitter).
    pub fn begin_external_drag(&mut self, origin: Point<Pixels>, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        self.dragging = true;
        self.drag_origin = Some(origin);
        self.reset_caret_blink(cx);
        cx.notify();
    }

    pub fn begin_mouse_selection(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        self.focus.focus(window, cx);
        self.dragging = true;
        self.drag_origin = None;
        self.select_at(event.position, event.modifiers.shift, event.click_count, cx);
        window.invalidate_character_coordinates();
    }

    pub(super) fn continue_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(origin) = self.drag_origin {
            let dx = f32::from(position.x - origin.x);
            let dy = f32::from(position.y - origin.y);
            if dx * dx + dy * dy < 9.0 {
                return;
            }
            self.drag_origin = None;
        }
        self.select_at(position, true, 1, cx);
    }

    pub(super) fn reset_caret_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_origin = cx.background_executor().now();
        self.blink_task = None;
        self.blink_only_render = false;
    }

    /// Computes whether the caret should be visible this frame and schedules the next 530ms flip.
    pub(super) fn sync_caret_blink(
        &mut self,
        focused: bool,
        selection_empty: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = cx.background_executor().now();
        if focused && !self.was_focused {
            self.blink_origin = now;
            self.blink_task = None;
        }
        self.was_focused = focused;

        let should_blink = focused && selection_empty && !self.disabled && !cx.reduce_motion();
        if !should_blink {
            self.blink_task = None;
            return true;
        }
        let elapsed_ms = now.saturating_duration_since(self.blink_origin).as_millis();
        let visible = (elapsed_ms / CARET_BLINK_MS).is_multiple_of(2);
        if self.blink_task.is_none() {
            let wait_ms = (CARET_BLINK_MS - (elapsed_ms % CARET_BLINK_MS)).max(1) as u64;
            self.blink_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(wait_ms))
                    .await;
                let _ = this.update(cx, |field, cx| {
                    field.blink_task = None;
                    field.blink_only_render = true;
                    cx.notify();
                });
            }));
        }
        visible
    }

    fn notify_extension_text_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(ext_rc) = self.extension.clone()
            && let Ok(mut ext) = ext_rc.try_borrow_mut()
        {
            ext.on_text_changed(self, cx);
        }
    }

    pub(super) fn changed(&mut self, cx: &mut Context<Self>) {
        self.preferred_x = None;
        self.reveal_caret = true;
        self.reset_caret_blink(cx);
        self.invalidate_projection_cache();
        self.notify_extension_text_changed(cx);
        cx.emit(TextFieldEvent::Changed {
            value: self.buffer.text().to_owned().into(),
            composing: self.buffer.composing(),
        });
        cx.notify();
    }

    fn select_at(
        &mut self,
        position: Point<Pixels>,
        extend: bool,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(geometry) = &self.geometry else {
            return;
        };
        let index = self.buffer.snap_grapheme(geometry.index_at(position));
        let prev = (self.buffer.anchor(), self.buffer.head());
        if count >= 3 {
            self.buffer.select_all();
        } else if count == 2 {
            self.buffer.select_word(index);
        } else {
            self.buffer.move_to(index, extend);
        }
        if extend && (self.buffer.anchor(), self.buffer.head()) == prev {
            return;
        }
        self.preferred_x = None;
        self.reveal_caret = true;
        self.reset_caret_blink(cx);
        cx.notify();
    }
}
