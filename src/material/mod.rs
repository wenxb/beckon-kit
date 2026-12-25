//! Frosted materials, not refractive or liquid glass.
//!
//! A backend must supply actual blurred pixels. Unsupported and inaccessible
//! surfaces are opaque; reducing alpha alone is never treated as blur support.

mod image;
mod scene;

pub use image::{BackdropImage, PreparationError, PreparedImage};
pub use scene::SceneBackdrop;

use gpui::{App, Bounds, Corners, Hsla, Pixels, Window};

use crate::theme::Theme;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ImageFit {
    #[default]
    Cover,
    Contain,
    Tile,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImagePlacement {
    pub fit: ImageFit,
    pub align: (f32, f32),
    pub scale: f32,
    pub opacity: f32,
}

impl Default for ImagePlacement {
    fn default() -> Self {
        Self {
            fit: ImageFit::Cover,
            align: (0.5, 0.5),
            scale: 1.0,
            opacity: 1.0,
        }
    }
}

impl ImagePlacement {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_fit(mut self, fit: ImageFit) -> Self {
        self.fit = fit;
        self
    }
    pub fn with_align(mut self, x: f32, y: f32) -> Self {
        self.align = (x, y);
        self
    }
    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// Return placement parameters clamped to safe finite ranges.
    pub fn clamped(self) -> Self {
        let clamp = |v: f32, lo: f32, hi: f32, fallback: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                fallback
            }
        };
        Self {
            fit: self.fit,
            align: (
                clamp(self.align.0, 0.0, 1.0, 0.5),
                clamp(self.align.1, 0.0, 1.0, 0.5),
            ),
            scale: clamp(self.scale, 0.5, 3.0, 1.0),
            opacity: clamp(self.opacity, 0.0, 1.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImagePrepOptions {
    pub blur_sigma: f32,
    pub saturation: f32,
    pub max_dimension: Option<u32>,
}

impl Default for ImagePrepOptions {
    fn default() -> Self {
        Self {
            blur_sigma: 0.0,
            saturation: 1.0,
            max_dimension: None,
        }
    }
}

impl ImagePrepOptions {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn blur_sigma(mut self, blur_sigma: f32) -> Self {
        self.blur_sigma = blur_sigma;
        self
    }
    pub fn saturation(mut self, saturation: f32) -> Self {
        self.saturation = saturation;
        self
    }
    pub fn max_dimension(mut self, max_dimension: Option<u32>) -> Self {
        self.max_dimension = max_dimension;
        self
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ImagePlane {
    /// Fit the image to this surface. Useful for an isolated material specimen.
    #[default]
    Local,
    /// Match an image drawn across the whole window viewport.
    Viewport,
    /// Match a captured or owned image occupying these window coordinates.
    Bounds(Bounds<Pixels>),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Material {
    #[default]
    Solid,
    Frosted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropKind {
    Unavailable,
    PreparedImage,
    /// Only backends that really sample the rendered scene may return this.
    Scene,
}

/// Renderer boundary. No preparation, convolution or readback belongs in paint.
pub trait Backdrop: 'static {
    fn kind(&self) -> BackdropKind;

    /// Return false if this region is not available; the surface will be opaque.
    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Result<bool>;
}

#[derive(Debug, Clone, Copy)]
pub struct MaterialPlan {
    pub fill: Hsla,
    pub border: Hsla,
    pub highlight: Hsla,
    pub uses_backdrop: bool,
}

impl Material {
    pub fn resolve(self, theme: &Theme, backdrop: BackdropKind) -> MaterialPlan {
        let uses_backdrop = self == Self::Frosted
            && backdrop != BackdropKind::Unavailable
            && theme.frosted.is_valid()
            && !theme.preferences.reduced_transparency
            && !theme.preferences.increased_contrast;
        let alpha = if uses_backdrop {
            theme.frosted.tint_opacity
        } else {
            1.0
        };
        MaterialPlan {
            fill: theme.colors.surface.alpha(alpha),
            border: if theme.preferences.increased_contrast {
                theme.colors.secondary
            } else {
                theme.colors.border
            },
            highlight: theme.colors.highlight,
            uses_backdrop,
        }
    }
}
