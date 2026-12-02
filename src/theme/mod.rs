//! Tokens and subtree-scoped themes, independent of business preferences.

mod motion;
mod scope;
mod tokens;

pub(crate) use motion::control_transition;
pub use scope::ThemeScope;
pub use tokens::{Appearance, Colors, Density, FrostedMaterial, Metrics, Preferences, Typography};

use gpui::{App, Global, TextStyleRefinement, px, relative};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub appearance: Appearance,
    pub density: Density,
    pub colors: Colors,
    pub frosted: FrostedMaterial,
    pub metrics: Metrics,
    pub typography: Typography,
    pub preferences: Preferences,
}

impl Theme {
    pub fn new(appearance: Appearance) -> Self {
        Self {
            appearance,
            density: Density::default(),
            colors: Colors::for_appearance(appearance),
            frosted: FrostedMaterial::for_appearance(appearance),
            metrics: Metrics::for_density(Density::default()),
            typography: Typography::default(),
            preferences: Preferences::default(),
        }
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self.metrics = Metrics::for_density(density);
        self
    }

    pub fn preferences(mut self, preferences: Preferences) -> Self {
        self.preferences = preferences;
        self
    }

    pub(crate) fn text_style(&self) -> TextStyleRefinement {
        TextStyleRefinement {
            font_family: Some(self.typography.family.clone()),
            font_size: Some(px(self.typography.body).into()),
            line_height: Some(relative(self.typography.line_height)),
            color: Some(self.colors.text),
            ..Default::default()
        }
    }

    pub(crate) fn fingerprint(&self) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        fn hash_hsla(h: &mut DefaultHasher, c: gpui::Hsla) {
            c.h.to_bits().hash(h);
            c.s.to_bits().hash(h);
            c.l.to_bits().hash(h);
            c.a.to_bits().hash(h);
        }

        let mut h = DefaultHasher::new();
        match self.appearance {
            tokens::Appearance::Light => 0u8.hash(&mut h),
            tokens::Appearance::Dark => 1u8.hash(&mut h),
        }
        match self.density {
            tokens::Density::Compact => 0u8.hash(&mut h),
            tokens::Density::Comfortable => 1u8.hash(&mut h),
        }
        self.preferences.reduced_transparency.hash(&mut h);
        self.preferences.increased_contrast.hash(&mut h);
        f32::from(self.frosted.blur_sigma).to_bits().hash(&mut h);
        self.frosted.tint_opacity.to_bits().hash(&mut h);
        self.frosted.saturation.to_bits().hash(&mut h);

        let c = &self.colors;
        for color in [
            c.canvas,
            c.surface,
            c.elevated,
            c.text,
            c.secondary,
            c.disabled,
            c.border,
            c.window_border,
            c.hover,
            c.pressed,
            c.primary,
            c.on_primary,
            c.primary_hover,
            c.primary_pressed,
            c.info,
            c.on_info,
            c.info_hover,
            c.info_pressed,
            c.selection,
            c.text_selection_bg,
            c.text_selection_fg,
            c.danger,
            c.on_danger,
            c.success,
            c.on_success,
            c.warning,
            c.focus,
            c.shadow,
            c.highlight,
        ] {
            hash_hsla(&mut h, color);
        }

        let m = &self.metrics;
        for value in [
            m.unit,
            m.control_height,
            m.control_padding,
            m.control_radius,
            m.surface_radius,
            m.surface_padding,
            m.focus_width,
        ] {
            value.to_bits().hash(&mut h);
        }

        let family: &str = self.typography.family.as_ref();
        family.hash(&mut h);
        self.typography.body.to_bits().hash(&mut h);
        self.typography.caption.to_bits().hash(&mut h);
        self.typography.title.to_bits().hash(&mut h);
        self.typography.line_height.to_bits().hash(&mut h);
        self.typography.control_weight.0.to_bits().hash(&mut h);
        h.finish()
    }

    /// Snapshot the environment while drawing, never inside event callbacks.
    pub fn current(cx: &App) -> Arc<Self> {
        cx.try_global::<Environment>()
            .map(|environment| {
                environment
                    .scopes
                    .borrow()
                    .last()
                    .unwrap_or(&environment.default)
                    .clone()
            })
            .unwrap_or_else(|| Arc::new(Self::default()))
    }

    /// App-wide theme for windows without an explicit override; ignores subtree scopes.
    pub fn global(cx: &App) -> Arc<Self> {
        cx.try_global::<Environment>()
            .map(|environment| environment.default.clone())
            .unwrap_or_else(|| Arc::new(Self::default()))
    }

    /// Update all following windows and controls. Hosts own system appearance policy.
    pub fn install(self, cx: &mut App) {
        ensure_environment(cx);
        if *cx.global::<Environment>().default == self {
            return;
        }
        cx.global_mut::<Environment>().default = Arc::new(self);
        cx.refresh_windows();
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(Appearance::default())
    }
}

struct Environment {
    default: Arc<Theme>,
    scopes: Rc<RefCell<Vec<Arc<Theme>>>>,
}

impl Global for Environment {}

pub(crate) fn ensure_environment(cx: &mut App) {
    if !cx.has_global::<Environment>() {
        cx.set_global(Environment {
            default: Arc::new(Theme::default()),
            scopes: Rc::default(),
        });
    }
}

pub(super) fn push_theme_scope(theme: Arc<Theme>, cx: &mut App) -> gpui::InheritedScopeGuard {
    ensure_environment(cx);
    let scopes = cx.global::<Environment>().scopes.clone();
    scopes.borrow_mut().push(theme);
    gpui::InheritedScopeGuard::new(move || {
        scopes.borrow_mut().pop();
    })
}
