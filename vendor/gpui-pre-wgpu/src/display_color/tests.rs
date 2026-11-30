use super::lut::LUT_LEN;
use super::*;

fn build_icc_with_tags(color_space: &[u8; 4], tags: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut out = vec![0u8; 132 + tags.len() * 12];
    out[16..20].copy_from_slice(color_space);
    out[20..24].copy_from_slice(b"XYZ ");
    out[128..132].copy_from_slice(&(tags.len() as u32).to_be_bytes());
    for (i, (sig, body)) in tags.iter().enumerate() {
        let offset = out.len() as u32;
        let len = body.len() as u32;
        out.extend_from_slice(body);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let dir = 132 + i * 12;
        out[dir..dir + 4].copy_from_slice(*sig);
        out[dir + 4..dir + 8].copy_from_slice(&offset.to_be_bytes());
        out[dir + 8..dir + 12].copy_from_slice(&len.to_be_bytes());
    }
    out
}

fn para_type0(gamma_fixed: i32) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"para");
    v.extend_from_slice(&0u32.to_be_bytes());
    v.extend_from_slice(&0u16.to_be_bytes());
    v.extend_from_slice(&0u16.to_be_bytes());
    v.extend_from_slice(&gamma_fixed.to_be_bytes());
    v
}

fn para_type3(params: [f64; 5]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"para");
    v.extend_from_slice(&0u32.to_be_bytes());
    v.extend_from_slice(&3u16.to_be_bytes());
    v.extend_from_slice(&0u16.to_be_bytes());
    for p in params {
        v.extend_from_slice(&((p * 65536.0).round() as i32).to_be_bytes());
    }
    v
}

fn sample_byte(lut: &DisplayColorLut, byte: u8) -> u8 {
    let steps = (LUT_LEN - 1) as f32;
    let pos = f32::from(byte) / 255.0 * steps;
    let idx = (pos.floor() as usize).min(LUT_LEN - 2);
    let frac = pos - idx as f32;
    let v = lut.table[idx][0] + (lut.table[idx + 1][0] - lut.table[idx][0]) * frac;
    (v * 255.0).round() as u8
}

#[test]
fn parses_edid_gamma_22_and_matches_chromium_lifted_dark_grays() {
    let tag = para_type0(0x0002_3333);
    let icc = build_icc_with_tags(
        b"RGB ",
        &[(b"rTRC", &tag), (b"gTRC", &tag), (b"bTRC", &tag)],
    );
    let lut = DisplayColorLut::from_icc_profile(&icc).expect("gamma 2.2 LUT");
    assert_eq!(sample_byte(&lut, 0x1E), 0x23);
    assert_eq!(sample_byte(&lut, 0x20), 0x25);
    assert_eq!(sample_byte(&lut, 0x24), 0x29);
    assert_eq!(sample_byte(&lut, 0x26), 0x2A);
    assert_eq!(sample_byte(&lut, 0x29), 0x2D);
    assert_eq!(sample_byte(&lut, 0x2E), 0x32);
    assert_eq!(sample_byte(&lut, 0xF6), 0xF6);
    assert_eq!(sample_byte(&lut, 0xFF), 0xFF);
    assert_eq!(sample_byte(&lut, 0xD6), 0xD5);
    assert_eq!(sample_byte(&lut, 0x0A), 0x12);
}

#[test]
fn srgb_parametric_profile_is_treated_as_identity() {
    let srgb_tag = para_type3([2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045]);
    let icc = build_icc_with_tags(
        b"RGB ",
        &[
            (b"rTRC", &srgb_tag),
            (b"gTRC", &srgb_tag),
            (b"bTRC", &srgb_tag),
        ],
    );
    assert!(DisplayColorLut::from_icc_profile(&icc).is_none());
}

#[test]
fn parses_curv_single_gamma_zero_identity_and_lookup_tables() {
    let mut curv1 = Vec::new();
    curv1.extend_from_slice(b"curv");
    curv1.extend_from_slice(&0u32.to_be_bytes());
    curv1.extend_from_slice(&1u32.to_be_bytes());
    curv1.extend_from_slice(&0x0233u16.to_be_bytes());
    let icc1 = build_icc_with_tags(
        b"RGB ",
        &[(b"rTRC", &curv1), (b"gTRC", &curv1), (b"bTRC", &curv1)],
    );
    let lut1 = DisplayColorLut::from_icc_profile(&icc1).expect("curv gamma 2.2 LUT");
    assert_eq!(sample_byte(&lut1, 0x1E), 0x23);

    let mut curv_n = Vec::new();
    curv_n.extend_from_slice(b"curv");
    curv_n.extend_from_slice(&0u32.to_be_bytes());
    curv_n.extend_from_slice(&257u32.to_be_bytes());
    for i in 0..257 {
        let x = i as f64 / 256.0;
        let y = (x.powf(2.2) * 65535.0).round() as u16;
        curv_n.extend_from_slice(&y.to_be_bytes());
    }
    let icc_n = build_icc_with_tags(
        b"RGB ",
        &[(b"rTRC", &curv_n), (b"gTRC", &curv_n), (b"bTRC", &curv_n)],
    );
    let lut_n = DisplayColorLut::from_icc_profile(&icc_n).expect("curv table LUT");
    assert_eq!(sample_byte(&lut_n, 0x1E), 0x23);

    let mut curv0 = Vec::new();
    curv0.extend_from_slice(b"curv");
    curv0.extend_from_slice(&0u32.to_be_bytes());
    curv0.extend_from_slice(&0u32.to_be_bytes());
    let icc0 = build_icc_with_tags(
        b"RGB ",
        &[(b"rTRC", &curv0), (b"gTRC", &curv0), (b"bTRC", &curv0)],
    );
    let lut0 = DisplayColorLut::from_icc_profile(&icc0).expect("linear curv LUT");
    assert!(sample_byte(&lut0, 0x80) < 0x80);
}

#[test]
fn rejects_non_rgb_or_truncated_icc_safely() {
    let tag = para_type0(0x0002_3333);
    let cmyk = build_icc_with_tags(
        b"CMYK",
        &[(b"rTRC", &tag), (b"gTRC", &tag), (b"bTRC", &tag)],
    );
    assert!(DisplayColorLut::from_icc_profile(&cmyk).is_none());
    assert!(DisplayColorLut::from_icc_profile(&[0u8; 64]).is_none());
    assert!(DisplayColorLut::from_gamma(1.00001).is_some());
    assert!(DisplayColorLut::from_gamma(-1.0).is_none());
}

#[test]
fn gpu_present_pass_transforms_srgb_and_preserves_premultiplied_alpha() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::GL | wgpu::Backends::METAL,
        ..Default::default()
    });
    let Ok(adapter) = gpui::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    })) else {
        return;
    };
    let Ok((device, queue, dual_source_blending, _)) =
        gpui::block_on(WgpuContext::create_device(&adapter))
    else {
        return;
    };
    let (device, queue) = (Arc::new(device), Arc::new(queue));
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let context = WgpuContext {
        instance,
        adapter,
        device: device.clone(),
        queue: queue.clone(),
        dual_source_blending,
        errors: Default::default(),
    };
    let mut pass = DisplayColorPass::new(&context, format);
    let lut = Arc::new(DisplayColorLut::from_gamma(2.2).expect("gamma 2.2"));
    assert!(pass.set_lut(&queue, Some(lut.clone())));
    assert!(!pass.set_lut(&queue, Some(lut)));

    let scene_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("display_color_test_scene"),
        size: wgpu::Extent3d {
            width: 4,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("display_color_test_target"),
        size: wgpu::Extent3d {
            width: 4,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let scene_view = scene_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());
    // Pixels: #1E2024, #26292E, ~50% premultiplied #1E2024, transparent corner
    let src_pixels: [u8; 16] = [
        0x1E, 0x20, 0x24, 0xFF, 0x26, 0x29, 0x2E, 0xFF, 0x0F, 0x10, 0x12, 0x80, 0, 0, 0, 0,
    ];
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &scene_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &src_pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(16),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 4,
            height: 1,
            depth_or_array_layers: 1,
        },
    );

    let pipeline =
        create_present_pipeline(&device, format, &pass.scene_layout, pass.color_layout());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    present_textured_scene(
        &device,
        &mut encoder,
        &pipeline,
        &pass.scene_layout,
        &scene_view,
        pass.bind_group(true),
        &target_view,
        "test_active",
    );
    queue.submit(std::iter::once(encoder.finish()));
    let active_out = crate::fast::layers::tests::read_back(&device, &queue, &target_tex, format);
    assert_eq!(&active_out[0..4], &[0x23, 0x25, 0x29, 0xFF]);
    assert_eq!(&active_out[4..8], &[0x2A, 0x2D, 0x32, 0xFF]);
    // 50% premultiplied #1E2024 un-premultiplies to ~#1E2024 -> #232529 * (128/255) = [18, 19, 21, 128]
    assert_eq!(&active_out[8..12], &[18, 19, 21, 128]);
    assert_eq!(&active_out[12..16], &[0, 0, 0, 0]);

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    present_textured_scene(
        &device,
        &mut encoder,
        &pipeline,
        &pass.scene_layout,
        &scene_view,
        pass.bind_group(false),
        &target_view,
        "test_identity",
    );
    queue.submit(std::iter::once(encoder.finish()));
    let identity_out = crate::fast::layers::tests::read_back(&device, &queue, &target_tex, format);
    assert_eq!(identity_out, src_pixels);
}
