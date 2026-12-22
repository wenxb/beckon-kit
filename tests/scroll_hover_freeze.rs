use std::{cell::RefCell, rc::Rc, time::Duration};

use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollDelta,
    ScrollHandle, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, TouchPhase, UniformListScrollHandle, VisualTestContext, Window, anchored,
    deferred, div, point, px, rgb, uniform_list,
};

struct TipView {
    label: &'static str,
}

impl Render for TipView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let label = self.label;
        div()
            .id(label)
            .debug_selector(move || label.to_owned())
            .child(label)
    }
}

struct ScrollHoverView {
    scroll: ScrollHandle,
    pane_events: Rc<RefCell<Vec<bool>>>,
    floating_events: Rc<RefCell<Vec<bool>>>,
    row_events: Rc<RefCell<Vec<(usize, bool)>>>,
    row_clicks: Rc<RefCell<Vec<usize>>>,
    floating_tip_renders: Rc<RefCell<usize>>,
    row_tip_renders: Rc<RefCell<usize>>,
}

impl Render for ScrollHoverView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pane_events = self.pane_events.clone();
        let floating_events = self.floating_events.clone();
        let row_events = self.row_events.clone();
        let row_clicks = self.row_clicks.clone();
        let floating_tip_renders = self.floating_tip_renders.clone();
        let row_tip_renders = self.row_tip_renders.clone();

        div()
            .id("pane-outer")
            .size_full()
            .relative()
            .on_hover(move |hovered, _, _| pane_events.borrow_mut().push(*hovered))
            .child(
                div()
                    .id("scroller")
                    .w(px(200.0))
                    .h(px(160.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children((0..20).map(move |ix| {
                        let row_events = row_events.clone();
                        let row_clicks = row_clicks.clone();
                        let row_tip_renders = row_tip_renders.clone();
                        let mut row = div()
                            .id(SharedString::from(format!("row-{ix}")))
                            .w_full()
                            .h(px(40.0))
                            .hover(|s| s.bg(rgb(0x3366ff)))
                            .on_hover(move |hovered, _, _| {
                                row_events.borrow_mut().push((ix, *hovered));
                            })
                            .on_click(move |_, _, _| {
                                row_clicks.borrow_mut().push(ix);
                            })
                            .child(format!("Row {ix}"));
                        if ix == 0 {
                            row = row.tooltip(move |_, cx| {
                                *row_tip_renders.borrow_mut() += 1;
                                cx.new(|_| TipView { label: "row-tip" }).into()
                            });
                        }
                        row
                    })),
            )
            .child(deferred(
                anchored().position(point(px(220.0), px(20.0))).child(
                    div()
                        .id("floating-btn")
                        .occlude()
                        .w(px(80.0))
                        .h(px(40.0))
                        .hover(|s| s.bg(rgb(0x22aa66)))
                        .on_hover(move |hovered, _, _| {
                            floating_events.borrow_mut().push(*hovered);
                        })
                        .tooltip(move |_, cx| {
                            *floating_tip_renders.borrow_mut() += 1;
                            cx.new(|_| TipView { label: "float-tip" }).into()
                        })
                        .child("Float"),
                ),
            ))
    }
}

fn refresh_and_park(visual: &mut VisualTestContext) {
    visual.refresh().unwrap();
    visual.run_until_parked();
}

fn send_wheel(visual: &mut VisualTestContext, pos: Point<Pixels>, dy: f32) {
    visual.simulate_event(ScrollEvent {
        position: pos,
        delta: ScrollDelta::Pixels(point(px(0.0), px(dy))),
        modifiers: Default::default(),
        touch_phase: TouchPhase::Moved,
        source: Default::default(),
    });
    visual.run_until_parked();
}

fn make_view(
    scroll: ScrollHandle,
) -> (
    ScrollHoverView,
    Rc<RefCell<Vec<bool>>>,
    Rc<RefCell<Vec<bool>>>,
    Rc<RefCell<Vec<(usize, bool)>>>,
    Rc<RefCell<Vec<usize>>>,
) {
    let pane_events = Rc::new(RefCell::new(Vec::new()));
    let floating_events = Rc::new(RefCell::new(Vec::new()));
    let row_events = Rc::new(RefCell::new(Vec::new()));
    let row_clicks = Rc::new(RefCell::new(Vec::new()));
    let view = ScrollHoverView {
        scroll,
        pane_events: pane_events.clone(),
        floating_events: floating_events.clone(),
        row_events: row_events.clone(),
        row_clicks: row_clicks.clone(),
        floating_tip_renders: Rc::new(RefCell::new(0)),
        row_tip_renders: Rc::new(RefCell::new(0)),
    };
    (view, pane_events, floating_events, row_events, row_clicks)
}

#[gpui::test]
fn scrolling_freezes_only_scrolled_content_without_flickering_outer_or_floating_hover(
    cx: &mut TestAppContext,
) {
    let scroll = ScrollHandle::new();
    let (view, pane_events, floating_events, row_events, row_clicks) = make_view(scroll);

    let window = cx.add_window(|_, _| view);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    refresh_and_park(&mut visual);

    // 1. Hover floating overlay and scroll wheel over it (nothing scrolls): zero flicker.
    let float_pos = point(px(250.0), px(40.0));
    visual.simulate_mouse_move(float_pos, None, Default::default());
    visual.run_until_parked();
    assert_eq!(&*floating_events.borrow(), &[true]);

    send_wheel(&mut visual, float_pos, -40.0);
    refresh_and_park(&mut visual);
    assert_eq!(
        &*floating_events.borrow(),
        &[true],
        "floating button must not lose hover when nothing scrolled"
    );

    // 2. Hover row-0 inside scroller; ancestor pane-outer and row-0 become hovered.
    let list_pos = point(px(50.0), px(20.0));
    visual.simulate_mouse_move(list_pos, None, Default::default());
    visual.run_until_parked();
    pane_events.borrow_mut().clear();
    row_events.borrow_mut().clear();

    // 3. Scroll down past row-0, row-1, row-2 while pointer stays stationary.
    send_wheel(&mut visual, list_pos, -40.0);
    refresh_and_park(&mut visual);
    send_wheel(&mut visual, list_pos, -40.0);
    refresh_and_park(&mut visual);

    assert!(
        pane_events.borrow().is_empty(),
        "ancestor pane-outer must stay hovered during inner scroll, got {:?}",
        pane_events.borrow()
    );
    assert!(
        !row_events.borrow().iter().any(|(_, hov)| *hov),
        "rows passing under stationary pointer must not flash hover=true, got {:?}",
        row_events.borrow()
    );

    // 4. Waiting > 200ms without moving the pointer must NOT bounce hover back on.
    visual
        .background_executor
        .advance_clock(Duration::from_millis(250));
    refresh_and_park(&mut visual);
    assert!(
        !row_events.borrow().iter().any(|(_, hov)| *hov),
        "stationary pointer must stay suppressed without 100ms timer bounce, got {:?}",
        row_events.borrow()
    );

    // 5. Clicking under the stationary pointer right after scroll still hits row-2 immediately.
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: list_pos,
        modifiers: Default::default(),
        click_count: 1,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: list_pos,
        modifiers: Default::default(),
        click_count: 1,
    });
    visual.run_until_parked();
    assert_eq!(&*row_clicks.borrow(), &[2]);

    // 6. Real pointer movement unfreezes hover immediately onto row-2.
    row_events.borrow_mut().clear();
    visual.simulate_event(MouseMoveEvent {
        position: point(px(52.0), px(22.0)),
        pressed_button: None,
        modifiers: Default::default(),
    });
    visual.run_until_parked();
    assert!(
        row_events.borrow().contains(&(2, true)),
        "moving pointer must resume hover on row-2, got {:?}",
        row_events.borrow()
    );
}

#[gpui::test]
fn boundary_wheel_does_not_freeze_hover_or_overshoot(cx: &mut TestAppContext) {
    let scroll = ScrollHandle::new();
    let (view, _, _, row_events, _) = make_view(scroll.clone());

    let window = cx.add_window(|_, _| view);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    refresh_and_park(&mut visual);

    let list_pos = point(px(50.0), px(20.0));
    visual.simulate_mouse_move(list_pos, None, Default::default());
    visual.run_until_parked();
    row_events.borrow_mut().clear();

    // At top (offset.y == 0), scrolling further UP is clamped immediately and must not drop hover.
    send_wheel(&mut visual, list_pos, 40.0);
    assert_eq!(scroll.offset().y, px(0.0));
    refresh_and_park(&mut visual);
    assert!(
        row_events.borrow().is_empty(),
        "boundary no-op wheel must not drop row-0 hover, got {:?}",
        row_events.borrow()
    );
}

#[gpui::test]
fn smooth_scroll_programmatic_offset_steps_keep_hover_suppressed_until_pointer_moves(
    cx: &mut TestAppContext,
) {
    let scroll = ScrollHandle::new();
    let (view, _, _, row_events, _) = make_view(scroll.clone());

    let window = cx.add_window(|_, _| view);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    refresh_and_park(&mut visual);

    let list_pos = point(px(50.0), px(20.0));
    visual.simulate_mouse_move(list_pos, None, Default::default());
    visual.run_until_parked();
    row_events.borrow_mut().clear();

    // Start a wheel impulse, then advance offset smoothly over several frames (like WheelGlide).
    send_wheel(&mut visual, list_pos, -10.0);
    for step in 1..=6 {
        scroll.set_offset(point(px(0.0), px(-(step as f32) * 25.0)));
        refresh_and_park(&mut visual);
    }
    assert!(
        !row_events.borrow().iter().any(|(_, hov)| *hov),
        "smooth-scroll glide frames must not flash hover on passing rows, got {:?}",
        row_events.borrow()
    );
}

#[gpui::test]
fn tooltip_outside_scroller_survives_wheel_while_scrolled_tooltip_clears(cx: &mut TestAppContext) {
    let scroll = ScrollHandle::new();
    let (view, _, _, _, _) = make_view(scroll);

    let window = cx.add_window(|_, _| view);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    refresh_and_park(&mut visual);

    // Hover floating button until its tooltip appears.
    let float_pos = point(px(250.0), px(40.0));
    visual.simulate_mouse_move(float_pos, None, Default::default());
    visual
        .background_executor
        .advance_clock(Duration::from_millis(600));
    refresh_and_park(&mut visual);
    assert!(
        visual.debug_bounds("float-tip").is_some(),
        "floating tooltip should appear after hover delay"
    );

    // Wheel over the non-scrollable floating button must NOT clear its tooltip.
    send_wheel(&mut visual, float_pos, -40.0);
    refresh_and_park(&mut visual);
    assert!(
        visual.debug_bounds("float-tip").is_some(),
        "floating tooltip must survive wheel when its surface did not scroll"
    );

    // Now hover row-0 inside scroller until its tooltip appears, then scroll scroller.
    let list_pos = point(px(50.0), px(20.0));
    visual.simulate_mouse_move(list_pos, None, Default::default());
    visual
        .background_executor
        .advance_clock(Duration::from_millis(600));
    refresh_and_park(&mut visual);
    assert!(
        visual.debug_bounds("row-tip").is_some(),
        "row-0 tooltip should appear after hover delay"
    );

    send_wheel(&mut visual, list_pos, -15.0);
    refresh_and_park(&mut visual);
    assert!(
        visual.debug_bounds("row-tip").is_none(),
        "tooltip on scrolled row must clear when its container scrolls"
    );
}

struct VirtualListView {
    scroll: UniformListScrollHandle,
    row_events: Rc<RefCell<Vec<(usize, bool)>>>,
}

impl Render for VirtualListView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let row_events = self.row_events.clone();
        div().size_full().child(
            uniform_list("vlist", 100, move |range, _, _| {
                let row_events = row_events.clone();
                range
                    .map(|ix| {
                        let row_events = row_events.clone();
                        div()
                            .id(SharedString::from(format!("vrow-{ix}")))
                            .w(px(200.0))
                            .h(px(30.0))
                            .on_hover(move |hovered, _, _| {
                                row_events.borrow_mut().push((ix, *hovered));
                            })
                            .child(format!("Item {ix}"))
                    })
                    .collect()
            })
            .size_full()
            .track_scroll(&self.scroll),
        )
    }
}

#[gpui::test]
fn virtualized_row_scrolled_out_of_viewport_releases_hover(cx: &mut TestAppContext) {
    let row_events = Rc::new(RefCell::new(Vec::new()));
    let scroll = UniformListScrollHandle::new();

    let window = cx.add_window(|_, _| VirtualListView {
        scroll: scroll.clone(),
        row_events: row_events.clone(),
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    refresh_and_park(&mut visual);

    let pos = point(px(40.0), px(15.0));
    visual.simulate_mouse_move(pos, None, Default::default());
    visual.run_until_parked();
    assert!(
        row_events.borrow().contains(&(0, true)),
        "row 0 should be hovered before scroll"
    );
    row_events.borrow_mut().clear();

    // Jump far down so row 0 is completely unmounted from the virtualized window.
    send_wheel(&mut visual, pos, -1200.0);
    refresh_and_park(&mut visual);

    assert!(
        row_events.borrow().contains(&(0, false)),
        "virtualized row 0 scrolled out of view must receive on_hover(false), got {:?}",
        row_events.borrow()
    );
    assert!(
        !row_events.borrow().iter().any(|(_, hov)| *hov),
        "rows entering under stationary pointer must not flash hover=true, got {:?}",
        row_events.borrow()
    );
}
