use bytemuck::{Pod, Zeroable};
use gpui::{BackdropBlur, Bounds, DevicePixels, ScaledPixels, Size, point, size};

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
pub(super) struct Params {
    pub viewport: [f32; 2],
    pub origin: [f32; 2],
    pub extent: [f32; 2],
    pub samples: [f32; 2],
    pub bounds: [f32; 4],
    pub clip: [f32; 4],
    pub corners: [f32; 4],
    pub effect: [f32; 4],
    pub feather: [f32; 4],
    pub mask_rect: [f32; 4],
}

pub(super) struct Geometry {
    pub params: Params,
    pub origin: [u32; 2],
    pub extent: [u32; 2],
    pub samples: [u32; 2],
    pub scissor: [u32; 4],
}

impl Geometry {
    pub fn new(
        blur: &BackdropBlur,
        viewport: Size<DevicePixels>,
        source_clip: Option<Bounds<ScaledPixels>>,
    ) -> Option<Self> {
        let sigma = blur.sigma.0;
        let feather = blur.feather.0;
        let bounds = blur.bounds;
        let values = [
            sigma,
            feather,
            blur.opacity,
            blur.saturation,
            bounds.origin.x.0,
            bounds.origin.y.0,
            bounds.size.width.0,
            bounds.size.height.0,
        ];
        if values.iter().any(|value| !value.is_finite())
            || sigma <= 0.0
            || !(0.0..=256.0).contains(&feather)
            || blur.opacity <= 0.0
            || !(0.0..=4.0).contains(&blur.saturation)
        {
            return None;
        }
        let viewport_bounds = Bounds::new(
            point(ScaledPixels(0.0), ScaledPixels(0.0)),
            size(
                ScaledPixels(viewport.width.0 as f32),
                ScaledPixels(viewport.height.0 as f32),
            ),
        );
        // Never capture source pixels outside the active rounded clip (e.g. client window CSD
        // drop shadows and outer keylines painted outside the window surface).
        let raw_source = match source_clip {
            Some(clip) => clip.intersect(&viewport_bounds),
            None => viewport_bounds,
        };
        let src_left = raw_source.left().0.ceil().max(0.0);
        let src_top = raw_source.top().0.ceil().max(0.0);
        let src_right = raw_source.right().0.floor().min(viewport.width.0 as f32);
        let src_bottom = raw_source.bottom().0.floor().min(viewport.height.0 as f32);
        if src_right <= src_left || src_bottom <= src_top {
            return None;
        }
        let source_bounds = Bounds::from_corners(
            point(ScaledPixels(src_left), ScaledPixels(src_top)),
            point(ScaledPixels(src_right), ScaledPixels(src_bottom)),
        );
        let feather_reach = if feather > 0.0 {
            (3.5 * feather).ceil()
        } else {
            0.0
        };
        let output_bounds = Bounds::new(
            point(
                bounds.origin.x - ScaledPixels(feather_reach),
                bounds.origin.y - ScaledPixels(feather_reach),
            ),
            size(
                bounds.size.width + ScaledPixels(feather_reach * 2.0),
                bounds.size.height + ScaledPixels(feather_reach * 2.0),
            ),
        );
        let visible = output_bounds
            .intersect(&blur.content_mask.bounds)
            .intersect(&source_bounds);
        if visible.is_empty() {
            return None;
        }
        let halo = (3.0 * sigma).ceil() + 1.0;
        let left = (visible.left().0 - halo).floor().max(src_left) as u32;
        let top = (visible.top().0 - halo).floor().max(src_top) as u32;
        let right = (visible.right().0 + halo).ceil().min(src_right) as u32;
        let bottom = (visible.bottom().0 + halo).ceil().min(src_bottom) as u32;
        if right <= left || bottom <= top {
            return None;
        }
        let extent = [right - left, bottom - top];
        // Keep the separable Gaussian bounded while prefiltering high-frequency content.
        let step = (sigma / 6.0).ceil().max(1.0);
        let samples = extent.map(|length| ((length as f32 / step).ceil() as u32).max(1));
        let x = visible.left().0.floor().max(src_left) as u32;
        let y = visible.top().0.floor().max(src_top) as u32;
        let scissor = [
            x,
            y,
            (visible.right().0.ceil().min(src_right) as u32).saturating_sub(x),
            (visible.bottom().0.ceil().min(src_bottom) as u32).saturating_sub(y),
        ];
        let corners = blur.corner_radii.clamp_radii_for_quad_size(bounds.size);
        Some(Self {
            params: Params {
                viewport: [viewport.width.0 as f32, viewport.height.0 as f32],
                origin: [left as f32, top as f32],
                extent: extent.map(|length| length as f32),
                samples: samples.map(|length| length as f32),
                bounds: [
                    bounds.left().0,
                    bounds.top().0,
                    bounds.size.width.0,
                    bounds.size.height.0,
                ],
                clip: [
                    visible.left().0,
                    visible.top().0,
                    visible.right().0,
                    visible.bottom().0,
                ],
                corners: [
                    corners.top_left.0,
                    corners.top_right.0,
                    corners.bottom_right.0,
                    corners.bottom_left.0,
                ],
                effect: [sigma, blur.opacity.clamp(0.0, 1.0), 0.0, blur.saturation],
                feather: [feather, 0.0, 0.0, 0.0],
                mask_rect: match blur.mask_tile {
                    Some(tile) => [
                        tile.bounds.origin.x.0 as f32,
                        tile.bounds.origin.y.0 as f32,
                        tile.bounds.size.width.0 as f32,
                        tile.bounds.size.height.0 as f32,
                    ],
                    None => [0.0, 0.0, 0.0, 0.0],
                },
            },
            origin: [left, top],
            extent,
            samples,
            scissor,
        })
    }
}
