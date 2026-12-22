use std::{borrow::Cow, sync::Arc};

use super::Window;
use crate::{BackdropBlur, Bounds, Corners, Pixels, RenderImage, RenderImageParams};

impl Window {
    /// Whether this window has GPU support for real, in-scene backdrop blur.
    pub fn is_backdrop_blur_supported(&self) -> bool {
        self.platform_window.is_backdrop_blur_supported()
    }

    /// Filter previously painted scene content, keeping subsequently painted
    /// foreground sharp. `sigma` is a logical-pixel Gaussian standard deviation.
    /// Unsupported, invalid or clipped-out regions return false without painting.
    /// This must be called during paint, before the surface's tint and foreground.
    pub fn paint_backdrop_blur(
        &mut self,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        sigma: Pixels,
    ) -> bool {
        self.paint_backdrop_blur_with_saturation(bounds, corner_radii, sigma, 1.0)
    }

    /// Filter previously painted scene content with explicit chroma saturation
    /// (`1.0` leaves chroma unchanged; `1.8` matches CSS `saturate(180%)`).
    pub fn paint_backdrop_blur_with_saturation(
        &mut self,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        sigma: Pixels,
        saturation: f32,
    ) -> bool {
        self.paint_backdrop_blur_feathered(bounds, corner_radii, sigma, saturation, Pixels::ZERO)
    }

    /// Filter previously painted scene content with explicit chroma saturation and
    /// Gaussian SDF edge feathering (`feather` in logical pixels; `0px` keeps a sharp edge).
    pub fn paint_backdrop_blur_feathered(
        &mut self,
        bounds: Bounds<Pixels>,
        corner_radii: Corners<Pixels>,
        sigma: Pixels,
        saturation: f32,
        feather: Pixels,
    ) -> bool {
        self.invalidator.debug_assert_paint();
        let sigma_value = f32::from(sigma);
        let feather_value = f32::from(feather);
        if !self.is_backdrop_blur_supported()
            || !sigma_value.is_finite()
            || !(0.0..=64.0).contains(&sigma_value)
            || sigma_value == 0.0
            || !saturation.is_finite()
            || !(0.0..=4.0).contains(&saturation)
            || !feather_value.is_finite()
            || !(0.0..=64.0).contains(&feather_value)
        {
            return false;
        }
        let content_mask = self.snapped_content_mask();
        let scale = self.scale_factor();
        let bounds = self.cover_bounds(bounds);
        let feather_scaled = feather.scale(scale);
        let reach = if feather_scaled.0 > 0.0 {
            (3.5 * feather_scaled.0).ceil()
        } else {
            0.0
        };
        let reach_bounds = Bounds::new(
            crate::point(
                bounds.origin.x - crate::ScaledPixels(reach),
                bounds.origin.y - crate::ScaledPixels(reach),
            ),
            crate::size(
                bounds.size.width + crate::ScaledPixels(reach * 2.0),
                bounds.size.height + crate::ScaledPixels(reach * 2.0),
            ),
        );
        if reach_bounds.intersect(&content_mask.bounds).is_empty() || self.element_opacity() <= 0.0
        {
            return false;
        }
        self.next_frame.scene.insert_primitive(BackdropBlur {
            order: 0,
            bounds,
            content_mask,
            corner_radii: corner_radii
                .scale(scale)
                .clamp_radii_for_quad_size(bounds.size),
            sigma: sigma.scale(scale),
            opacity: self.element_opacity(),
            saturation,
            feather: feather_scaled,
            mask_tile: None,
        });
        true
    }

    /// Filter previously painted scene content within `bounds`, modulated by the alpha channel of
    /// `mask` (uploaded to the sprite atlas at 1:1 device pixels aligned to `snap_bounds(bounds)`).
    /// Useful for non-rectangular frosted glass (e.g. annular sectors and radial menus) in a single
    /// blur pass with zero double-blurring.
    pub fn paint_backdrop_blur_masked(
        &mut self,
        bounds: Bounds<Pixels>,
        mask: Arc<RenderImage>,
        frame_index: usize,
        sigma: Pixels,
        saturation: f32,
    ) -> bool {
        self.invalidator.debug_assert_paint();
        let sigma_value = f32::from(sigma);
        if !self.is_backdrop_blur_supported()
            || !sigma_value.is_finite()
            || !(0.0..=64.0).contains(&sigma_value)
            || sigma_value == 0.0
            || !saturation.is_finite()
            || !(0.0..=4.0).contains(&saturation)
            || bounds.size.width <= Pixels::ZERO
            || bounds.size.height <= Pixels::ZERO
            || self.element_opacity() <= 0.0
        {
            return false;
        }
        let content_mask = self.snapped_content_mask();
        let scale = self.scale_factor();
        let snapped_bounds = self.snap_bounds(bounds);
        if snapped_bounds.intersect(&content_mask.bounds).is_empty() {
            return false;
        }
        let Some(bytes) = mask.as_bytes(frame_index) else {
            return false;
        };
        let params = RenderImageParams {
            image_id: mask.id,
            frame_index,
        };
        let Ok(Some(tile)) = self
            .sprite_atlas
            .get_or_insert_with(params.into(), &mut || {
                Ok(Some((mask.size(frame_index), Cow::Borrowed(bytes))))
            })
        else {
            return false;
        };
        self.next_frame.scene.insert_primitive(BackdropBlur {
            order: 0,
            bounds: snapped_bounds,
            content_mask,
            corner_radii: Corners::default(),
            sigma: sigma.scale(scale),
            opacity: self.element_opacity(),
            saturation,
            feather: crate::ScaledPixels(0.0),
            mask_tile: Some(tile),
        });
        true
    }

    /// Blur primitives from the completed frame, without rendering or reading images.
    #[cfg(any(test, feature = "test-support"))]
    pub fn painted_backdrop_blurs(&self) -> Vec<BackdropBlur> {
        self.rendered_frame.scene.test_painted_primitives().2
    }
}
