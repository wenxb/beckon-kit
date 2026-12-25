mod support;

use beckon_kit::{
    Root,
    components::{TextField, TextFieldEvent, TextFieldVariant},
};
use gpui::{Context, Entity, EntityInputHandler, IntoElement, Render, Window, div, prelude::*, px};

struct FieldHost {
    input: Entity<TextField>,
    events: Vec<TextFieldEvent>,
}

impl Render for FieldHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Root::new("root").child(div().p(px(20.0)).w(px(260.0)).child(self.input.clone()))
    }
}

fn fixture(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::AnyWindowHandle,
    gpui::Entity<FieldHost>,
    Entity<TextField>,
) {
    let window = support::open(cx, |_, cx| {
        let input = cx.new(|cx| TextField::new("input", "Search", cx));
        cx.subscribe(
            &input,
            |host: &mut FieldHost, _, event: &TextFieldEvent, _| host.events.push(event.clone()),
        )
        .detach();
        FieldHost {
            input,
            events: Vec::new(),
        }
    });
    let host = window.root(cx).unwrap();
    let input = host.read_with(cx, |host, _| host.input.clone());
    support::click(cx, window.into(), "input");
    (window.into(), host, input)
}

#[gpui::test]
fn masking_hides_accessible_value_and_blocks_clipboard_export(cx: &mut gpui::TestAppContext) {
    let (window, _, input) = fixture(cx);
    input.update(cx, |field, cx| {
        field.set_masked(true, cx);
        field.set_value("文🦀e\u{301}", cx);
    });
    support::frame(cx, window);
    support::with_window(cx, window, |window, _| {
        let field = gpui::test::observation::find(window, &[], &"input".into()).unwrap();
        assert_eq!(field.role(), gpui::Role::PasswordInput);
        assert_eq!(field.value(), Some("•••"));
    });
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    support::press(cx, window, &format!("{modifier}-a"));
    support::press(cx, window, &format!("{modifier}-c"));
    assert!(cx.read_from_clipboard().is_none());
    support::press(cx, window, &format!("{modifier}-x"));
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "文🦀e\u{301}"
    );
    cx.simulate_input(window, "new");
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "new"
    );
}

#[gpui::test]
fn plain_and_style_overrides_change_layout_without_changing_editing(cx: &mut gpui::TestAppContext) {
    let (window, _, input) = fixture(cx);
    let original = support::bounds(cx, window, "input");
    input.update(cx, |field, cx| {
        field.set_variant(TextFieldVariant::Plain, cx);
        field.set_style(
            gpui::StyleRefinement::default()
                .text_size(px(24.0))
                .line_height(gpui::relative(1.25)),
            cx,
        );
    });
    support::frame(cx, window);
    let plain = support::bounds(cx, window, "input");
    assert_eq!(plain.size.height, px(30.0));
    cx.simulate_input(window, "hello");
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "hello"
    );
    input.update(cx, |field, cx| {
        field.set_variant(TextFieldVariant::Outline, cx);
        field.set_style(gpui::StyleRefinement::default(), cx);
    });
    support::frame(cx, window);
    assert_eq!(
        support::bounds(cx, window, "input").size.height,
        original.size.height
    );
}

#[gpui::test]
fn native_input_unicode_deletion_clipboard_and_undo_work_through_the_window(
    cx: &mut gpui::TestAppContext,
) {
    let (window, _, input) = fixture(cx);
    cx.simulate_input(window, "你好🦀e\u{301}");
    support::frame(cx, window);
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "你好🦀e\u{301}"
    );
    support::press(cx, window, "backspace");
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "你好🦀"
    );
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    support::press(cx, window, &format!("{modifier}-a"));
    support::press(cx, window, &format!("{modifier}-c"));
    assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "你好🦀");
    support::press(cx, window, &format!("{modifier}-x"));
    assert_eq!(input.read_with(cx, |field, _| field.value().to_owned()), "");
    support::press(cx, window, &format!("{modifier}-v"));
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "你好🦀"
    );
    support::press(cx, window, &format!("{modifier}-z"));
    assert_eq!(input.read_with(cx, |field, _| field.value().to_owned()), "");
    support::press(cx, window, &format!("{modifier}-shift-z"));
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "你好🦀"
    );
}

#[gpui::test]
fn ime_preedit_commits_one_edit_and_enter_does_not_submit_during_composition(
    cx: &mut gpui::TestAppContext,
) {
    let (window, host, input) = fixture(cx);
    support::with_window(cx, window, |window, cx| {
        input.update(cx, |field, cx| {
            field.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
            assert_eq!(field.marked_text_range(window, cx), Some(0..2));
        })
    });
    support::frame(cx, window);
    support::press(cx, window, "enter");
    assert!(
        host.read_with(cx, |host, _| host.events.clone())
            .iter()
            .all(|event| !matches!(event, TextFieldEvent::Submitted(_)))
    );
    support::with_window(cx, window, |window, cx| {
        input.update(cx, |field, cx| {
            field.replace_and_mark_text_in_range(None, "你好", Some(2..2), window, cx);
            field.replace_text_in_range(None, "你好", window, cx);
        })
    });
    support::frame(cx, window);
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "你好"
    );
    assert!(!input.read_with(cx, |field, _| field.is_composing()));
    assert!(
        host.read_with(cx, |host, _| host.events.clone())
            .iter()
            .any(|event| matches!(
                event,
                TextFieldEvent::Changed {
                    composing: true,
                    ..
                }
            ))
    );
    support::press(cx, window, "enter");
    assert!(
        host.read_with(cx, |host, _| host.events.clone())
            .contains(&TextFieldEvent::Submitted("你好".into()))
    );
    let undo = if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    };
    support::press(cx, window, undo);
    assert_eq!(input.read_with(cx, |field, _| field.value().to_owned()), "");
}

#[gpui::test]
fn utf16_selection_and_candidate_bounds_are_valid_after_horizontal_scroll(
    cx: &mut gpui::TestAppContext,
) {
    let (window, _, input) = fixture(cx);
    input.update(cx, |field, cx| {
        field.set_value(
            "文🦀abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz",
            cx,
        )
    });
    support::frame(cx, window);
    support::with_window(cx, window, |window, cx| {
        input.update(cx, |field, cx| {
            let length = field.value().encode_utf16().count();
            let bounds = field
                .bounds_for_range(length..length, Default::default(), window, cx)
                .unwrap();
            assert!(bounds.size.width >= px(1.0));
            assert!(bounds.left() >= px(20.0) && bounds.right() <= px(260.0));
            let mut adjusted = None;
            assert_eq!(
                field
                    .text_for_range(2..3, &mut adjusted, window, cx)
                    .unwrap(),
                "🦀"
            );
            assert_eq!(adjusted, Some(1..3));
            field.set_selected_text_range(1..3, window, cx);
            assert_eq!(field.selected_range_utf16(), 1..3);
        })
    });
    support::frame(cx, window);
    support::press(cx, window, "backspace");
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "文abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz"
    );
}

#[gpui::test]
fn ime_anchor_stays_at_viewport_top_when_a_line_does_not_fit(cx: &mut gpui::TestAppContext) {
    let (window, _, input) = fixture(cx);
    for multiline in [false, true] {
        input.update(cx, |field, cx| {
            field.set_multiline(multiline, cx);
            field.set_value("文🦀", cx);
            field.set_style(gpui::StyleRefinement::default().flex_col().h(px(12.0)), cx);
        });
        support::frame(cx, window);
        let viewport = support::bounds(cx, window, "input");
        support::with_window(cx, window, |window, cx| {
            input.update(cx, |field, cx| {
                let length = field.value().encode_utf16().count();
                let caret = field
                    .bounds_for_range(length..length, Default::default(), window, cx)
                    .unwrap();
                assert!(caret.size.height > viewport.size.height);
                assert!(caret.top() >= viewport.top() && caret.top() < viewport.bottom());
                assert_eq!(
                    field.character_index_for_point(caret.origin, window, cx),
                    Some(length)
                );
            });
        });
    }
}

#[gpui::test]
fn read_only_and_disabled_fields_reject_editing_but_read_only_allows_copy(
    cx: &mut gpui::TestAppContext,
) {
    let (window, host, input) = fixture(cx);
    input.update(cx, |field, cx| {
        field.set_value("protected", cx);
        field.set_read_only(true, cx);
    });
    support::frame(cx, window);
    cx.simulate_input(window, "x");
    support::press(cx, window, "backspace");
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "protected"
    );
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    support::press(cx, window, &format!("{modifier}-a"));
    support::press(cx, window, &format!("{modifier}-c"));
    assert_eq!(
        cx.read_from_clipboard().unwrap().text().unwrap(),
        "protected"
    );
    input.update(cx, |field, cx| {
        field.set_read_only(false, cx);
        field.set_disabled(true, cx);
    });
    support::frame(cx, window);
    support::with_window(cx, window, |window, cx| {
        input.update(cx, |field, cx| {
            field.replace_text_in_range(None, "bad", window, cx);
            field.replace_and_mark_text_in_range(None, "bad", None, window, cx);
        })
    });
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "protected"
    );
    assert!(
        host.read_with(cx, |host, _| host.events.clone()).is_empty(),
        "programmatic values do not emit user changes"
    );
}

#[gpui::test]
fn user_selection_and_placeholder_do_not_replace_the_value(cx: &mut gpui::TestAppContext) {
    let (window, _, input) = fixture(cx);
    input.update(cx, |field, cx| {
        field.set_value("abc", cx);
        field.set_placeholder("Hint", cx);
    });
    support::frame(cx, window);
    support::press(cx, window, "shift-left");
    assert_eq!(
        input.read_with(cx, |field, _| field.selected_range_utf16()),
        2..3
    );
    cx.simulate_input(window, "文");
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "ab文"
    );
}

#[gpui::test]
fn word_deletion_and_multiline_placeholders_do_not_break_the_editor(cx: &mut gpui::TestAppContext) {
    let (window, _, input) = fixture(cx);
    input.update(cx, |field, cx| {
        field.set_value("one two", cx);
        field.set_placeholder("Line\nNext", cx);
    });
    support::frame(cx, window);
    let word_delete = if cfg!(target_os = "macos") {
        "alt-backspace"
    } else {
        "ctrl-backspace"
    };
    support::press(cx, window, word_delete);
    assert_eq!(
        input.read_with(cx, |field, _| field.value().to_owned()),
        "one "
    );
    input.update(cx, |field, cx| field.set_value("", cx));
    support::frame(cx, window);
    assert_eq!(input.read_with(cx, |field, _| field.value().to_owned()), "");
}

#[gpui::test]
fn ancestor_text_styles_propagate_into_text_field_until_overridden_by_self_style(
    cx: &mut gpui::TestAppContext,
) {
    struct StyledHost {
        input: Entity<TextField>,
    }

    impl Render for StyledHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Root::new("root").child(
                div()
                    .p(px(20.0))
                    .w(px(260.0))
                    .text_size(px(10.0))
                    .line_height(px(12.0))
                    .child(self.input.clone()),
            )
        }
    }

    let (default_window, _, default_input) = fixture(cx);
    default_input.update(cx, |field, cx| field.set_value("abcd", cx));
    support::frame(cx, default_window);
    let default_bounds = support::with_window(cx, default_window, |window, cx| {
        default_input.update(cx, |field, cx| {
            field
                .bounds_for_range(0..4, Default::default(), window, cx)
                .unwrap()
        })
    });

    let styled_window = support::open(cx, |_, cx| StyledHost {
        input: cx.new(|cx| {
            let mut field = TextField::new("styled-input", "Search", cx);
            field.set_variant(beckon_kit::components::TextFieldVariant::Plain, cx);
            field.set_value("abcd", cx);
            field
        }),
    });
    let styled_input = styled_window
        .root(cx)
        .unwrap()
        .read_with(cx, |host, _| host.input.clone());
    support::frame(cx, styled_window.into());

    for variant in [
        beckon_kit::components::TextFieldVariant::Plain,
        beckon_kit::components::TextFieldVariant::Outline,
    ] {
        styled_input.update(cx, |field, cx| field.set_variant(variant, cx));
        support::frame(cx, styled_window.into());
        let bounds = support::with_window(cx, styled_window.into(), |window, cx| {
            styled_input.update(cx, |field, cx| {
                field
                    .bounds_for_range(0..4, Default::default(), window, cx)
                    .unwrap()
            })
        });
        assert_eq!(bounds.size.height, px(12.0));
        assert!(bounds.size.height < default_bounds.size.height);
        assert!(bounds.size.width < default_bounds.size.width);
    }

    styled_input.update(cx, |field, cx| {
        field.set_style(
            gpui::StyleRefinement::default()
                .text_size(px(18.0))
                .line_height(px(22.0)),
            cx,
        );
    });
    support::frame(cx, styled_window.into());
    let overridden_bounds = support::with_window(cx, styled_window.into(), |window, cx| {
        styled_input.update(cx, |field, cx| {
            field
                .bounds_for_range(0..4, Default::default(), window, cx)
                .unwrap()
        })
    });
    assert_eq!(overridden_bounds.size.height, px(22.0));
    assert!(overridden_bounds.size.width > default_bounds.size.width);
}

#[gpui::test]
fn identical_setters_do_not_trigger_redundant_notifies(cx: &mut gpui::TestAppContext) {
    let (window, _, input) = fixture(cx);
    let notifies = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let obs_count = notifies.clone();
    cx.update(|cx| {
        cx.observe(&input, move |_, _| obs_count.set(obs_count.get() + 1))
            .detach();
    });

    let style = gpui::StyleRefinement::default()
        .text_size(px(14.0))
        .line_height(px(20.0));
    input.update(cx, |field, cx| {
        field.set_style(style.clone(), cx);
        field.set_variant(TextFieldVariant::Filled, cx);
        field.set_text_align(gpui::TextAlign::Center, cx);
        field.set_caret_width(2.0, cx);
        field.set_value("hello", cx);
        field.set_read_only(true, cx);
        field.set_invalid(Some("err".into()), cx);
        field.set_selection_bytes(1, 3, cx);
    });
    support::frame(cx, window);
    notifies.set(0);

    // Re-applying identical state must not emit any redundant entity notify.
    input.update(cx, |field, cx| {
        field.set_style(style, cx);
        field.set_variant(TextFieldVariant::Filled, cx);
        field.set_text_align(gpui::TextAlign::Center, cx);
        field.set_caret_width(2.0, cx);
        field.set_read_only(true, cx);
        field.set_disabled(false, cx);
        field.set_invalid(Some("err".into()), cx);
        field.set_selection_bytes(1, 3, cx);
        field.set_extension(None, cx);
    });
    cx.run_until_parked();
    assert_eq!(notifies.get(), 0);

    // Setting same value after caret is already at end is also a no-op notify.
    input.update(cx, |field, cx| field.set_value("hello", cx));
    support::frame(cx, window);
    notifies.set(0);
    input.update(cx, |field, cx| field.set_value("hello", cx));
    cx.run_until_parked();
    assert_eq!(notifies.get(), 0);
}

#[gpui::test]
fn extension_projection_cache_skips_redundant_and_idle_blink_rebuilds(
    cx: &mut gpui::TestAppContext,
) {
    use beckon_kit::components::{TextFieldExtension, TextFieldRenderCtx, TextProjection};
    use std::{cell::Cell, rc::Rc, time::Duration};

    struct CountingExt {
        calls: Rc<Cell<usize>>,
        cache_key: Option<u64>,
    }

    impl TextFieldExtension for CountingExt {
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }

        fn projection_cache_key(&self) -> Option<u64> {
            self.cache_key
        }

        fn project(
            &mut self,
            ctx: &TextFieldRenderCtx<'_>,
            _: &mut Window,
            _: &mut gpui::App,
        ) -> Option<TextProjection> {
            self.calls.set(self.calls.get() + 1);
            Some(TextProjection {
                display_text: ctx.text.to_owned().into(),
                runs: vec![gpui::TextRun {
                    len: ctx.text.len(),
                    font: ctx.base_font.clone(),
                    color: ctx.base_color,
                    ..Default::default()
                }],
                segments: Vec::new(),
                identity: true,
            })
        }
    }

    let (window, _, input) = fixture(cx);
    let calls = Rc::new(Cell::new(0usize));
    input.update(cx, |field, cx| {
        field.set_value("abc", cx);
        field.set_extension(
            Some(Box::new(CountingExt {
                calls: calls.clone(),
                cache_key: Some(1),
            })),
            cx,
        );
    });
    support::frame(cx, window);
    assert_eq!(calls.get(), 1);

    // Keyed extension skips project() across repeated window refreshes.
    support::frame(cx, window);
    support::frame(cx, window);
    assert_eq!(calls.get(), 1);

    // Mutating extension state via update_extension invalidates the cache.
    input.update(cx, |field, cx| {
        field.update_extension::<CountingExt>(
            |ext| {
                ext.cache_key = Some(2);
                true
            },
            cx,
        );
    });
    support::frame(cx, window);
    assert_eq!(calls.get(), 2);

    // Unversioned extension (`None`) skips project() on pure idle caret blink ticks,
    // while running normally on explicit window refreshes (preserving animations/hover).
    input.update(cx, |field, cx| {
        field.update_extension::<CountingExt>(
            |ext| {
                ext.cache_key = None;
                true
            },
            cx,
        );
    });
    support::frame(cx, window);
    let after_switch = calls.get();
    cx.executor().advance_clock(Duration::from_millis(540));
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| w.draw(cx).clear(cx))
        .unwrap();
    assert_eq!(calls.get(), after_switch);
    support::frame(cx, window);
    assert_eq!(calls.get(), after_switch + 1);
}

#[gpui::test]
fn focused_field_invalidates_ime_coordinates_only_when_caret_moves(cx: &mut gpui::TestAppContext) {
    let (window, _, input) = fixture(cx);
    let drain = |cx: &mut gpui::TestAppContext| {
        cx.update_window(window, |_, w, cx| w.simulate_next_frame(cx))
            .unwrap()
    };
    assert!(drain(cx) > 0);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(400));
    support::frame(cx, window);
    let _ = drain(cx);
    support::frame(cx, window);
    assert_eq!(drain(cx), 0);
    cx.simulate_input(window, "a");
    support::frame(cx, window);
    assert!(drain(cx) > 0);
    support::frame(cx, window);
    assert_eq!(drain(cx), 0);
    support::press(cx, window, "left");
    assert!(drain(cx) > 0);
    assert_eq!(input.read_with(cx, |f, _| f.value().to_owned()), "a");
}
