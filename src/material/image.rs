use gpui::{App, Bounds, ContentMask, Corners, Pixels, RenderImage, Window, point, px, size};
use image::{
    Frame, ImageFormat, ImageReader, Limits, Rgba, Rgba32FImage, RgbaImage,
    imageops::{self, FilterType},
};
use std::{fmt, io::Cursor, ops::Range, sync::Arc};

use super::{Backdrop, BackdropKind, ImageFit, ImagePlacement, ImagePlane, ImagePrepOptions};

const MAX_BLUR_SIGMA: f32 = 64.0;
const MAX_SATURATION: f32 = 2.5;
const MIN_TILE_EDGE_PX: f32 = 16.0;
const MAX_TILE_COUNT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparationError {
    EmptyImage,
    InvalidSigma,
    InvalidOptions,
    DecodeFailed,
}

impl fmt::Display for PreparationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyImage => "a backdrop image must not be empty",
            Self::InvalidSigma => "blur sigma must be finite and within [0, 64] image pixels",
            Self::InvalidOptions => {
                "image options require finite saturation in [0, 2.5] and non-zero max_dimension"
            }
            Self::DecodeFailed => "failed to decode PNG/JPEG/WebP image within 8192x8192 limit",
        })
    }
}
impl std::error::Error for PreparationError {}

fn validate_prep_options(opts: ImagePrepOptions) -> Result<(), PreparationError> {
    if !opts.blur_sigma.is_finite() || !(0.0..=MAX_BLUR_SIGMA).contains(&opts.blur_sigma) {
        return Err(PreparationError::InvalidSigma);
    }
    if !opts.saturation.is_finite()
        || !(0.0..=MAX_SATURATION).contains(&opts.saturation)
        || opts.max_dimension == Some(0)
    {
        return Err(PreparationError::InvalidOptions);
    }
    Ok(())
}

/// Immutable, transferable preparation. Run this on a worker before rendering.
pub struct PreparedImage {
    original: Arc<RenderImage>,
    blurred: Arc<RenderImage>,
    dimensions: (u32, u32),
    sigma: f32,
    saturation: f32,
}

impl PreparedImage {
    pub const MAX_DECODE_DIMENSION: u32 = 8192;

    pub fn new(source: RgbaImage, sigma: f32) -> Result<Self, PreparationError> {
        if source.width() == 0 || source.height() == 0 {
            return Err(PreparationError::EmptyImage);
        }
        if !sigma.is_finite() || sigma <= 0.0 || sigma > MAX_BLUR_SIGMA {
            return Err(PreparationError::InvalidSigma);
        }
        Self::prepare(source, ImagePrepOptions::new().blur_sigma(sigma))
    }

    /// Downsample (Lanczos3), adjust linear Rec.709 saturation, and blur on a worker.
    /// Shares one `RenderImage` when `blur_sigma == 0` and `saturation ≈ 1.0`.
    pub fn prepare(source: RgbaImage, opts: ImagePrepOptions) -> Result<Self, PreparationError> {
        if source.width() == 0 || source.height() == 0 {
            return Err(PreparationError::EmptyImage);
        }
        validate_prep_options(opts)?;
        let source = downsample_if_needed(source, opts.max_dimension);
        let dimensions = source.dimensions();
        let needs_blur = opts.blur_sigma > 0.0;
        let needs_sat = (opts.saturation - 1.0).abs() > 1e-4;
        if !needs_blur && !needs_sat {
            let shared = render_image(source);
            return Ok(Self {
                original: shared.clone(),
                blurred: shared,
                dimensions,
                sigma: 0.0,
                saturation: opts.saturation,
            });
        }
        let processed = if needs_blur {
            blur_and_saturate(&source, opts.blur_sigma, opts.saturation, needs_sat)
        } else {
            saturate_only(&source, opts.saturation)
        };
        Ok(Self {
            dimensions,
            sigma: opts.blur_sigma,
            saturation: opts.saturation,
            original: render_image(source),
            blurred: render_image(processed),
        })
    }

    /// Decode PNG/JPEG/WebP bytes within the 8192x8192 hard limit and prepare using `opts`.
    pub fn decode_bytes(bytes: &[u8], opts: ImagePrepOptions) -> Result<Self, PreparationError> {
        validate_prep_options(opts)?;
        let header = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|_| PreparationError::DecodeFailed)?;
        let format = header
            .format()
            .filter(|f| matches!(f, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP))
            .ok_or(PreparationError::DecodeFailed)?;
        let (w, h) = header
            .into_dimensions()
            .map_err(|_| PreparationError::DecodeFailed)?;
        if w == 0 || h == 0 {
            return Err(PreparationError::EmptyImage);
        }
        if w > Self::MAX_DECODE_DIMENSION || h > Self::MAX_DECODE_DIMENSION {
            return Err(PreparationError::DecodeFailed);
        }
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(Self::MAX_DECODE_DIMENSION);
        limits.max_image_height = Some(Self::MAX_DECODE_DIMENSION);
        limits.max_alloc = Some(512 * 1024 * 1024);
        reader.limits(limits);
        let decoded = reader
            .decode()
            .map_err(|_| PreparationError::DecodeFailed)?
            .into_rgba8();
        Self::prepare(decoded, opts)
    }

    pub fn original(&self) -> Arc<RenderImage> {
        self.original.clone()
    }
    pub fn blurred(&self) -> Arc<RenderImage> {
        self.blurred.clone()
    }
    pub fn sigma(&self) -> f32 {
        self.sigma
    }
    pub fn saturation(&self) -> f32 {
        self.saturation
    }
    pub fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }
    pub fn estimated_bytes(&self) -> usize {
        let single = (self.dimensions.0 as usize)
            .saturating_mul(self.dimensions.1 as usize)
            .saturating_mul(4);
        if Arc::ptr_eq(&self.original, &self.blurred) {
            single
        } else {
            single.saturating_mul(2)
        }
    }
}

fn downsample_if_needed(source: RgbaImage, max_dimension: Option<u32>) -> RgbaImage {
    let (w, h) = source.dimensions();
    let Some(max_dim) = max_dimension.filter(|&m| w.max(h) > m) else {
        return source;
    };
    let scale = f64::from(max_dim) / f64::from(w.max(h));
    let new_w = ((f64::from(w) * scale).round() as u32).clamp(1, max_dim);
    let new_h = ((f64::from(h) * scale).round() as u32).clamp(1, max_dim);
    imageops::resize(&source, new_w, new_h, FilterType::Lanczos3)
}

fn linear_rgb(pixel: &Rgba<u8>, saturation: f32, apply_sat: bool) -> (f32, f32, f32) {
    let (r, g, b) = (
        to_linear(f32::from(pixel[0]) / 255.0),
        to_linear(f32::from(pixel[1]) / 255.0),
        to_linear(f32::from(pixel[2]) / 255.0),
    );
    if !apply_sat {
        return (r, g, b);
    }
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    (
        (luma + (r - luma) * saturation).clamp(0.0, 1.0),
        (luma + (g - luma) * saturation).clamp(0.0, 1.0),
        (luma + (b - luma) * saturation).clamp(0.0, 1.0),
    )
}

fn saturate_only(source: &RgbaImage, saturation: f32) -> RgbaImage {
    RgbaImage::from_fn(source.width(), source.height(), |x, y| {
        let p = source.get_pixel(x, y);
        if p[3] == 0 {
            return Rgba([0, 0, 0, 0]);
        }
        let (r, g, b) = linear_rgb(p, saturation, true);
        Rgba([srgb_u8(r), srgb_u8(g), srgb_u8(b), p[3]])
    })
}

fn blur_and_saturate(source: &RgbaImage, sigma: f32, sat: f32, apply_sat: bool) -> RgbaImage {
    // Blur linear, premultiplied pixels so transparent edges cannot bleed black.
    let linear = Rgba32FImage::from_fn(source.width(), source.height(), |x, y| {
        let p = source.get_pixel(x, y);
        let alpha = f32::from(p[3]) / 255.0;
        let (r, g, b) = linear_rgb(p, sat, apply_sat);
        Rgba([r * alpha, g * alpha, b * alpha, alpha])
    });
    let blurred = imageops::blur(&linear, sigma);
    RgbaImage::from_fn(source.width(), source.height(), |x, y| {
        let p = blurred.get_pixel(x, y);
        let alpha = p[3].clamp(0.0, 1.0);
        if alpha <= f32::EPSILON {
            return Rgba([0, 0, 0, 0]);
        }
        Rgba([
            srgb_u8(p[0] / alpha),
            srgb_u8(p[1] / alpha),
            srgb_u8(p[2] / alpha),
            quantize(alpha),
        ])
    })
}

fn render_image(mut pixels: RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2); // GPUI RenderImage expects BGRA.
    }
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

fn to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb_u8(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let srgb = if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    quantize(srgb)
}
fn quantize(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[derive(Clone)]
pub struct BackdropImage {
    image: Arc<PreparedImage>,
    plane: ImagePlane,
    placement: ImagePlacement,
}

impl BackdropImage {
    pub fn new(image: Arc<PreparedImage>, plane: ImagePlane) -> Self {
        Self {
            image,
            plane,
            placement: ImagePlacement::default(),
        }
    }
    pub fn with_placement(mut self, placement: ImagePlacement) -> Self {
        self.placement = placement.clamped();
        self
    }
    pub fn placement(&self) -> ImagePlacement {
        self.placement
    }
    pub fn plane(&self) -> ImagePlane {
        self.plane
    }
    pub fn image(&self) -> &Arc<PreparedImage> {
        &self.image
    }

    pub fn paint_original(&self, bounds: Bounds<Pixels>, window: &mut Window) -> gpui::Result<()> {
        self.paint_original_rounded(bounds, Corners::default(), window)
    }

    pub fn paint_original_rounded(
        &self,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        window: &mut Window,
    ) -> gpui::Result<()> {
        self.paint_impl(bounds, corners, self.image.original(), false, window)
            .map(|_| ())
    }

    pub fn paint_blurred_rounded(
        &self,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        window: &mut Window,
    ) -> gpui::Result<()> {
        self.paint_impl(bounds, corners, self.image.blurred(), false, window)
            .map(|_| ())
    }

    fn paint_impl(
        &self,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        image: Arc<RenderImage>,
        require_full: bool,
        window: &mut Window,
    ) -> gpui::Result<bool> {
        let placement = self.placement.clamped();
        if !is_valid_non_empty(bounds)
            || placement.opacity <= 0.0
            || (require_full && placement.opacity < 0.999)
        {
            return Ok(false);
        }
        let opacity = (placement.opacity < 1.0).then_some(placement.opacity);
        window.with_element_opacity(opacity, |window| {
            if placement.fit == ImageFit::Tile {
                return self.paint_tiled(bounds, corners, image, placement, require_full, window);
            }
            let Some(img_bounds) = self.single_image_bounds(bounds, placement, window) else {
                return Ok(false);
            };
            let eps = px(0.01);
            let covers = !img_bounds.is_empty()
                && img_bounds.left() <= bounds.left() + eps
                && img_bounds.top() <= bounds.top() + eps
                && img_bounds.right() >= bounds.right() - eps
                && img_bounds.bottom() >= bounds.bottom() - eps;
            if require_full && !covers {
                return Ok(false);
            }
            let visible = bounds.intersect(&img_bounds);
            if visible.size.width <= Pixels::ZERO || visible.size.height <= Pixels::ZERO {
                return Ok(false);
            }
            let adjusted = if covers {
                corners
            } else {
                effective_corners(bounds, visible, corners)
            };
            window.paint_image(bounds, img_bounds, adjusted, image, 0, false)?;
            Ok(covers)
        })
    }

    fn plane_bounds(&self, bounds: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
        match self.plane {
            ImagePlane::Local => bounds,
            ImagePlane::Viewport => Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()),
            ImagePlane::Bounds(plane) => plane,
        }
    }

    fn single_image_bounds(
        &self,
        bounds: Bounds<Pixels>,
        placement: ImagePlacement,
        window: &Window,
    ) -> Option<Bounds<Pixels>> {
        let plane = self.plane_bounds(bounds, window);
        if !is_valid_non_empty(plane) {
            return None;
        }
        let (w, h) = self.image.dimensions();
        let (img_w, img_h) = (px(w as f32), px(h as f32));
        let factor = match placement.fit {
            ImageFit::Cover => (plane.size.width / img_w).max(plane.size.height / img_h),
            ImageFit::Contain => (plane.size.width / img_w).min(plane.size.height / img_h),
            ImageFit::Center => 1.0,
            ImageFit::Tile => return None,
        } * placement.scale;
        let image_size = size(img_w * factor, img_h * factor);
        let (ax, ay) = placement.align;
        Some(Bounds::new(
            point(
                plane.origin.x + (plane.size.width - image_size.width) * ax,
                plane.origin.y + (plane.size.height - image_size.height) * ay,
            ),
            image_size,
        ))
    }

    fn paint_tiled(
        &self,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        image: Arc<RenderImage>,
        placement: ImagePlacement,
        require_full: bool,
        window: &mut Window,
    ) -> gpui::Result<bool> {
        let plane = self.plane_bounds(bounds, window);
        if !is_valid_non_empty(plane) {
            return Ok(false);
        }
        let (w, h) = self.image.dimensions();
        let mut tile = (
            (w as f32 * placement.scale).max(MIN_TILE_EDGE_PX),
            (h as f32 * placement.scale).max(MIN_TILE_EDGE_PX),
        );
        let plane_contains = plane.left() <= bounds.left()
            && plane.top() <= bounds.top()
            && plane.right() >= bounds.right()
            && plane.bottom() >= bounds.bottom();
        let budget = if plane_contains { plane } else { bounds };

        for _ in 0..32 {
            let (_, _, ix, iy) = tile_ranges(plane, budget, tile, placement.align);
            let total = ix.len().saturating_mul(iy.len());
            if total <= MAX_TILE_COUNT {
                break;
            }
            let ratio = total as f32 / MAX_TILE_COUNT as f32;
            let factor = if ix.len() <= 1 || iy.len() <= 1 {
                ratio
            } else {
                ratio.sqrt()
            }
            .max(1.05);
            tile = (tile.0 * factor, tile.1 * factor);
        }

        let (ax, ay, ix_range, iy_range) = tile_ranges(plane, bounds, tile, placement.align);
        let total = ix_range.len().saturating_mul(iy_range.len());
        let fits_budget = total > 0 && total <= MAX_TILE_COUNT;
        if total == 0 || (require_full && !fits_budget) {
            return Ok(false);
        }

        let tile_size = size(px(tile.0), px(tile.1));
        let mut emitted = 0usize;
        window.with_content_mask(Some(ContentMask { bounds }), |window| -> gpui::Result<()> {
            for iy in iy_range {
                for ix in ix_range.clone() {
                    if emitted >= MAX_TILE_COUNT {
                        return Ok(());
                    }
                    let tile_bounds = Bounds::new(
                        point(px(ax + tile.0 * ix as f32), px(ay + tile.1 * iy as f32)),
                        tile_size,
                    );
                    let visible = bounds.intersect(&tile_bounds);
                    if visible.size.width <= Pixels::ZERO || visible.size.height <= Pixels::ZERO {
                        continue;
                    }
                    let adjusted = effective_corners(bounds, visible, corners);
                    window.paint_image(bounds, tile_bounds, adjusted, image.clone(), 0, false)?;
                    emitted += 1;
                }
            }
            Ok(())
        })?;
        Ok(emitted > 0 && fits_budget)
    }
}

impl Backdrop for BackdropImage {
    fn kind(&self) -> BackdropKind {
        BackdropKind::PreparedImage
    }

    fn paint(
        &self,
        bounds: Bounds<Pixels>,
        corners: Corners<Pixels>,
        window: &mut Window,
        _: &mut App,
    ) -> gpui::Result<bool> {
        self.paint_impl(bounds, corners, self.image.blurred(), true, window)
    }
}

fn tile_ranges(
    plane: Bounds<Pixels>,
    target: Bounds<Pixels>,
    (tw, th): (f32, f32),
    (ax, ay): (f32, f32),
) -> (f32, f32, Range<i32>, Range<i32>) {
    let anchor_x = f32::from(plane.origin.x) + (f32::from(plane.size.width) - tw) * ax;
    let anchor_y = f32::from(plane.origin.y) + (f32::from(plane.size.height) - th) * ay;
    let ix = ((f32::from(target.left()) - anchor_x) / tw).floor() as i32
        ..((f32::from(target.right()) - anchor_x) / tw).ceil() as i32;
    let iy = ((f32::from(target.top()) - anchor_y) / th).floor() as i32
        ..((f32::from(target.bottom()) - anchor_y) / th).ceil() as i32;
    (anchor_x, anchor_y, ix, iy)
}

fn is_valid_non_empty(bounds: Bounds<Pixels>) -> bool {
    let (ox, oy) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    ox.is_finite() && oy.is_finite() && w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0
}

fn effective_corners(
    bounds: Bounds<Pixels>,
    visible: Bounds<Pixels>,
    corners: Corners<Pixels>,
) -> Corners<Pixels> {
    let eps = px(0.5);
    let left = (visible.left() - bounds.left()).abs() <= eps;
    let right = (bounds.right() - visible.right()).abs() <= eps;
    let top = (visible.top() - bounds.top()).abs() <= eps;
    let bottom = (bounds.bottom() - visible.bottom()).abs() <= eps;
    let keep = |cond, r| if cond { r } else { Pixels::ZERO };
    Corners {
        top_left: keep(left && top, corners.top_left),
        top_right: keep(right && top, corners.top_right),
        bottom_right: keep(right && bottom, corners.bottom_right),
        bottom_left: keep(left && bottom, corners.bottom_left),
    }
}
