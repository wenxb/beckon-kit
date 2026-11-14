use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InheritedScope,
    InspectorElementId, IntoElement, LayoutId, Pixels, Window,
};
use std::sync::Arc;

use super::{Theme, push_theme_scope};

/// Transparent layout wrapper; siblings and other windows do not inherit it.
pub struct ThemeScope {
    theme: Arc<Theme>,
    scope: InheritedScope,
    child: AnyElement,
}

impl ThemeScope {
    pub fn new(theme: impl Into<Arc<Theme>>, child: impl IntoElement) -> Self {
        let theme = theme.into();
        let scope_theme = theme.clone();
        let scope = InheritedScope::new(theme.fingerprint(), move |cx| {
            push_theme_scope(scope_theme.clone(), cx)
        });
        Self {
            theme,
            scope,
            child: child.into_any_element(),
        }
    }

    fn enter<R>(
        &mut self,
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&mut AnyElement, &mut Window, &mut App) -> R,
    ) -> R {
        let text = self.theme.text_style();
        let child = &mut self.child;
        window.with_inherited_scope(self.scope.clone(), cx, |window, cx| {
            window.with_text_style(Some(text), |window| f(child, window, cx))
        })
    }
}

impl IntoElement for ThemeScope {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for ThemeScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
    ) -> (LayoutId, ()) {
        let layout = self.enter(window, cx, |child, window, cx| {
            child.request_layout(window, cx)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.enter(window, cx, |child, window, cx| child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.enter(window, cx, |child, window, cx| child.paint(window, cx));
    }
}
