#![cfg(target_os = "linux")]

mod support;

use gpui::{
    ContentMask, Corners, DevicePixels, PlatformHeadlessRenderer, ScaledPixels, Scene, Shadow, size,
};
use support::scene::{blur, bounds, quad, stripes};

fn renderer() -> Box<dyn PlatformHeadlessRenderer> {
    let renderer = gpui_platform::current_headless_renderer()
        .expect("initialize GPU")
        .expect("real renderer required");
    assert!(
        renderer.is_backdrop_blur_supported(),
        "WGPU must implement real backdrop blur"
    );
    renderer
}

fn render(
    renderer: &mut dyn PlatformHeadlessRenderer,
    scene: &mut Scene,
    width: i32,
    height: i32,
) -> image::RgbaImage {
    scene.finish();
    renderer
        .render_scene_to_image(scene, size(DevicePixels(width), DevicePixels(height)))
        .expect("real GPU rendering and validation")
}

#[test]
fn gpu_blurs_live_quads_without_an_image_and_keeps_foreground_sharp() {
    let mut renderer = renderer();
    let mut scene = stripes(0, gpui::rgb(0xffffff).into());
    scene.insert_primitive(blur(bounds(24.0, 16.0, 80.0, 64.0), 6.0));
    scene.insert_primitive(quad(
        bounds(52.0, 38.0, 12.0, 12.0),
        gpui::rgb(0xff0011).into(),
    ));
    let pixels = render(renderer.as_mut(), &mut scene, 128, 96);
    let values: Vec<_> = (36..90).map(|x| pixels.get_pixel(x, 28)[0]).collect();
    assert!(
        values.iter().max().unwrap() - values.iter().min().unwrap() < 5,
        "high-frequency detail must be filtered"
    );
    assert!(
        (118..138).contains(&values[0]),
        "black/white mix must be filtered in sRGB display space: {}",
        values[0]
    );
    assert_eq!(pixels.get_pixel(10, 28).0, [255, 255, 255, 255]);
    assert_eq!(pixels.get_pixel(11, 28).0, [0, 0, 0, 255]);
    assert_eq!(pixels.get_pixel(52, 40).0, [255, 0, 17, 255]);
    assert_ne!(
        pixels.get_pixel(51, 40).0,
        [255, 0, 17, 255],
        "no foreground bloom or refraction"
    );
}

#[test]
fn changed_scene_updates_in_the_same_frame_and_multiple_regions_have_distinct_uniforms() {
    let mut renderer = renderer();
    for color in [0xff0000, 0x00ff00, 0x0000ff] {
        let mut scene = stripes(0, gpui::rgb(color).into());
        scene.insert_primitive(blur(bounds(8.0, 8.0, 40.0, 72.0), 4.0));
        scene.insert_primitive(blur(bounds(72.0, 8.0, 40.0, 72.0), 12.0));
        let pixels = render(renderer.as_mut(), &mut scene, 128, 96);
        let channel = match color {
            0xff0000 => 0,
            0x00ff00 => 1,
            _ => 2,
        };
        for x in [28, 92] {
            let pixel = pixels.get_pixel(x, 44);
            assert!(
                pixel[channel] > 118 && pixel[channel] < 138,
                "region at {x} must reflect the current scene: {pixel:?}"
            );
            assert_eq!(pixel[(channel + 1) % 3], 0);
            assert_eq!(pixel[(channel + 2) % 3], 0);
        }
    }
}

#[test]
fn rounded_output_and_content_mask_do_not_clip_the_sampling_halo() {
    let mut renderer = renderer();
    let mut scene = Scene::default();
    scene.insert_primitive(quad(bounds(0.0, 0.0, 128.0, 96.0), gpui::rgb(0).into()));
    scene.insert_primitive(quad(
        bounds(0.0, 0.0, 24.0, 96.0),
        gpui::rgb(0xffffff).into(),
    ));
    let mut region = blur(bounds(24.0, 16.0, 80.0, 64.0), 8.0);
    region.corner_radii = Corners::all(ScaledPixels(16.0));
    region.content_mask.bounds = bounds(24.0, 0.0, 40.0, 96.0);
    scene.insert_primitive(region);
    let pixels = render(renderer.as_mut(), &mut scene, 128, 96);
    assert_eq!(
        pixels.get_pixel(24, 16).0,
        [0, 0, 0, 255],
        "rounded corner must not receive blur"
    );
    assert!(
        pixels.get_pixel(25, 48)[0] > 105,
        "white outside the output bounds must contribute to blur"
    );
    assert_eq!(
        pixels.get_pixel(65, 48).0,
        [0, 0, 0, 255],
        "content mask must clip output"
    );
}

#[test]
fn gpu_handles_window_edges_large_blur_and_repeated_resizes() {
    let mut renderer = renderer();
    for (width, height, sigma) in [
        (128, 96, 1.0),
        (71, 53, 64.0),
        (208, 111, 24.0),
        (128, 96, 6.0),
    ] {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(
            bounds(0.0, 0.0, width as f32, height as f32),
            gpui::rgb(0x336699).into(),
        ));
        scene.insert_primitive(blur(
            bounds(-20.0, -10.0, width as f32 + 40.0, height as f32 + 20.0),
            sigma,
        ));
        let pixels = render(renderer.as_mut(), &mut scene, width, height);
        assert_eq!(pixels.dimensions(), (width as u32, height as u32));
        for (x, y) in [
            (0, 0),
            (width as u32 / 2, height as u32 / 2),
            (width as u32 - 1, height as u32 - 1),
        ] {
            let pixel = pixels.get_pixel(x, y);
            for (actual, expected) in pixel.0.into_iter().zip([51u8, 102, 153, 255]) {
                assert!(
                    actual.abs_diff(expected) <= 1,
                    "constant edges must not darken: {pixel:?}"
                );
            }
        }
    }
}

#[test]
fn large_and_fractional_sigma_prefilter_every_source_pixel_without_aliasing() {
    let mut renderer = renderer();
    for sigma in [0.5, 10.5, 16.0, 30.5, 64.0, 80.0] {
        for offset in [0, 1] {
            let mut scene = stripes(offset, gpui::rgb(0xffffff).into());
            scene.insert_primitive(blur(bounds(8.25, 8.5, 111.5, 79.25), sigma));
            let pixels = render(renderer.as_mut(), &mut scene, 128, 96);
            if sigma >= 10.0 {
                let pixel = pixels.get_pixel(64, 48);
                assert!(
                    pixel[0].abs_diff(128) <= 3,
                    "sigma={sigma}, phase={offset}: {pixel:?}"
                );
            }
            assert_eq!(
                pixels.get_pixel(4, 48)[0],
                if offset == 0 { 255 } else { 0 }
            );
        }
    }
}

#[test]
fn a_later_neighbor_cannot_leak_into_an_earlier_blur_sampling_halo() {
    let mut renderer = renderer();
    let mut scene = Scene::default();
    scene.insert_primitive(quad(bounds(0.0, 0.0, 128.0, 96.0), gpui::rgb(0).into()));
    scene.push_layer(bounds(0.0, 0.0, 128.0, 96.0));
    scene.insert_primitive(blur(bounds(40.0, 16.0, 48.0, 64.0), 8.0));
    scene.insert_primitive(quad(
        bounds(24.0, 16.0, 16.0, 64.0),
        gpui::rgb(0xffffff).into(),
    ));
    scene.pop_layer();
    let pixels = render(renderer.as_mut(), &mut scene, 128, 96);
    assert_eq!(pixels.get_pixel(39, 48).0, [255, 255, 255, 255]);
    assert_eq!(
        pixels.get_pixel(40, 48).0,
        [0, 0, 0, 255],
        "future white geometry must not be sampled"
    );
}

#[test]
fn replayed_blur_uses_current_background_and_nested_blur_sees_prior_foreground() {
    let mut renderer = renderer();
    let mut cached = stripes(0, gpui::rgb(0xff0000).into());
    let start = cached.len();
    cached.push_layer(bounds(16.0, 16.0, 96.0, 64.0));
    cached.insert_primitive(blur(bounds(16.0, 16.0, 96.0, 64.0), 4.0));
    cached.insert_primitive(quad(
        bounds(60.0, 16.0, 10.0, 64.0),
        gpui::rgb(0x0000ff).into(),
    ));
    cached.pop_layer();
    let _ = render(renderer.as_mut(), &mut cached, 128, 96);

    let mut scene = stripes(0, gpui::rgb(0x00ff00).into());
    scene.replay(start..cached.len(), &cached);
    scene.insert_primitive(blur(bounds(48.0, 30.0, 52.0, 36.0), 6.0));
    scene.insert_primitive(quad(
        bounds(78.0, 42.0, 4.0, 10.0),
        gpui::rgb(0xffff00).into(),
    ));
    let pixels = render(renderer.as_mut(), &mut scene, 128, 96);
    let first = pixels.get_pixel(32, 44);
    assert!(
        first[1].abs_diff(128) <= 3 && first[0] == 0 && first[2] == 0,
        "replay must sample current green: {first:?}"
    );
    let nested = pixels.get_pixel(58, 44);
    assert!(
        nested[2] > 70 && nested[0] == 0,
        "nested glass must sample the earlier blue foreground: {nested:?}"
    );
    assert_eq!(
        pixels.get_pixel(62, 20).0,
        [0, 0, 255, 255],
        "outside the nested region remains sharp"
    );
    assert_eq!(
        pixels.get_pixel(78, 44).0,
        [255, 255, 0, 255],
        "new foreground remains sharp"
    );
}

#[test]
fn transparent_backdrops_filter_premultiplied_alpha_and_mix_instead_of_blending_twice() {
    let mut renderer = gpui_wgpu::WgpuHeadlessRenderer::new_with_transparency(true)
        .expect("transparent GPU renderer");
    let mut full_alpha = None;
    for opacity in [1.0, 0.5] {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(
            bounds(0.0, 0.0, 64.0, 96.0),
            gpui::rgb(0xff0000).opacity(0.5).into(),
        ));
        let mut region = blur(bounds(16.0, 16.0, 96.0, 64.0), 8.0);
        region.opacity = opacity;
        scene.insert_primitive(region);
        let pixels = render(&mut renderer, &mut scene, 128, 96);
        assert_eq!(pixels.get_pixel(10, 48).0, [128, 0, 0, 128]);
        for x in 50..90 {
            let pixel = pixels.get_pixel(x, 48);
            assert!(
                pixel[0].abs_diff(pixel[3]) <= 1,
                "transparent red must not acquire black fringes: {pixel:?}"
            );
            assert_eq!((pixel[1], pixel[2]), (0, 0));
        }
        let edge = pixels.get_pixel(70, 48)[3];
        assert!(edge > 0 && edge < 128);
        if let Some(full) = full_alpha {
            assert!(edge.abs_diff(full / 2) <= 1);
        } else {
            full_alpha = Some(edge);
        }
    }

    let mut scene = Scene::default();
    scene.insert_primitive(quad(
        bounds(0.0, 0.0, 128.0, 96.0),
        gpui::rgb(0xff0000).opacity(0.5).into(),
    ));
    for sigma in [4.0, 16.0] {
        let mut region = blur(bounds(16.0, 16.0, 96.0, 64.0), sigma);
        region.opacity = 0.5;
        scene.insert_primitive(region);
    }
    scene.insert_primitive(quad(
        bounds(50.0, 40.0, 10.0, 10.0),
        gpui::rgb(0x0000ff).opacity(0.25).into(),
    ));
    let pixels = render(&mut renderer, &mut scene, 128, 96);
    assert_eq!(
        pixels.get_pixel(30, 48).0,
        [128, 0, 0, 128],
        "repeated blur must not increase alpha"
    );
    for (actual, expected) in pixels
        .get_pixel(54, 44)
        .0
        .into_iter()
        .zip([96u8, 0, 64, 160])
    {
        assert!(
            actual.abs_diff(expected) <= 1,
            "foreground composites once over the filtered scene"
        );
    }
}

#[test]
fn backdrop_saturation_enhances_chroma_and_zero_desaturates_to_gray() {
    let mut renderer = gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer");

    let mut render_sat = |saturation: f32| {
        let mut scene = Scene::default();
        scene.insert_primitive(quad(
            bounds(0.0, 0.0, 64.0, 96.0),
            gpui::rgb(0xd07060).into(),
        ));
        scene.insert_primitive(quad(
            bounds(64.0, 0.0, 64.0, 96.0),
            gpui::rgb(0x6080c0).into(),
        ));
        let mut region = blur(bounds(16.0, 16.0, 96.0, 64.0), 4.0);
        region.saturation = saturation;
        scene.insert_primitive(region);
        render(&mut renderer, &mut scene, 128, 96)
    };

    let base = render_sat(1.0);
    let boosted = render_sat(1.8);
    let desaturated = render_sat(0.0);

    let base_warm = base.get_pixel(32, 48).0;
    let boost_warm = boosted.get_pixel(32, 48).0;
    let base_spread = base_warm[0] as i16 - base_warm[2] as i16;
    let boost_spread = boost_warm[0] as i16 - boost_warm[2] as i16;
    assert!(
        boost_spread > base_spread + 20,
        "saturation=1.8 should boost warm chroma spread: base={base_warm:?}, boosted={boost_warm:?}"
    );

    let base_cool = base.get_pixel(96, 48).0;
    let boost_cool = boosted.get_pixel(96, 48).0;
    assert!(
        (boost_cool[2] as i16 - boost_cool[0] as i16)
            > (base_cool[2] as i16 - base_cool[0] as i16) + 20,
        "saturation=1.8 should boost cool chroma spread: base={base_cool:?}, boosted={boost_cool:?}"
    );

    let gray = desaturated.get_pixel(32, 48).0;
    assert!(
        gray[0].abs_diff(gray[1]) <= 2 && gray[1].abs_diff(gray[2]) <= 2,
        "saturation=0.0 should produce neutral gray: {gray:?}"
    );
}

#[test]
fn display_color_lut_models_gamma_without_affecting_headless_srgb_capture() {
    fn build_icc(color_space: &[u8; 4], trc_tag: &[u8]) -> Vec<u8> {
        let sigs: [&[u8; 4]; 3] = [b"rTRC", b"gTRC", b"bTRC"];
        let mut out = vec![0u8; 132 + sigs.len() * 12];
        out[16..20].copy_from_slice(color_space);
        out[20..24].copy_from_slice(b"XYZ ");
        out[128..132].copy_from_slice(&(sigs.len() as u32).to_be_bytes());
        for (i, sig) in sigs.into_iter().enumerate() {
            let offset = out.len() as u32;
            let len = trc_tag.len() as u32;
            out.extend_from_slice(trc_tag);
            while !out.len().is_multiple_of(4) {
                out.push(0);
            }
            let dir = 132 + i * 12;
            out[dir..dir + 4].copy_from_slice(sig);
            out[dir + 4..dir + 8].copy_from_slice(&offset.to_be_bytes());
            out[dir + 8..dir + 12].copy_from_slice(&len.to_be_bytes());
        }
        out
    }

    let mut para0 = Vec::from(*b"para\0\0\0\0\0\0\0\0");
    para0.extend_from_slice(&0x0002_3333_i32.to_be_bytes());
    let icc_gamma22 = build_icc(b"RGB ", &para0);
    let lut = std::sync::Arc::new(
        gpui_wgpu::DisplayColorLut::from_icc_profile(&icc_gamma22).expect("gamma 2.2 LUT"),
    );

    let mut para_srgb = Vec::from(*b"para\0\0\0\0\0\x03\0\0");
    for p in [2.4_f64, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045] {
        para_srgb.extend_from_slice(&((p * 65536.0).round() as i32).to_be_bytes());
    }
    assert!(
        gpui_wgpu::DisplayColorLut::from_icc_profile(&build_icc(b"RGB ", &para_srgb)).is_none()
    );
    assert!(gpui_wgpu::DisplayColorLut::from_icc_profile(&build_icc(b"CMYK", &para0)).is_none());

    let mut curv_table = Vec::from(*b"curv\0\0\0\0");
    curv_table.extend_from_slice(&257u32.to_be_bytes());
    for i in 0..257 {
        let y = ((i as f64 / 256.0).powf(2.2) * 65535.0).round() as u16;
        curv_table.extend_from_slice(&y.to_be_bytes());
    }
    let curv_lut = std::sync::Arc::new(
        gpui_wgpu::DisplayColorLut::from_icc_profile(&build_icc(b"RGB ", &curv_table))
            .expect("curv table LUT"),
    );

    let mut renderer = gpui_wgpu::WgpuHeadlessRenderer::new_with_transparency(true)
        .expect("transparent headless GPU renderer");
    let mut scene = Scene::default();
    scene.insert_primitive(quad(
        bounds(0.0, 0.0, 16.0, 32.0),
        gpui::rgb(0x1e2024).into(),
    ));
    scene.insert_primitive(quad(
        bounds(16.0, 0.0, 16.0, 32.0),
        gpui::rgb(0x26292e).into(),
    ));
    scene.finish();

    let sz = size(DevicePixels(48), DevicePixels(32));
    let canonical = renderer
        .render_scene_to_image(&scene, sz)
        .expect("canonical sRGB headless render");
    assert_eq!(canonical.get_pixel(8, 16).0, [0x1e, 0x20, 0x24, 0xff]);
    assert_eq!(canonical.get_pixel(40, 16).0, [0, 0, 0, 0]);

    let displayed = renderer
        .render_scene_with_display_color_to_image(&scene, sz, Some(lut.clone()))
        .expect("display LUT GPU render");
    assert_eq!(displayed.get_pixel(8, 16).0, [0x23, 0x25, 0x29, 0xff]);
    assert_eq!(displayed.get_pixel(24, 16).0, [0x2a, 0x2d, 0x32, 0xff]);
    assert_eq!(displayed.get_pixel(40, 16).0, [0, 0, 0, 0]);

    let displayed_curv = renderer
        .render_scene_with_display_color_to_image(&scene, sz, Some(curv_lut))
        .expect("curv LUT GPU render");
    assert_eq!(displayed_curv.get_pixel(8, 16).0, [0x23, 0x25, 0x29, 0xff]);

    // Also verify Display TRC works seamlessly through BackdropRenderer::present
    let mut blur_scene = Scene::default();
    blur_scene.insert_primitive(quad(
        bounds(0.0, 0.0, 32.0, 32.0),
        gpui::rgb(0x1e2024).into(),
    ));
    blur_scene.insert_primitive(blur(bounds(4.0, 4.0, 24.0, 24.0), 4.0));
    blur_scene.finish();
    let displayed_blur = renderer
        .render_scene_with_display_color_to_image(&blur_scene, sz, Some(lut))
        .expect("display LUT backdrop GPU render");
    assert_eq!(displayed_blur.get_pixel(16, 16).0, [0x23, 0x25, 0x29, 0xff]);
    assert_eq!(displayed_blur.get_pixel(40, 16).0, [0, 0, 0, 0]);

    // Subsequent normal headless captures must remain canonical sRGB
    let post_capture = renderer
        .render_scene_to_image(&scene, sz)
        .expect("post capture sRGB");
    assert_eq!(post_capture.get_pixel(8, 16).0, [0x1e, 0x20, 0x24, 0xff]);
}

#[test]
fn drop_shadow_is_clipped_to_element_bounds_not_offset_silhouette() {
    let mut renderer = renderer();
    let canvas = bounds(0.0, 0.0, 128.0, 128.0);
    let element = bounds(40.0, 20.0, 40.0, 40.0);
    let mut scene = Scene::default();
    scene.insert_primitive(quad(canvas, gpui::rgb(0xffffff).into()));
    // 50% black shadow shifted 10px down; its silhouette protrudes below the element.
    scene.insert_primitive(Shadow {
        order: 0,
        blur_radius: ScaledPixels(4.0),
        bounds: bounds(28.0, 18.0, 64.0, 64.0),
        corner_radii: Corners::default(),
        content_mask: ContentMask { bounds: canvas },
        color: gpui::rgba(0x00000080).into(),
        shape_bounds: bounds(40.0, 30.0, 40.0, 40.0),
        shape_corner_radii: Corners::default(),
        inset: false.into(),
        pad: 0,
        element_bounds: element,
    });
    // Translucent white card over the element: the shadow must not darken its interior.
    scene.insert_primitive(quad(element, gpui::rgba(0xffffff80).into()));
    let pixels = render(renderer.as_mut(), &mut scene, 128, 128);

    let interior = pixels.get_pixel(60, 40).0;
    assert_eq!(
        interior,
        [255, 255, 255, 255],
        "drop shadow must stay outside the element interior"
    );

    let lip = pixels.get_pixel(60, 65).0;
    assert!(
        lip[0] < 200,
        "shadow must paint between element edge and offset silhouette (y=65): {lip:?}"
    );
}

#[test]
fn masked_backdrop_blur_only_filters_opaque_mask_pixels() {
    use gpui::{AtlasKey, ImageId, RenderImageParams};
    use std::borrow::Cow;

    let mut renderer =
        gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer for masked blur");
    let atlas = renderer.sprite_atlas();

    // 64x64 BGRA mask: left half (x < 32) opaque alpha=255, right half (x >= 32) transparent alpha=0.
    let mask_w = 64usize;
    let mask_h = 64usize;
    let mut mask_bytes = vec![0u8; mask_w * mask_h * 4];
    for y in 0..mask_h {
        for x in 0..32 {
            let idx = (y * mask_w + x) * 4;
            mask_bytes[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }
    let tile = atlas
        .get_or_insert_with(
            AtlasKey::from(RenderImageParams {
                image_id: ImageId(9_999_001),
                frame_index: 0,
            }),
            &mut || {
                Ok(Some((
                    size(DevicePixels(mask_w as i32), DevicePixels(mask_h as i32)),
                    Cow::Borrowed(&mask_bytes),
                )))
            },
        )
        .expect("upload mask tile")
        .expect("tile");

    let mut scene = stripes(0, gpui::rgb(0xffffff).into());
    let mut masked_blur = blur(bounds(32.0, 32.0, 64.0, 64.0), 8.0);
    masked_blur.mask_tile = Some(tile);
    scene.insert_primitive(masked_blur);
    scene.finish();

    let img = renderer
        .render_scene_to_image(&scene, size(DevicePixels(128), DevicePixels(128)))
        .expect("render masked blur");

    // Left half of the blur rect (x=40..56, inside opaque mask) must be blurred to mid-gray.
    let blurred_a = img.get_pixel(44, 64).0[0];
    let blurred_b = img.get_pixel(45, 64).0[0];
    assert!(
        (90..=165).contains(&blurred_a) && (90..=165).contains(&blurred_b),
        "masked-in region should be smoothly blurred to mid-gray, got {blurred_a}, {blurred_b}"
    );
    // Right half of the blur rect (x=72..88, transparent mask) must remain razor-sharp stripes (0 vs 255).
    let sharp_even = img.get_pixel(72, 64).0[0];
    let sharp_odd = img.get_pixel(73, 64).0[0];
    assert!(
        sharp_even.abs_diff(sharp_odd) > 240,
        "masked-out region must stay unblurred sharp stripes, got {sharp_even} vs {sharp_odd}"
    );
}
