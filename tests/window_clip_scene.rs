#![cfg(feature = "test-support")]
use beckon_kit::{WindowConfig, components::Surface, test_support};
use gpui::{
    AppContext, Context, Entity, HeadlessAppContext, IntoElement, Render, StyleRefinement, Window,
    div, prelude::*, px, size,
};
use std::sync::Arc;

struct Cached;
impl Render for Cached {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(gpui::rgb(0xff0000))
            .child(gpui::deferred(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .w(px(600.0))
                    .h(px(600.0))
                    .bg(gpui::rgb(0x00ff00)),
            ))
    }
}
struct Content {
    cached: Entity<Cached>,
}
impl Render for Content {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(gpui::rgb(0x0000ff))
            .child(
                self.cached
                    .clone()
                    .cached(StyleRefinement::default().size_full()),
            )
            .child(
                Surface::new("glass")
                    .frosted()
                    .absolute()
                    .left(px(100.0))
                    .top(px(60.0))
                    .w(px(80.0))
                    .h(px(50.0)),
            )
    }
}

#[cfg(target_os = "linux")]
#[test]
fn window_clip_survives_cached_and_deferred_replay_with_scene_blur() {
    let mut cx = HeadlessAppContext::with_platform(
        gpui_platform::current_platform(true).text_system(),
        Arc::new(()),
        || {
            Ok(Some(Box::new(
                gpui_wgpu::WgpuHeadlessRenderer::new_with_transparency(true)?,
            )))
        },
    );
    let handle = cx.update(|cx| {
        WindowConfig::new("裁剪")
            .size(size(px(320.0), px(220.0)))
            .titlebar(beckon_kit::window::TitlebarMode::None)
            .client_style(|s| s.radius(px(32.0)))
            .open(cx, |_, cx| {
                let cached = cx.new(|_| Cached);
                cx.new(|_| Content { cached })
            })
            .unwrap()
    });
    cx.run_until_parked();
    for _ in 0..3 {
        let pixels = test_support::render_pixels(&mut cx, handle.into());
        let (bounds, scale) = handle
            .read_with(&cx, |root, _| {
                (
                    root.frame_status().geometry.visible,
                    root.frame_status().scale_factor,
                )
            })
            .unwrap();
        let x = (f32::from(bounds.left()) * scale) as u32;
        let y = (f32::from(bounds.top()) * scale) as u32;
        // The outer shadow may contribute alpha, but the deferred green rectangle must not.
        assert!(
            pixels.get_pixel(x, y)[1] < 20,
            "deferred foreground escaped the rounded group"
        );
        let x = (f32::from(bounds.center().x) * scale) as u32;
        let y = (f32::from(bounds.center().y) * scale) as u32;
        assert!(pixels.get_pixel(x, y)[1] > 200);
    }
}

fn headless_gpu_cx() -> gpui::HeadlessAppContext {
    gpui::HeadlessAppContext::with_platform(
        gpui_platform::current_platform(true).text_system(),
        std::sync::Arc::new(()),
        || {
            Ok(Some(Box::new(
                gpui_wgpu::WgpuHeadlessRenderer::new_with_transparency(true)?,
            )))
        },
    )
}

#[test]
fn fast_rounded_clip_coexists_with_backdrop_blur_and_start_rounded_clip_gpu() {
    use beckon_kit::theme::{Appearance, Theme};
    use beckon_kit::window::TitlebarMode;
    use gpui::{Bounds, Corners, Pixels, RoundedClip, canvas, div, prelude::*, px, rgb, size};
    use std::cell::Cell;
    use std::rc::Rc;

    let mut cx = headless_gpu_cx();

    struct NestedScene {
        card_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    }

    impl gpui::Render for NestedScene {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let card_bounds = self.card_bounds.clone();
            div()
                .relative()
                .w(px(160.0))
                .h(px(160.0))
                .child(
                    div()
                        .flex()
                        .size_full()
                        .child(div().w(px(80.0)).h_full().bg(rgb(0xff0000)))
                        .child(div().w(px(80.0)).h_full().bg(rgb(0x00ff00))),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(20.0))
                        .top(px(20.0))
                        .w(px(120.0))
                        .h(px(120.0))
                        .rounded(px(24.0))
                        .overflow_hidden()
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    card_bounds.set(Some(bounds));
                                },
                                |bounds, _, window, _| {
                                    window.paint_backdrop_blur(
                                        bounds,
                                        Corners::all(px(20.0)),
                                        px(10.0),
                                    );
                                    let clip = RoundedClip::new(bounds, Corners::all(px(20.0)));
                                    window.with_rounded_clip(&clip, |window| {
                                        let band = Bounds::new(
                                            bounds.origin,
                                            size(bounds.size.width, px(24.0)),
                                        );
                                        window.paint_quad(gpui::fill(band, rgb(0x0000ff)));
                                    });
                                },
                            )
                            .size_full(),
                        ),
                )
        }
    }

    let card_bounds = Rc::new(Cell::new(None));
    let card_ref = card_bounds.clone();
    let handle = cx.update(|cx| {
        WindowConfig::new("NestedClipBlur")
            .size(size(px(220.0), px(220.0)))
            .titlebar(TitlebarMode::None)
            .theme(Theme::new(Appearance::Dark))
            .open(cx, |_, cx| {
                cx.new(|_| NestedScene {
                    card_bounds: card_ref,
                })
            })
            .unwrap()
    });
    cx.run_until_parked();

    for _ in 0..3 {
        let pixels = test_support::render_pixels(&mut cx, handle.into());
        let bounds = card_bounds.get().expect("card bounds captured");
        let scale = handle
            .read_with(&cx, |root, _| root.frame_status().scale_factor)
            .unwrap();
        let corner_x = (f32::from(bounds.left() + px(2.0)) * scale) as u32;
        let corner_y = (f32::from(bounds.top() + px(2.0)) * scale) as u32;
        let corner = pixels.get_pixel(corner_x, corner_y).0;
        assert!(
            corner[0] > 200 && corner[2] < 30,
            "outer rounded corner must clip both StartRoundedClip blue and blur: {corner:?}"
        );

        let seam_x = (f32::from(bounds.center().x) * scale) as u32;
        let blur_y = (f32::from(bounds.center().y) * scale) as u32;
        let blurred = pixels.get_pixel(seam_x, blur_y).0;
        assert!(
            blurred[0] > 60 && blurred[1] > 60 && blurred[2] < 40,
            "BackdropBlur inside FastRoundedClip must blur red/green seam behind it: {blurred:?}"
        );
    }
}

#[test]
fn scroll_layer_with_backdrop_blur_bypasses_tile_cache_and_stays_live_on_gpu() {
    use beckon_kit::theme::{Appearance, Theme};
    use beckon_kit::window::TitlebarMode;
    use gpui::{
        Bounds, Corners, Pixels, ScrollHandle, canvas, div, point, prelude::*, px, rgb, size,
    };
    use std::cell::Cell;
    use std::rc::Rc;

    let mut cx = headless_gpu_cx();

    struct ScrolledGlass {
        scroll: ScrollHandle,
        viewport_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    }

    impl gpui::Render for ScrolledGlass {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let vp = self.viewport_bounds.clone();
            div()
                .relative()
                .w(px(160.0))
                .h(px(120.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .size_full()
                        .child(
                            div()
                                .flex()
                                .w_full()
                                .h(px(60.0))
                                .child(div().w(px(80.0)).h_full().bg(rgb(0xff0000)))
                                .child(div().w(px(80.0)).h_full().bg(rgb(0x00ff00))),
                        )
                        .child(div().w_full().h(px(60.0)).bg(rgb(0x0000ff)))
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    vp.set(Some(bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
                .child(
                    div()
                        .id("glass-scroller")
                        .absolute()
                        .inset_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .w_full()
                                .h(px(240.0))
                                .child(div().w_full().h(px(60.0)))
                                .child(
                                    div().w_full().h(px(50.0)).child(
                                        canvas(
                                            |_, _, _| {},
                                            |bounds, _, window, _| {
                                                window.paint_backdrop_blur(
                                                    bounds,
                                                    Corners::default(),
                                                    px(10.0),
                                                );
                                            },
                                        )
                                        .size_full(),
                                    ),
                                ),
                        ),
                )
        }
    }

    let scroll = ScrollHandle::new();
    let viewport_bounds = Rc::new(Cell::new(None));
    let scroll_ref = scroll.clone();
    let vp_ref = viewport_bounds.clone();
    let handle = cx.update(|cx| {
        WindowConfig::new("ScrollBarrier")
            .size(size(px(220.0), px(200.0)))
            .titlebar(TitlebarMode::None)
            .theme(Theme::new(Appearance::Dark))
            .open(cx, |_, cx| {
                cx.new(|_| ScrolledGlass {
                    scroll: scroll_ref,
                    viewport_bounds: vp_ref,
                })
            })
            .unwrap()
    });
    cx.run_until_parked();

    let mut before_pixels = None;
    for _ in 0..5 {
        before_pixels = Some(test_support::render_pixels(&mut cx, handle.into()));
    }
    let bounds = viewport_bounds.get().expect("viewport bounds recorded");
    let scale = handle
        .read_with(&cx, |root, _| root.frame_status().scale_factor)
        .unwrap();
    let seam_x = (f32::from(bounds.center().x) * scale) as u32;
    let top_band_y = (f32::from(bounds.top() + px(30.0)) * scale) as u32;

    // Before scroll, the blur card is in the lower blue half, so top_band_y is unblurred.
    let before = before_pixels.unwrap().get_pixel(seam_x, top_band_y).0;
    assert!(
        before[0] < 30 || before[1] < 30,
        "top seam must start unblurred before scroll: {before:?}"
    );

    scroll.set_offset(point(px(0.0), px(-50.0)));
    cx.run_until_parked();

    for _ in 0..2 {
        let after_pixels = test_support::render_pixels(&mut cx, handle.into());
        let after = after_pixels.get_pixel(seam_x, top_band_y).0;
        assert!(
            after[0] > 60 && after[1] > 60 && after[2] < 40,
            "scrolled BackdropBlur must bypass stale tile cache and blur the top red/green seam: {after:?}"
        );
    }
}

#[test]
fn feathered_backdrop_blur_near_client_frame_edge_does_not_sample_csd_shadows() {
    use beckon_kit::theme::{Appearance, Theme};
    use beckon_kit::window::{FrameMode, TitlebarMode};
    use gpui::{Bounds, Corners, Pixels, canvas, div, point, prelude::*, px, rgb, size};
    use std::cell::Cell;
    use std::rc::Rc;

    let mut cx = headless_gpu_cx();

    struct EdgeBlurScene {
        host_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    }

    impl gpui::Render for EdgeBlurScene {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let host_bounds = self.host_bounds.clone();
            div()
                .relative()
                .size_full()
                .overflow_hidden()
                .bg(rgb(0xfafafa))
                .child(
                    canvas(
                        move |bounds, _, _| {
                            host_bounds.set(Some(bounds));
                            bounds
                        },
                        |bounds, _, window, _| {
                            let blur_bounds = Bounds::new(
                                point(bounds.right() - px(96.0), bounds.top() - px(64.0)),
                                size(px(160.0), px(180.0)),
                            );
                            window.paint_backdrop_blur_feathered(
                                blur_bounds,
                                Corners::all(px(22.0)),
                                px(12.0),
                                1.0,
                                px(12.0),
                            );
                        },
                    )
                    .size_full(),
                )
        }
    }

    let host_bounds = Rc::new(Cell::new(None));
    let host_ref = host_bounds.clone();
    let handle = cx.update(|cx| {
        WindowConfig::new("EdgeBlurNoDarkBleed")
            .size(size(px(220.0), px(200.0)))
            .frame(FrameMode::Client)
            .titlebar(TitlebarMode::None)
            .theme(Theme::new(Appearance::Light))
            .open(cx, |_, cx| {
                cx.new(|_| EdgeBlurScene {
                    host_bounds: host_ref,
                })
            })
            .unwrap()
    });
    cx.run_until_parked();

    let pixels = test_support::render_pixels(&mut cx, handle.into());
    let bounds = host_bounds.get().expect("host bounds recorded");
    let scale = handle
        .read_with(&cx, |root, _| root.frame_status().scale_factor)
        .unwrap();
    // Sample 2px inside top edge and 2px inside right edge (away from rounded corners).
    let top_px = pixels
        .get_pixel(
            (f32::from(bounds.right() - px(40.0)) * scale) as u32,
            (f32::from(bounds.top() + px(2.0)) * scale) as u32,
        )
        .0;
    let right_px = pixels
        .get_pixel(
            (f32::from(bounds.right() - px(2.0)) * scale) as u32,
            (f32::from(bounds.top() + px(40.0)) * scale) as u32,
        )
        .0;
    assert!(
        top_px[0] >= 245 && top_px[1] >= 245 && top_px[2] >= 245,
        "top edge must not pull in dark CSD shadow pixels: {top_px:?}"
    );
    assert!(
        right_px[0] >= 245 && right_px[1] >= 245 && right_px[2] >= 245,
        "right edge must not pull in dark CSD shadow pixels: {right_px:?}"
    );
}
