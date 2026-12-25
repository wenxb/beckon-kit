mod support;

use std::borrow::Cow;

use beckon_kit::{
    Root,
    components::{Button, Popover, PopoverAlign, PopoverSide},
    overlay::{
        FocusRestore, OverlayAlign, OverlayPlacement, OverlaySide, SubmenuCorridor,
        is_in_submenu_corridor, resolve_overlay_bounds,
    },
    window::capture_region_image,
};
use gpui::{
    Bounds, Context, DevicePixels, Entity, FocusHandle, IntoElement, Render, TestAppContext,
    Window, div, point, prelude::*, px, size,
};

struct PopoverHost {
    open: bool,
    frosted: bool,
    explicit_anchor: Option<Bounds<gpui::Pixels>>,
    close_count: usize,
    trigger_focus: FocusHandle,
    other_focus: FocusHandle,
}

impl Render for PopoverHost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut popover = Popover::new("test-popover", self.open)
            .label("Test Popover")
            .side(PopoverSide::Bottom)
            .align(PopoverAlign::Start)
            .w(px(180.0))
            .h(px(96.0))
            .on_close(cx.listener(|host, _, _, cx| {
                host.open = false;
                host.close_count += 1;
                cx.notify();
            }))
            .child(div().id("popover-body").child("Anchored overlay content"));

        if self.frosted {
            popover = popover.frosted();
        }

        if let Some(anchor) = self.explicit_anchor {
            popover = popover.anchor_bounds(anchor);
        } else {
            popover = popover.trigger(
                Button::new("popover-trigger", "Open Popover")
                    .focus_handle(&self.trigger_focus)
                    .on_click(cx.listener(|host, _, _, cx| {
                        host.open = !host.open;
                        cx.notify();
                    })),
            );
        }

        Root::new("popover-root").child(
            div()
                .size_full()
                .p(px(24.0))
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.0))
                        .child(popover)
                        .child(
                            Button::new("other-button", "Other").focus_handle(&self.other_focus),
                        ),
                )
                .child(
                    div()
                        .id("outside-target")
                        .w(px(120.0))
                        .h(px(48.0))
                        .child("Outside"),
                ),
        )
    }
}

fn open_host(
    cx: &mut TestAppContext,
    explicit_anchor: Option<Bounds<gpui::Pixels>>,
) -> (gpui::AnyWindowHandle, Entity<PopoverHost>) {
    let window = support::open(cx, |_, cx| PopoverHost {
        open: false,
        frosted: false,
        explicit_anchor,
        close_count: 0,
        trigger_focus: cx.focus_handle(),
        other_focus: cx.focus_handle(),
    });
    let host = window.root(cx).unwrap();
    (window.into(), host)
}

#[gpui::test]
fn register_fonts_works_from_crate_root_and_platform_module(cx: &mut TestAppContext) {
    cx.update(|cx| {
        beckon_kit::register_fonts(cx, std::iter::empty()).expect("empty font list succeeds");
        beckon_kit::register_fonts(
            cx,
            [
                Cow::Borrowed(&b"synthetic-font-a"[..]),
                Cow::Owned(vec![0_u8, 1, 2, 3]),
            ],
        )
        .expect("noop text system accepts font slices");

        #[cfg(feature = "platform")]
        {
            beckon_kit::platform::register_fonts(cx, std::iter::empty())
                .expect("platform::register_fonts re-export succeeds");
            let _bootstrap: fn() -> gpui::Application = beckon_kit::platform::application;
        }
    });
}

#[gpui::test]
fn resolve_overlay_bounds_flips_all_four_sides_and_clamps_to_viewport_margin(
    _cx: &mut TestAppContext,
) {
    let viewport = size(px(800.0), px(600.0));
    let popup = size(px(200.0), px(140.0));

    // 1. Bottom -> Top flip when overflowing bottom edge.
    let near_bottom = Bounds::new(point(px(120.0), px(520.0)), size(px(100.0), px(32.0)));
    let resolved = resolve_overlay_bounds(
        near_bottom,
        popup,
        viewport,
        OverlayPlacement::default()
            .side(OverlaySide::Bottom)
            .align(OverlayAlign::Start),
    );
    assert_eq!(resolved.side, OverlaySide::Top);
    assert_eq!(resolved.bounds.origin, point(px(120.0), px(376.0)));

    // 2. Top -> Bottom flip when overflowing top edge.
    let near_top = Bounds::new(point(px(120.0), px(20.0)), size(px(100.0), px(32.0)));
    let resolved = resolve_overlay_bounds(
        near_top,
        popup,
        viewport,
        OverlayPlacement::default()
            .side(OverlaySide::Top)
            .align(OverlayAlign::Center),
    );
    assert_eq!(resolved.side, OverlaySide::Bottom);
    assert_eq!(resolved.bounds.origin, point(px(70.0), px(56.0)));

    // 3. Right -> Left flip with negative submenu overlap.
    let near_right = Bounds::new(point(px(660.0), px(180.0)), size(px(110.0), px(28.0)));
    let resolved = resolve_overlay_bounds(
        near_right,
        popup,
        viewport,
        OverlayPlacement::default()
            .side(OverlaySide::Right)
            .align(OverlayAlign::Start)
            .gap(px(-3.0)),
    );
    assert_eq!(resolved.side, OverlaySide::Left);
    assert_eq!(resolved.bounds.origin, point(px(463.0), px(180.0)));

    // 4. Left -> Right flip when overflowing left edge.
    let near_left = Bounds::new(point(px(24.0), px(240.0)), size(px(90.0), px(28.0)));
    let resolved = resolve_overlay_bounds(
        near_left,
        popup,
        viewport,
        OverlayPlacement::default()
            .side(OverlaySide::Left)
            .align(OverlayAlign::End),
    );
    assert_eq!(resolved.side, OverlaySide::Right);
    assert_eq!(resolved.bounds.origin, point(px(118.0), px(128.0)));

    // 5. Margin clamping when flip is disabled or cross-axis overflows.
    let corner_trigger = Bounds::new(point(px(740.0), px(540.0)), size(px(50.0), px(30.0)));
    let clamped = resolve_overlay_bounds(
        corner_trigger,
        popup,
        viewport,
        OverlayPlacement::default()
            .side(OverlaySide::Bottom)
            .viewport_margin(px(12.0))
            .flip(false),
    );
    assert_eq!(clamped.side, OverlaySide::Bottom);
    assert_eq!(clamped.bounds.origin, point(px(588.0), px(448.0)));
}

#[gpui::test]
fn submenu_corridor_keeps_diagonal_and_overlap_paths_alive(_cx: &mut TestAppContext) {
    let row = Bounds::new(point(px(40.0), px(100.0)), size(px(180.0), px(28.0)));
    let submenu = Bounds::new(point(px(217.0), px(92.0)), size(px(180.0), px(200.0)));
    let corridor = SubmenuCorridor::new(row, submenu, OverlaySide::Right);

    assert!(corridor.contains(point(px(80.0), px(114.0))));
    assert!(corridor.contains(point(px(219.0), px(90.0))));
    assert!(is_in_submenu_corridor(
        point(px(185.0), px(165.0)),
        row,
        submenu,
        OverlaySide::Right,
    ));

    // Straight vertical move onto a sibling row on the left side exits the corridor.
    assert!(!corridor.contains(point(px(65.0), px(145.0))));
    assert!(!corridor.contains(point(px(20.0), px(114.0))));

    // Left, Bottom and Top corridors behave symmetrically.
    let left_sub = Bounds::new(point(px(0.0), px(92.0)), size(px(42.0), px(180.0)));
    assert!(is_in_submenu_corridor(
        point(px(70.0), px(155.0)),
        row,
        left_sub,
        OverlaySide::Left,
    ));
    let bottom_sub = Bounds::new(point(px(40.0), px(132.0)), size(px(240.0), px(140.0)));
    assert!(is_in_submenu_corridor(
        point(px(230.0), px(130.0)),
        row,
        bottom_sub,
        OverlaySide::Bottom,
    ));
    let top_sub = Bounds::new(point(px(40.0), px(0.0)), size(px(240.0), px(96.0)));
    assert!(is_in_submenu_corridor(
        point(px(230.0), px(98.0)),
        row,
        top_sub,
        OverlaySide::Top,
    ));
}

#[gpui::test]
fn popover_escape_and_outside_click_close_and_restore_exact_trigger_focus(cx: &mut TestAppContext) {
    let (window, host) = open_host(cx, None);

    // Open via trigger click -> trigger had focus prior to opening.
    support::click(cx, window, "popover-trigger");
    assert!(host.read_with(cx, |h, _| h.open));
    let trigger_bounds = support::bounds(cx, window, "popover-trigger");
    let popup_bounds = support::bounds(cx, window, "test-popover");
    assert_eq!(popup_bounds.left(), trigger_bounds.left());
    assert_eq!(popup_bounds.top(), trigger_bounds.bottom() + px(4.0));

    // Dismiss via Escape -> closes and restores exact FocusHandle to trigger.
    support::press(cx, window, "escape");
    assert!(!host.read_with(cx, |h, _| h.open));
    assert_eq!(host.read_with(cx, |h, _| h.close_count), 1);
    let restored_after_escape = support::with_window(cx, window, |window, cx| {
        host.read(cx).trigger_focus.is_focused(window)
    });
    assert!(
        restored_after_escape,
        "Escape dismissal must restore keyboard focus to trigger"
    );

    // Re-open, then dismiss via outside click on non-focusable area -> closes & restores trigger focus.
    support::click(cx, window, "popover-trigger");
    assert!(host.read_with(cx, |h, _| h.open));
    let outside_pos = point(px(420.0), px(420.0));
    support::mouse_down(cx, window, outside_pos);
    support::mouse_up(cx, window, outside_pos);
    assert!(!host.read_with(cx, |h, _| h.open));
    assert_eq!(host.read_with(cx, |h, _| h.close_count), 2);
    let restored_after_outside = support::with_window(cx, window, |window, cx| {
        host.read(cx).trigger_focus.is_focused(window)
    });
    assert!(
        restored_after_outside,
        "Outside click dismissal must restore keyboard focus to trigger"
    );
}

#[gpui::test]
fn popover_supports_explicit_anchor_frosted_surface_and_focus_restore_clear(
    cx: &mut TestAppContext,
) {
    let anchor = Bounds::new(point(px(200.0), px(480.0)), size(px(80.0), px(24.0)));
    let (window, host) = open_host(cx, Some(anchor));
    cx.simulate_backdrop_blur_support(window, true);
    support::frame(cx, window);

    // Focus `other-button`, then programmatically open explicit-anchor frosted popover.
    support::with_window(cx, window, |window, cx| {
        let other = host.read(cx).other_focus.clone();
        other.focus(window, cx);
    });
    host.update(cx, |host, cx| {
        host.frosted = true;
        host.open = true;
        cx.notify();
    });
    support::frame(cx, window);

    // Viewport is 800x600 in support::open; anchor at y=480 with h=96 fits or flips cleanly,
    // and frosted surface emits a real BackdropBlur primitive.
    let popup_bounds = support::bounds(cx, window, "test-popover");
    assert_eq!(popup_bounds.left(), px(200.0));
    let blurs = support::with_window(cx, window, |window, _| window.painted_backdrop_blurs());
    assert_eq!(blurs.len(), 1);

    // Escape restores focus back to `other_focus`, and FocusRestore::clear drops saved handle.
    support::press(cx, window, "escape");
    let other_focused = support::with_window(cx, window, |window, cx| {
        let mut manual = FocusRestore::new();
        manual.capture(window, cx);
        assert!(manual.is_captured());
        manual.clear();
        assert!(!manual.is_captured());
        host.read(cx).other_focus.is_focused(window)
    });
    assert!(other_focused);

    // Without a GPU renderer on TestWindow, capture_region_image cleanly returns Ok(None).
    let none_snapshot = support::with_window(cx, window, |window, _| {
        capture_region_image(
            window,
            Bounds::new(point(px(0.0), px(0.0)), size(px(100.0), px(80.0))),
            size(DevicePixels(64), DevicePixels(48)),
        )
    })
    .expect("snapshot without headless GPU should not error");
    assert!(none_snapshot.is_none());
}

#[gpui::test]
fn popover_content_with_is_lazy_while_closed_and_evaluates_when_mounted(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc};

    struct LazyHost {
        open: bool,
        keep_mounted: bool,
        builds: Rc<Cell<usize>>,
    }

    impl Render for LazyHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let builds = self.builds.clone();
            Root::new("lazy-root").child(
                Popover::new("lazy-popover", self.open)
                    .keep_mounted(self.keep_mounted)
                    .anchor_bounds(Bounds::new(
                        point(px(40.0), px(40.0)),
                        size(px(80.0), px(28.0)),
                    ))
                    .content_with(move |_, _| {
                        builds.set(builds.get() + 1);
                        div().id("lazy-body").child("Built lazily")
                    }),
            )
        }
    }

    let builds = Rc::new(Cell::new(0usize));
    let window = support::open(cx, |_, _| LazyHost {
        open: false,
        keep_mounted: false,
        builds: builds.clone(),
    });
    let host = window.root(cx).unwrap();
    let window: gpui::AnyWindowHandle = window.into();

    // Closed without keep_mounted: closure must never execute across repeated renders.
    support::frame(cx, window);
    support::frame(cx, window);
    assert_eq!(builds.get(), 0);

    // Opening evaluates the lazy builder.
    host.update(cx, |h, cx| {
        h.open = true;
        cx.notify();
    });
    support::frame(cx, window);
    let after_open = builds.get();
    assert!(after_open > 0);

    // Closing with keep_mounted(true) still mounts content (e.g. exit animations).
    host.update(cx, |h, cx| {
        h.open = false;
        h.keep_mounted = true;
        cx.notify();
    });
    support::frame(cx, window);
    let after_keep = builds.get();
    assert!(after_keep > after_open);

    // Settled closed (`keep_mounted == false`) skips building again.
    host.update(cx, |h, cx| {
        h.keep_mounted = false;
        cx.notify();
    });
    support::frame(cx, window);
    let settled = builds.get();
    support::frame(cx, window);
    support::frame(cx, window);
    assert_eq!(builds.get(), settled);
}

#[cfg(all(target_os = "linux", feature = "test-support"))]
mod gpu_snapshot {
    use std::sync::Arc;

    use beckon_kit::{test_support, window::capture_region_image};
    use gpui::{
        AppContext, Bounds, Context, DevicePixels, HeadlessAppContext, ImageSource, IntoElement,
        Render, RenderImage, Window, div, img, point, prelude::*, px, rgb, size,
    };

    struct QuadrantScene {
        captured: Option<Arc<RenderImage>>,
    }

    impl Render for QuadrantScene {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            if let Some(captured) = &self.captured {
                return div().size_full().child(
                    img(ImageSource::Render(captured.clone()))
                        .w(px(328.0))
                        .h(px(138.0)),
                );
            }
            div()
                .size_full()
                .flex()
                .child(div().w(px(200.0)).h_full().bg(rgb(0xff0000)))
                .child(div().w(px(200.0)).h_full().bg(rgb(0x0000ff)))
        }
    }

    #[test]
    fn capture_region_image_crops_downsamples_and_swaps_bgra_for_render_image() {
        let mut cx = HeadlessAppContext::with_platform(
            beckon_kit::platform::current_platform(true).text_system(),
            Arc::new(()),
            beckon_kit::platform::current_headless_renderer,
        );
        cx.update(beckon_kit::init);
        let handle = cx
            .open_window(size(px(400.0), px(240.0)), |_, cx| {
                cx.new(|_| QuadrantScene { captured: None })
            })
            .expect("open headless GPU window");
        let window: gpui::AnyWindowHandle = handle.into();
        test_support::render(&mut cx, window);

        let target = size(DevicePixels(328), DevicePixels(138));
        let red_region = Bounds::new(point(px(16.0), px(16.0)), size(px(160.0), px(120.0)));
        let snapshot = cx
            .update_window(window, |_, window, _| {
                capture_region_image(window, red_region, target)
            })
            .expect("update window")
            .expect("capture region succeeds")
            .expect("GPU headless window yields RenderImage");

        assert_eq!(snapshot.size(0), target);
        let raw_bgra = snapshot.as_bytes(0).expect("frame 0 bytes");
        assert_eq!(raw_bgra.len(), 328 * 138 * 4);
        // Pure red (R=255, G=0, B=0, A=255) stored in GPUI's BGRA RenderImage layout:
        assert_eq!(&raw_bgra[0..4], &[0, 0, 255, 255]);

        // Round-trip through GPUI's WGPU image shader to verify displayed color is pure red.
        let root = handle.root(&mut cx).unwrap();
        root.update(&mut cx, |scene, cx| {
            scene.captured = Some(snapshot);
            cx.notify();
        });
        test_support::render(&mut cx, window);
        let readback = test_support::render_pixels(&mut cx, window);
        let sample = readback.get_pixel(64, 48).0;
        assert!(
            sample[0] >= 250 && sample[1] <= 5 && sample[2] <= 5 && sample[3] == 255,
            "expected rendered thumbnail to display red RGBA, got {sample:?}"
        );
    }
}
