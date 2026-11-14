use std::sync::Arc;

use gpui::{Bounds, DevicePixels, Pixels, RenderImage, Size, Window};
use image::{Frame, RgbaImage};

/// Captures a logical-pixel `region` from `window`'s most recently rendered scene,
/// downsampling cleanly to `target_size` and converting to GPUI's BGRA [`RenderImage`] layout.
///
/// Intended strictly for discrete user actions (such as stashing or closing a floating pane);
/// never invoke inside `render` or `paint`.
pub fn capture_region_image(
    window: &mut Window,
    region: Bounds<Pixels>,
    target_size: Size<DevicePixels>,
) -> gpui::Result<Option<Arc<RenderImage>>> {
    if target_size.width.0 <= 0 || target_size.height.0 <= 0 {
        return Ok(None);
    }
    if region.size.width <= Pixels::ZERO
        || region.size.height <= Pixels::ZERO
        || !f32::from(region.origin.x).is_finite()
        || !f32::from(region.origin.y).is_finite()
        || !f32::from(region.size.width).is_finite()
        || !f32::from(region.size.height).is_finite()
    {
        return Ok(None);
    }
    let scale = window.scale_factor();
    if !scale.is_finite() || scale <= 0.0 {
        return Ok(None);
    }

    let Some((frame_size, frame_rgba)) = window.capture_rendered_rgba()? else {
        return Ok(None);
    };
    if frame_size.width.0 <= 0 || frame_size.height.0 <= 0 {
        return Ok(None);
    }

    let frame_w = frame_size.width.0 as u32;
    let frame_h = frame_size.height.0 as u32;
    let expected_bytes = (frame_w as usize)
        .saturating_mul(frame_h as usize)
        .saturating_mul(4);
    if frame_rgba.len() != expected_bytes {
        return Ok(None);
    }

    let x0 = (f32::from(region.left()) * scale)
        .floor()
        .clamp(0.0, frame_w as f32) as u32;
    let y0 = (f32::from(region.top()) * scale)
        .floor()
        .clamp(0.0, frame_h as f32) as u32;
    let x1 = (f32::from(region.right()) * scale)
        .ceil()
        .clamp(0.0, frame_w as f32) as u32;
    let y1 = (f32::from(region.bottom()) * scale)
        .ceil()
        .clamp(0.0, frame_h as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return Ok(None);
    }

    let dst_w = target_size.width.0 as u32;
    let dst_h = target_size.height.0 as u32;
    let bgra = resample_crop_to_bgra(&frame_rgba, frame_w, x0, y0, x1 - x0, y1 - y0, dst_w, dst_h);
    let Some(pixels) = RgbaImage::from_raw(dst_w, dst_h, bgra) else {
        return Ok(None);
    };
    Ok(Some(Arc::new(RenderImage::new([Frame::new(pixels)]))))
}

#[allow(clippy::too_many_arguments)]
fn resample_crop_to_bgra(
    src_rgba: &[u8],
    src_stride_px: u32,
    crop_x: u32,
    crop_y: u32,
    crop_w: u32,
    crop_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
    let max_x = crop_x + crop_w;
    let max_y = crop_y + crop_h;
    let scale_x = crop_w as f32 / dst_w as f32;
    let scale_y = crop_h as f32 / dst_h as f32;
    let mut out = Vec::with_capacity((dst_w as usize) * (dst_h as usize) * 4);

    for dy in 0..dst_h {
        let sy0 = crop_y as f32 + dy as f32 * scale_y;
        let sy1 = (crop_y as f32 + (dy + 1) as f32 * scale_y).max(sy0 + 1e-4);
        let iy_start = (sy0.floor() as u32).min(max_y - 1);
        let iy_end = (sy1.ceil() as u32).clamp(iy_start + 1, max_y);

        for dx in 0..dst_w {
            let sx0 = crop_x as f32 + dx as f32 * scale_x;
            let sx1 = (crop_x as f32 + (dx + 1) as f32 * scale_x).max(sx0 + 1e-4);
            let ix_start = (sx0.floor() as u32).min(max_x - 1);
            let ix_end = (sx1.ceil() as u32).clamp(ix_start + 1, max_x);

            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;
            let mut total_w = 0.0_f32;

            for iy in iy_start..iy_end {
                let wy = (sy1.min((iy + 1) as f32) - sy0.max(iy as f32)).max(0.0);
                if wy <= 0.0 {
                    continue;
                }
                let row_base = (iy as usize) * (src_stride_px as usize) * 4;
                for ix in ix_start..ix_end {
                    let wx = (sx1.min((ix + 1) as f32) - sx0.max(ix as f32)).max(0.0);
                    let w = wx * wy;
                    if w <= 0.0 {
                        continue;
                    }
                    let idx = row_base + (ix as usize) * 4;
                    acc_r += f32::from(src_rgba[idx]) * w;
                    acc_g += f32::from(src_rgba[idx + 1]) * w;
                    acc_b += f32::from(src_rgba[idx + 2]) * w;
                    acc_a += f32::from(src_rgba[idx + 3]) * w;
                    total_w += w;
                }
            }

            if total_w > 0.0 {
                let inv = 1.0 / total_w;
                let r = (acc_r * inv).round().clamp(0.0, 255.0) as u8;
                let g = (acc_g * inv).round().clamp(0.0, 255.0) as u8;
                let b = (acc_b * inv).round().clamp(0.0, 255.0) as u8;
                let a = (acc_a * inv).round().clamp(0.0, 255.0) as u8;
                // GPUI RenderImage expects BGRA byte order.
                out.extend_from_slice(&[b, g, r, a]);
            } else {
                let idx =
                    ((iy_start as usize) * (src_stride_px as usize) + (ix_start as usize)) * 4;
                out.extend_from_slice(&[
                    src_rgba[idx + 2],
                    src_rgba[idx + 1],
                    src_rgba[idx],
                    src_rgba[idx + 3],
                ]);
            }
        }
    }

    out
}
