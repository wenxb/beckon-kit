use gpui::{App, Bounds, Corners, Pixels, Window};

use super::{Backdrop, BackdropKind};

/// Real GPU scene sampling; the host does not provide a background image.
#[derive(Debug, Clone, Copy)]
pub struct SceneBackdrop {
    sigma: Pixels,
    saturation: f32,
}

impl SceneBackdrop {
    /// Logical-pixel Gaussian sigma. Invalid values are rejected by the renderer
    /// and produce the surface's opaque fallback, never fake translucency.
    pub fn new(sigma: Pixels) -> Self {
        Self {
            sigma,
            saturation: 1.0,
        }
    }

    /// Chroma saturation multiplier in `[0, 4]` (`1.8` matches CSS `saturate(180%)`).
    pub fn with_saturation(mut self, saturation: f32) -> Self {
        self.saturation = saturation;
        self
    }

    pub fn sigma(&self) -> Pixels {
        self.sigma
    }

    pub fn saturation(&self) -> f32 {
        self.saturation
    }
}

impl Backdrop for SceneBackdrop {
    fn kind(&self) -> BackdropKind {
        BackdropKind::Scene
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        window: &mut Window,
        _: &mut App,
    ) -> gpui::Result<bool> {
        Ok(
            window.paint_backdrop_blur_with_saturation(
                bounds,
                corners,
                self.sigma,
                self.saturation,
            ),
        )
    }
}
