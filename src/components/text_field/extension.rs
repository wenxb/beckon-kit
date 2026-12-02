use std::{any::Any, ops::Range};

use gpui::{
    App, Bounds, Context, CursorStyle, Font, Hsla, KeyDownEvent, MouseDownEvent, Pixels, Point,
    Window,
};

use super::{FieldGeometry, TextField, TextProjection};

/// Snapshot passed to [`TextFieldExtension::project`] during rendering.
pub struct TextFieldRenderCtx<'a> {
    pub text: &'a str,
    pub selection: Range<usize>,
    pub marked: Option<Range<usize>>,
    pub focused: bool,
    pub base_font: Font,
    pub base_color: Hsla,
    pub font_size: Pixels,
    pub line_height: Pixels,
}

/// Optional domain-agnostic extension point for rich display projections, custom underlay/overlay
/// painting (e.g. inline pills or checkboxes), and structural key/mouse interception on [`TextField`].
pub trait TextFieldExtension: Any + 'static {
    fn as_any_mut(&mut self) -> &mut dyn Any;

    /// Optionally replaces the displayed text and styled runs for this render pass.
    fn project(
        &mut self,
        _ctx: &TextFieldRenderCtx<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<TextProjection> {
        None
    }

    /// Paints behind selection quads and shaped text runs.
    fn paint_underlay(
        &mut self,
        _geometry: &FieldGeometry,
        _bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    /// Paints above shaped text runs and below the caret.
    fn paint_overlay(
        &mut self,
        _geometry: &FieldGeometry,
        _bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    /// Intercepts key-down events before default `TextField` handling; return `true` when handled.
    fn on_key_down(
        &mut self,
        _event: &KeyDownEvent,
        _field: &mut TextField,
        _window: &mut Window,
        _cx: &mut Context<TextField>,
    ) -> bool {
        false
    }

    /// Intercepts left mouse-down events before caret placement; return `true` when handled.
    fn on_mouse_down(
        &mut self,
        _event: &MouseDownEvent,
        _geometry: &FieldGeometry,
        _field: &mut TextField,
        _window: &mut Window,
        _cx: &mut Context<TextField>,
    ) -> bool {
        false
    }

    /// Receives pointer moves while not dragging (e.g. hover feedback for interactive overlays).
    fn on_mouse_move(
        &mut self,
        _position: Point<Pixels>,
        _geometry: &FieldGeometry,
        _field: &mut TextField,
        _cx: &mut Context<TextField>,
    ) {
    }

    /// Notified whenever user input/editing mutates the underlying buffer text.
    fn on_text_changed(&mut self, _field: &mut TextField, _cx: &mut Context<TextField>) {}

    /// Cursor style displayed over the field (defaults to I-beam).
    fn cursor_style(&self) -> CursorStyle {
        CursorStyle::IBeam
    }

    /// Optional custom copy-text transform (defaults to copying raw source bytes in `range`).
    fn on_copy_selection(&self, _text: &str, _range: Range<usize>) -> Option<String> {
        None
    }

    /// Optional cache key describing extension-private state that affects [`Self::project`].
    ///
    /// Return `Some(key)` to opt into `TextField`'s full projection cache: [`Self::project`] is
    /// skipped across repeated renders whenever `key`, text, selection, marked range, focus,
    /// typography, and theme are all unchanged. Return `None` (default) while animating or when
    /// extension state is unversioned; `TextField` still avoids re-projecting on idle caret blinks.
    fn projection_cache_key(&self) -> Option<u64> {
        None
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct ProjectionCacheKey {
    pub buffer_rev: u64,
    pub selection: Range<usize>,
    pub marked: Option<Range<usize>>,
    pub focused: bool,
    pub base_font: Font,
    pub base_color: Hsla,
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub theme_fingerprint: u64,
    pub reduce_motion: bool,
    pub ext_key: Option<u64>,
}

pub(super) struct CachedProjection {
    pub key: ProjectionCacheKey,
    pub projection: Option<TextProjection>,
    pub display: Option<super::display::DisplayText>,
}
