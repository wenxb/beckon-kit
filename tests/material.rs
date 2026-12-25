mod support;

use beckon_kit::{
    components::Surface,
    material::{
        Backdrop, BackdropImage, BackdropKind, ImageFit, ImagePlacement, ImagePlane,
        ImagePrepOptions, Material, PreparationError, PreparedImage,
    },
    theme::{Appearance, Preferences, Theme, ThemeScope},
};
use gpui::{
    App, Bounds, Context, Corners, IntoElement, Pixels, Render, Window, canvas, div, point,
    prelude::*, px, size,
};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use std::{cell::Cell, io::Cursor, rc::Rc, sync::Arc};

struct FailingBackdrop {
    calls: Rc<Cell<usize>>,
}
impl Backdrop for FailingBackdrop {
    fn kind(&self) -> BackdropKind {
        BackdropKind::PreparedImage
    }
    fn paint(
        &self,
        _: Bounds<Pixels>,
        _: Corners<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> gpui::Result<bool> {
        self.calls.set(self.calls.get() + 1);
        Ok(false)
    }
}

struct MaterialHost {
    theme: Theme,
    backdrop: Rc<dyn Backdrop>,
}

impl Render for MaterialHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        ThemeScope::new(
            self.theme.clone(),
            div().flex().p(px(20.0)).child(
                Surface::new("surface")
                    .w(px(160.0))
                    .h(px(100.0))
                    .rounded(px(17.0))
                    .material(Material::Frosted)
                    .shared_backdrop(self.backdrop.clone())
                    .child(
                        div()
                            .id("foreground")
                            .debug_selector(|| "foreground".into())
                            .size(px(20.0))
                            .bg(gpui::rgb(0xff0011)),
                    ),
            ),
        )
    }
}

#[gpui::test]
fn unavailable_region_paints_an_opaque_surface_and_foreground_is_in_a_later_layer(
    cx: &mut gpui::TestAppContext,
) {
    let calls = Rc::new(Cell::new(0));
    let handle = support::open(cx, |_, _| MaterialHost {
        theme: Theme::default(),
        backdrop: Rc::new(FailingBackdrop {
            calls: calls.clone(),
        }),
    });
    assert!(calls.get() > 0);
    let bounds = support::bounds(cx, handle.into(), "surface");
    let quads = support::with_window(cx, handle.into(), |window, _| window.painted_quads());
    let fills: Vec<_> = quads
        .iter()
        .filter(|quad| quad.bounds.size.width.as_f32() == f32::from(bounds.size.width))
        .collect();
    assert!(
        fills
            .iter()
            .all(|quad| quad.background.as_solid().unwrap().a == 1.0)
    );
    assert!(
        fills
            .iter()
            .all(|quad| quad.corner_radii.top_left.as_f32() == 17.0)
    );
    let foreground = quads
        .iter()
        .find(|quad| quad.background.as_solid().unwrap() == gpui::Hsla::from(gpui::rgb(0xff0011)))
        .unwrap();
    assert!(fills.iter().all(|quad| foreground.order > quad.order));
}

#[gpui::test]
fn reduced_transparency_does_not_even_invoke_the_backdrop(cx: &mut gpui::TestAppContext) {
    let calls = Rc::new(Cell::new(0));
    support::open(cx, |_, _| MaterialHost {
        theme: Theme::new(Appearance::Light).preferences(Preferences {
            reduced_transparency: true,
            increased_contrast: false,
        }),
        backdrop: Rc::new(FailingBackdrop {
            calls: calls.clone(),
        }),
    });
    assert_eq!(calls.get(), 0);
}

#[gpui::test]
fn actual_image_backdrop_is_drawn_and_tint_alpha_is_not_a_fake_blur(cx: &mut gpui::TestAppContext) {
    let prepared = Arc::new(
        PreparedImage::new(
            RgbaImage::from_pixel(32, 32, Rgba([160, 120, 70, 255])),
            3.0,
        )
        .unwrap(),
    );
    let handle = support::open(cx, |_, _| MaterialHost {
        theme: Theme::default(),
        backdrop: Rc::new(BackdropImage::new(prepared, ImagePlane::Local)),
    });
    let quads = support::with_window(cx, handle.into(), |window, _| window.painted_quads());
    let alpha = Material::Frosted
        .resolve(&Theme::default(), BackdropKind::PreparedImage)
        .fill
        .a;
    assert!(
        quads
            .iter()
            .any(|quad| (quad.background.as_solid().unwrap().a - alpha).abs() < 0.001)
    );
}

struct FadeHost;
impl Render for FadeHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().flex().child(
            Surface::new("faded")
                .w(px(100.0))
                .h(px(80.0))
                .opacity(0.5)
                .child(div().size(px(12.0)).bg(gpui::rgb(0xff0011))),
        )
    }
}

#[gpui::test]
fn surface_opacity_applies_to_material_and_foreground_once(cx: &mut gpui::TestAppContext) {
    let handle = support::open(cx, |_, _| FadeHost);
    let quads = support::with_window(cx, handle.into(), |window, _| window.painted_quads());
    let surface = Theme::default().colors.surface.opacity(0.5);
    let foreground = gpui::Hsla::from(gpui::rgb(0xff0011)).opacity(0.5);
    assert!(
        quads
            .iter()
            .any(|quad| quad.background.as_solid() == Some(surface))
    );
    assert!(
        quads
            .iter()
            .any(|quad| quad.background.as_solid() == Some(foreground))
    );
}

#[test]
fn prepare_zero_sigma_shares_render_image_and_supports_saturation_and_downsampling() {
    let source = RgbaImage::from_pixel(400, 200, Rgba([220, 80, 40, 255]));
    let fast = PreparedImage::prepare(source.clone(), ImagePrepOptions::default()).unwrap();
    assert!(Arc::ptr_eq(&fast.original(), &fast.blurred()));
    assert_eq!(fast.original().id, fast.blurred().id);
    assert_eq!(fast.sigma(), 0.0);
    assert_eq!(fast.dimensions(), (400, 200));
    assert_eq!(fast.estimated_bytes(), 400 * 200 * 4);

    let downsampled = PreparedImage::prepare(
        source.clone(),
        ImagePrepOptions::new().max_dimension(Some(100)),
    )
    .unwrap();
    assert_eq!(downsampled.dimensions(), (100, 50));
    assert!(Arc::ptr_eq(&downsampled.original(), &downsampled.blurred()));

    let gray = PreparedImage::prepare(
        RgbaImage::from_fn(4, 4, |x, _| {
            if x < 2 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 0, 0])
            }
        }),
        ImagePrepOptions::new().saturation(0.0),
    )
    .unwrap();
    assert!(!Arc::ptr_eq(&gray.original(), &gray.blurred()));
    assert_eq!(gray.estimated_bytes(), 4 * 4 * 4 * 2);
    let orig_img = gray.original();
    assert_eq!(&orig_img.as_bytes(0).unwrap()[..4], &[0, 0, 255, 255]); // BGRA red untouched
    let gray_img = gray.blurred();
    let gray_bytes = gray_img.as_bytes(0).unwrap();
    let gray_px = &gray_bytes[..4];
    assert_eq!(gray_px[0], gray_px[1]);
    assert_eq!(gray_px[1], gray_px[2]);
    assert!(gray_px[0] > 100 && gray_px[0] < 160);
    assert_eq!(gray_px[3], 255);
    assert_eq!(&gray_bytes[8..12], &[0, 0, 0, 0]);

    let base_blur = PreparedImage::prepare(
        RgbaImage::from_pixel(8, 8, Rgba([180, 120, 100, 255])),
        ImagePrepOptions::new().blur_sigma(2.0).saturation(1.0),
    )
    .unwrap();
    let boosted = PreparedImage::prepare(
        RgbaImage::from_pixel(8, 8, Rgba([180, 120, 100, 255])),
        ImagePrepOptions::new().blur_sigma(2.0).saturation(2.2),
    )
    .unwrap();
    let spread = |img: &PreparedImage| {
        let blurred = img.blurred();
        let p = &blurred.as_bytes(0).unwrap()[..4];
        p[2].saturating_sub(p[0])
    };
    assert!(spread(&boosted) > spread(&base_blur));
}

#[test]
fn prepare_and_decode_bytes_validate_options_formats_and_dimension_limits() {
    assert_eq!(
        PreparedImage::prepare(RgbaImage::new(0, 4), ImagePrepOptions::default()).err(),
        Some(PreparationError::EmptyImage)
    );
    for bad_sigma in [-0.1, 64.1, f32::NAN, f32::INFINITY] {
        assert_eq!(
            PreparedImage::prepare(
                RgbaImage::new(2, 2),
                ImagePrepOptions::new().blur_sigma(bad_sigma)
            )
            .err(),
            Some(PreparationError::InvalidSigma)
        );
    }
    for bad in [
        ImagePrepOptions::new().saturation(-0.1),
        ImagePrepOptions::new().saturation(2.6),
        ImagePrepOptions::new().saturation(f32::NAN),
        ImagePrepOptions::new().max_dimension(Some(0)),
    ] {
        assert_eq!(
            PreparedImage::prepare(RgbaImage::new(2, 2), bad).err(),
            Some(PreparationError::InvalidOptions)
        );
    }

    let rgba = RgbaImage::from_pixel(24, 12, Rgba([40, 120, 200, 255]));
    let rgb = RgbImage::from_pixel(24, 12, Rgb([40, 120, 200]));
    for (img, fmt) in [
        (DynamicImage::ImageRgba8(rgba.clone()), ImageFormat::Png),
        (DynamicImage::ImageRgb8(rgb), ImageFormat::Jpeg),
        (DynamicImage::ImageRgba8(rgba), ImageFormat::WebP),
    ] {
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, fmt).unwrap();
        let decoded = PreparedImage::decode_bytes(
            buf.get_ref(),
            ImagePrepOptions::new().max_dimension(Some(12)),
        )
        .unwrap();
        assert_eq!(decoded.dimensions(), (12, 6));
    }

    assert_eq!(
        PreparedImage::decode_bytes(b"not an image", ImagePrepOptions::default()).err(),
        Some(PreparationError::DecodeFailed)
    );

    let mut oversized_png = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(RgbaImage::from_pixel(
        PreparedImage::MAX_DECODE_DIMENSION + 1,
        1,
        Rgba([1, 2, 3, 255]),
    ))
    .write_to(&mut oversized_png, ImageFormat::Png)
    .unwrap();
    assert_eq!(
        PreparedImage::decode_bytes(oversized_png.get_ref(), ImagePrepOptions::default()).err(),
        Some(PreparationError::DecodeFailed)
    );
}

#[test]
fn image_placement_clamps_out_of_range_and_non_finite_values() {
    let clamped = ImagePlacement {
        fit: ImageFit::Contain,
        align: (-1.0, f32::NAN),
        scale: 99.0,
        opacity: f32::NEG_INFINITY,
    }
    .clamped();
    assert_eq!(clamped.fit, ImageFit::Contain);
    assert_eq!(clamped.align, (0.0, 0.5));
    assert_eq!(clamped.scale, 3.0);
    assert_eq!(clamped.opacity, 1.0);
}

struct PaintFnHost {
    parent_opacity: f32,
    paint_fn: Rc<dyn Fn(&mut Window)>,
}

impl Render for PaintFnHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let paint_fn = self.paint_fn.clone();
        div().size_full().opacity(self.parent_opacity).child(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    paint_fn(window);
                },
            )
            .size_full(),
        )
    }
}

fn sprites_with_scale(
    cx: &mut gpui::TestAppContext,
    handle: gpui::AnyWindowHandle,
) -> (f32, Vec<gpui::PolychromeSprite>) {
    support::with_window(cx, handle, |window, _| {
        (
            window.scale_factor(),
            window.painted_scene().polychrome_sprites.clone(),
        )
    })
}

#[gpui::test]
fn backdrop_image_opacity_and_viewport_uv_alignment(cx: &mut gpui::TestAppContext) {
    let prepared = Arc::new(
        PreparedImage::prepare(
            RgbaImage::from_pixel(200, 100, Rgba([90, 140, 210, 255])),
            ImagePrepOptions::default(),
        )
        .unwrap(),
    );
    let placement = ImagePlacement::new()
        .with_fit(ImageFit::Cover)
        .with_align(0.25, 0.75)
        .with_scale(1.5)
        .with_opacity(0.4);
    let backdrop = BackdropImage::new(prepared, ImagePlane::Viewport).with_placement(placement);
    let handle = support::open(cx, |_, _| PaintFnHost {
        parent_opacity: 0.5,
        paint_fn: Rc::new(move |window| {
            let viewport = Bounds::new(point(px(0.0), px(0.0)), window.viewport_size());
            let sub = Bounds::new(point(px(140.0), px(100.0)), size(px(280.0), px(200.0)));
            backdrop
                .paint_blurred_rounded(viewport, Corners::default(), window)
                .unwrap();
            backdrop
                .paint_blurred_rounded(sub, Corners::all(px(12.0)), window)
                .unwrap();
        }),
    });

    let (scale, sprites) = sprites_with_scale(cx, handle.into());
    assert_eq!(sprites.len(), 2);
    let full = &sprites[0];
    let sub = &sprites[1];
    assert!((full.opacity - 0.2).abs() < 1e-4);
    assert!((sub.opacity - 0.2).abs() < 1e-4);

    // Sub-surface at (140/700, 100/500) with size (280/700, 200/500) must sample
    // the exact corresponding sub-rect inside the full viewport sprite's atlas tile.
    let expected_x =
        full.tile.bounds.origin.x.0 as f32 + (140.0 / 700.0) * full.tile.bounds.size.width.0 as f32;
    let expected_y = full.tile.bounds.origin.y.0 as f32
        + (100.0 / 500.0) * full.tile.bounds.size.height.0 as f32;
    let expected_w = (280.0 / 700.0) * full.tile.bounds.size.width.0 as f32;
    let expected_h = (200.0 / 500.0) * full.tile.bounds.size.height.0 as f32;
    assert!((sub.tile.bounds.origin.x.0 as f32 - expected_x).abs() <= 1.0);
    assert!((sub.tile.bounds.origin.y.0 as f32 - expected_y).abs() <= 1.0);
    assert!((sub.tile.bounds.size.width.0 as f32 - expected_w).abs() <= 1.0);
    assert!((sub.tile.bounds.size.height.0 as f32 - expected_h).abs() <= 1.0);
    assert_eq!(sub.corner_radii.top_left.as_f32(), 12.0 * scale);
    assert_eq!(sub.corner_radii.bottom_right.as_f32(), 12.0 * scale);
}

#[gpui::test]
fn contain_and_center_only_round_corners_touching_both_adjacent_edges(
    cx: &mut gpui::TestAppContext,
) {
    let wide = Arc::new(
        PreparedImage::prepare(
            RgbaImage::from_pixel(200, 100, Rgba([200, 80, 80, 255])),
            ImagePrepOptions::default(),
        )
        .unwrap(),
    );
    let square = Arc::new(
        PreparedImage::prepare(
            RgbaImage::from_pixel(60, 60, Rgba([80, 200, 80, 255])),
            ImagePrepOptions::default(),
        )
        .unwrap(),
    );
    let handle = support::open(cx, |_, _| PaintFnHost {
        parent_opacity: 1.0,
        paint_fn: Rc::new(move |window| {
            let box_bounds = Bounds::new(point(px(20.0), px(20.0)), size(px(200.0), px(200.0)));
            let corners = Corners::all(px(16.0));
            // 1. Contain centered: does not touch top or bottom -> all corners 0.
            BackdropImage::new(wide.clone(), ImagePlane::Local)
                .with_placement(ImagePlacement::new().with_fit(ImageFit::Contain))
                .paint_original_rounded(box_bounds, corners, window)
                .unwrap();
            // 2. Contain top-aligned: touches top + left + right -> only top corners rounded.
            BackdropImage::new(wide.clone(), ImagePlane::Local)
                .with_placement(
                    ImagePlacement::new()
                        .with_fit(ImageFit::Contain)
                        .with_align(0.5, 0.0),
                )
                .paint_original_rounded(box_bounds, corners, window)
                .unwrap();
            // 3. Center bottom-left: touches only left + bottom -> only bottom_left rounded.
            BackdropImage::new(square.clone(), ImagePlane::Local)
                .with_placement(
                    ImagePlacement::new()
                        .with_fit(ImageFit::Center)
                        .with_align(0.0, 1.0),
                )
                .paint_original_rounded(box_bounds, corners, window)
                .unwrap();
            // 4. Zero opacity emits no sprite.
            BackdropImage::new(square.clone(), ImagePlane::Local)
                .with_placement(ImagePlacement::new().with_opacity(0.0))
                .paint_original_rounded(box_bounds, corners, window)
                .unwrap();
        }),
    });

    let (scale, sprites) = sprites_with_scale(cx, handle.into());
    assert_eq!(sprites.len(), 3);
    assert_eq!(sprites[0].corner_radii.top_left.as_f32(), 0.0);
    assert_eq!(sprites[0].corner_radii.top_right.as_f32(), 0.0);
    assert_eq!(sprites[0].corner_radii.bottom_left.as_f32(), 0.0);
    assert_eq!(sprites[0].corner_radii.bottom_right.as_f32(), 0.0);

    assert_eq!(sprites[1].corner_radii.top_left.as_f32(), 16.0 * scale);
    assert_eq!(sprites[1].corner_radii.top_right.as_f32(), 16.0 * scale);
    assert_eq!(sprites[1].corner_radii.bottom_left.as_f32(), 0.0);
    assert_eq!(sprites[1].corner_radii.bottom_right.as_f32(), 0.0);

    assert_eq!(sprites[2].corner_radii.top_left.as_f32(), 0.0);
    assert_eq!(sprites[2].corner_radii.top_right.as_f32(), 0.0);
    assert_eq!(sprites[2].corner_radii.bottom_left.as_f32(), 16.0 * scale);
    assert_eq!(sprites[2].corner_radii.bottom_right.as_f32(), 0.0);
}

#[gpui::test]
fn tile_mode_enforces_min_edge_max_count_and_content_mask(cx: &mut gpui::TestAppContext) {
    let tiny = Arc::new(
        PreparedImage::prepare(
            RgbaImage::from_pixel(1, 1, Rgba([120, 160, 200, 255])),
            ImagePrepOptions::default(),
        )
        .unwrap(),
    );
    let tiny_a = tiny.clone();
    let small_handle = support::open(cx, |_, _| PaintFnHost {
        parent_opacity: 1.0,
        paint_fn: Rc::new(move |window| {
            let bounds = Bounds::new(point(px(10.0), px(10.0)), size(px(64.0), px(64.0)));
            BackdropImage::new(tiny_a.clone(), ImagePlane::Local)
                .with_placement(
                    ImagePlacement::new()
                        .with_fit(ImageFit::Tile)
                        .with_align(0.0, 0.0),
                )
                .paint_original_rounded(bounds, Corners::all(px(8.0)), window)
                .unwrap();
        }),
    });
    let (scale, small_sprites) = sprites_with_scale(cx, small_handle.into());
    assert_eq!(small_sprites.len(), 16);
    for sprite in &small_sprites {
        assert_eq!(sprite.bounds.size.width.as_f32(), 16.0 * scale);
        assert_eq!(sprite.bounds.size.height.as_f32(), 16.0 * scale);
        assert_eq!(sprite.content_mask.bounds.origin.x.as_f32(), 10.0 * scale);
        assert_eq!(sprite.content_mask.bounds.size.width.as_f32(), 64.0 * scale);
    }
    let rounded_tiles = small_sprites
        .iter()
        .filter(|s| {
            s.corner_radii.top_left.as_f32() > 0.0
                || s.corner_radii.top_right.as_f32() > 0.0
                || s.corner_radii.bottom_left.as_f32() > 0.0
                || s.corner_radii.bottom_right.as_f32() > 0.0
        })
        .count();
    assert_eq!(rounded_tiles, 4);

    let large_handle = support::open(cx, |_, _| PaintFnHost {
        parent_opacity: 1.0,
        paint_fn: Rc::new(move |window| {
            let viewport = Bounds::new(point(px(0.0), px(0.0)), window.viewport_size());
            BackdropImage::new(tiny.clone(), ImagePlane::Viewport)
                .with_placement(ImagePlacement::new().with_fit(ImageFit::Tile))
                .paint_original_rounded(viewport, Corners::default(), window)
                .unwrap();
        }),
    });
    let (large_scale, large_sprites) = sprites_with_scale(cx, large_handle.into());
    assert!(!large_sprites.is_empty());
    assert!(large_sprites.len() <= 256);
    let max_right = large_sprites
        .iter()
        .map(|s| s.bounds.origin.x.as_f32() + s.bounds.size.width.as_f32())
        .fold(0.0_f32, f32::max);
    let max_bottom = large_sprites
        .iter()
        .map(|s| s.bounds.origin.y.as_f32() + s.bounds.size.height.as_f32())
        .fold(0.0_f32, f32::max);
    assert!((max_right - 700.0 * large_scale).abs() <= large_scale);
    assert!((max_bottom - 500.0 * large_scale).abs() <= large_scale);
}

#[gpui::test]
fn backdrop_trait_falls_back_to_opaque_unless_full_coverage_and_opaque(
    cx: &mut gpui::TestAppContext,
) {
    let prepared = Arc::new(
        PreparedImage::new(
            RgbaImage::from_pixel(32, 32, Rgba([160, 120, 70, 255])),
            3.0,
        )
        .unwrap(),
    );
    let frosted_alpha = Material::Frosted
        .resolve(&Theme::default(), BackdropKind::PreparedImage)
        .fill
        .a;

    for (placement, expect_frosted) in [
        (ImagePlacement::new().with_opacity(0.6), false),
        (ImagePlacement::new().with_fit(ImageFit::Contain), false),
        (
            ImagePlacement::new()
                .with_fit(ImageFit::Cover)
                .with_scale(0.5),
            false,
        ),
        (ImagePlacement::new().with_fit(ImageFit::Tile), true),
    ] {
        let backdrop =
            BackdropImage::new(prepared.clone(), ImagePlane::Local).with_placement(placement);
        let handle = support::open(cx, |_, _| MaterialHost {
            theme: Theme::default(),
            backdrop: Rc::new(backdrop),
        });
        let bounds = support::bounds(cx, handle.into(), "surface");
        let (scale, quads) = support::with_window(cx, handle.into(), |window, _| {
            (window.scale_factor(), window.painted_quads())
        });
        let expected_w = f32::from(bounds.size.width) * scale;
        let fills: Vec<_> = quads
            .iter()
            .filter(|q| (q.bounds.size.width.as_f32() - expected_w).abs() < 1.0)
            .collect();
        assert!(!fills.is_empty());
        if expect_frosted {
            assert!(
                fills
                    .iter()
                    .any(|q| (q.background.as_solid().unwrap().a - frosted_alpha).abs() < 0.001)
            );
        } else {
            assert!(
                fills
                    .iter()
                    .all(|q| q.background.as_solid().unwrap().a == 1.0)
            );
        }
    }
}
