use super::*;

/// A long model name must not push Send outside the actual composer card.
#[gpui::test]
fn send_stays_inside_the_composer_with_long_model_names(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    for (font_size, density, width, session) in [
        (14., 100, 1200., false),
        (14., 120, 1200., false),
        (20., 120, 960., false),
        (14., 100, 520., false),
        (14., 100, 320., false),
        (20., 120, 520., false),
        (20., 120, 400., false),
        (20., 120, 960., true),
    ] {
        let mut theme = Theme::for_id(ThemeId::Orbit);
        theme.ui.ui_font_size = font_size;
        theme.ui.spacing_density = density;
        cx.update(|cx| cx.set_global(theme));
        let cx = cx.add_empty_window();
        cx.simulate_resize(gpui::size(px(width), px(720.)));
        let app = cx.update(|_, cx| {
            cx.new(|cx| {
                let mut app = OrbitApp::new(cx);
                for dependency in &mut app.deps {
                    dependency.installed = true;
                }
                app.setup_open = false;
                app.layout_restored = true;
                app.sidebar_visible = false;
                app.current_workspace = Some(std::env::temp_dir());
                app.model_label = "deepseek-v4.1-flash:1017".into();
                app.access_mode = AccessMode::FullAccess;
                app.workflow_mode = WorkflowMode::Plan;
                app.available_thinking_levels = vec!["off".into(), "high".into()];
                app.thinking_label = "high".into();
                if session {
                    app.transcript.append_user_message("earlier", Vec::new());
                }
                app.input
                    .update(cx, |input, cx| input.set_text("hello", cx));
                app
            })
        });
        let _ = cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(width), px(720.)),
            |_, _| app.clone().into_element(),
        );
        let card = cx.debug_bounds("composer-box").expect("composer");
        let send = cx.debug_bounds("send-btn").expect("send");
        let model = cx.debug_bounds("model-chip").expect("model");
        let thinking = cx.debug_bounds("thinking-chip").expect("thinking");
        let access = cx.debug_bounds("access-chip").expect("access control");
        let workflow = cx.debug_bounds("workflow-chip").expect("workflow control");
        let inset = crate::theme::tokens::DynamicSpacing::Base12.px(&theme);
        assert!(send.left() >= card.left() && send.right() <= card.right() - inset + px(1.),
            "send escapes composer at font {font_size}, density {density}, width {width}, session {session}: {send:?} vs {card:?}");
        assert!(
            model.right() <= thinking.left() && thinking.right() <= send.left(),
            "controls overlap: model {model:?}, thinking {thinking:?}, send {send:?}"
        );
        assert!(
            model.size.width > px(24.),
            "the model control remains visible"
        );
        for (name, control) in [("access", access), ("workflow", workflow)] {
            assert!(
                control.left() >= card.left()
                    && control.right() <= card.right()
                    && control.top() >= card.top()
                    && control.bottom() <= card.bottom(),
                "{name} escapes composer at font {font_size}, width {width}: {control:?} vs {card:?}"
            );
        }
        assert!(access.right() <= workflow.left() || access.bottom() <= workflow.top());
        assert!(workflow.right() <= model.left() || workflow.bottom() <= model.top());
        if !session && width == 1200. && font_size == 14. {
            assert!((workflow.center().y - model.center().y).abs() <= px(1.));
        }
        if !session && width == 520. && font_size == 14. {
            assert!(
                (workflow.center().y - model.center().y).abs() <= px(1.),
                "narrow, the icons still share the send row"
            );
            assert!(
                access.size.width <= px(48.) && workflow.size.width <= px(64.),
                "narrow, the modes are icons alone: {access:?} {workflow:?}"
            );
        }
    }
}

/// #199: with room to spare, the mode controls stay on one line at every
/// spacing density. At 110% the workflow chip dropped below the access chip
/// while the model and Send still sat on the first row.
#[gpui::test]
fn wide_composer_keeps_the_mode_controls_on_one_line(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    for density in [100, 110, 120] {
        let width = 1020.;
        let mut theme = Theme::for_id(ThemeId::Orbit);
        theme.ui.spacing_density = density;
        cx.update(|cx| cx.set_global(theme));
        let cx = cx.add_empty_window();
        cx.simulate_resize(gpui::size(px(width), px(720.)));
        let app = cx.update(|_, cx| {
            cx.new(|cx| {
                let mut app = OrbitApp::new(cx);
                for dependency in &mut app.deps {
                    dependency.installed = true;
                }
                app.setup_open = false;
                app.layout_restored = true;
                app.sidebar_visible = false;
                app.current_workspace = Some(std::env::temp_dir());
                app.model_label = "Hy4 flash (FREE) · WorkBuddy AI".into();
                app.access_mode = AccessMode::FullAccess;
                app.workflow_mode = WorkflowMode::Ask;
                app
            })
        });
        let _ = cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(width), px(720.)),
            |_, _| app.clone().into_element(),
        );
        let access = cx.debug_bounds("access-chip").expect("access");
        let workflow = cx.debug_bounds("workflow-chip").expect("workflow");
        let model = cx.debug_bounds("model-chip").expect("model");
        assert!(
            (access.center().y - workflow.center().y).abs() <= px(1.)
                && (workflow.center().y - model.center().y).abs() <= px(1.),
            "density {density}, width {width}: access {access:?}, workflow {workflow:?}, model {model:?}"
        );
    }
}

/// Both mode controls remain clickable as icons alone.
#[gpui::test]
fn narrow_composer_mode_controls_open_their_menus(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    cx.simulate_resize(gpui::size(px(520.), px(720.)));
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.setup_open = false;
            app.layout_restored = true;
            app.sidebar_visible = false;
            app.current_workspace = Some(std::env::temp_dir());
            app.access_mode = AccessMode::FullAccess;
        });
    });
    // The sidebar's slide moves the column under it, and these targets are one
    // icon wide: start with it at rest.
    crate::motion::panel::settle(crate::motion::panel::SIDEBAR, false);
    let draw = |cx: &mut gpui::VisualTestContext| {
        let _ = cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(520.), px(720.)),
            |_, _| app.clone().into_element(),
        );
    };
    draw(cx);
    let access = cx.debug_bounds("access-chip").expect("access").center();
    cx.simulate_mouse_move(access, None, gpui::Modifiers::none());
    draw(cx);
    cx.simulate_click(access, gpui::Modifiers::none());
    assert!(cx.update(|window, cx| {
        let app = app.read(cx);
        app.access_menu_open && app.access_menu_focus.is_focused(window)
    }));
    cx.update(|window, cx| app.update(cx, |app, cx| app.close_access_menu(window, cx)));
    draw(cx);
    let workflow = cx.debug_bounds("workflow-chip").expect("workflow").center();
    cx.simulate_mouse_move(workflow, None, gpui::Modifiers::none());
    draw(cx);
    cx.simulate_click(workflow, gpui::Modifiers::none());
    assert!(cx.update(|window, cx| {
        let app = app.read(cx);
        app.workflow_menu_open && app.workflow_menu_focus.is_focused(window)
    }));
}

/// The context row's trailing inset, where its last readout ends.
fn context_row_inset(cx: &mut gpui::VisualTestContext) -> Pixels {
    use crate::theme::tokens::DynamicSpacing;
    let theme = cx.update(|_, cx| *crate::theme::get(cx));
    DynamicSpacing::Base12.px(&theme) + DynamicSpacing::Base02.px(&theme)
}

struct ComposerStatusProbe {
    app: Entity<OrbitApp>,
    width: Pixels,
}

impl Render for ComposerStatusProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.app.update(cx, |app, cx| {
            div()
                .w(self.width)
                .child(app.status_bar("orbit", None, false, *crate::theme::get(cx), cx))
        })
    }
}

struct QueueBarProbe {
    app: Entity<OrbitApp>,
    width: Pixels,
}

/// The composer's own row, so the chips' presence rules can be read off the
/// laid-out tree rather than inferred from the state they are built from.
struct ComposerRowProbe {
    app: Entity<OrbitApp>,
}

impl Render for ComposerRowProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.app.update(cx, |app, cx| {
            div().w(px(900.)).child(app.composer_row(*crate::theme::get(cx), false, window, cx))
        })
    }
}

impl Render for QueueBarProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.app.update(cx, |app, cx| {
            div().w(self.width).children(app.queue_bar(cx))
        })
    }
}

/// The queue strip above the composer is one grouped surface: a 30px label
/// header plus one compact row per pending message. Pin that shape so the rows
/// stay flat (no card nested inside the card) and the strip stays compact as
/// messages accumulate.
///
/// A row carries its own edit / send-now controls (issue #79), so it stands
/// 33px tall — the 18px icon buttons plus the row's 14px padding and hairline —
/// instead of the bare message's 30px. Still one flat row, never a second card.
#[gpui::test]
fn queue_bar_is_one_compact_grouped_surface(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};
    use orbit_rpc::PendingQueue;

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| {
        cx.new(|cx| {
            let mut app = OrbitApp::new(cx);
            app.branch = None;
            app.status_at = None;
            app
        })
    });

    let width = px(600.);
    let draw = |queue: PendingQueue, cx: &mut gpui::VisualTestContext| {
        app.update(cx, |app, _| app.queue = queue);
        let _ = cx.draw(
            point(px(0.), px(0.)),
            gpui::size(width, px(400.)),
            |_, cx| {
                cx.new(|_| QueueBarProbe {
                    app: app.clone(),
                    width,
                }).into_element()
            },
        );
        cx.debug_bounds("queue-bar")
    };

    // Empty: no strip at all.
    assert!(draw(PendingQueue::default(), cx).is_none());

    // One follow-up: header + one row, compact — not two stacked cards.
    let one = draw(
        PendingQueue {
            steering: vec![],
            follow_up: vec!["i need the simple and minimal website design".into()],
        },
        cx,
    )
    .expect("queue strip drawn");
    assert!((one.size.width - width).abs() <= px(1.));
    assert!(
        one.size.height >= px(58.) && one.size.height <= px(66.),
        "one row should be ~63px, was {}",
        one.size.height
    );

    // The clear control is the header's one action, inset from the right.
    let clear = cx.debug_bounds("clear-queue").expect("clear button drawn");
    assert!(clear.center().y < one.top() + px(30.));
    // The button's 24px target reaches 3px past the 18px it lays out as.
    assert!((one.right() - px(12.) - clear.right()).abs() <= px(4.));

    // The row's own actions sit on the row, at its right edge.
    let edit = cx
        .debug_bounds("queue-row-0-edit")
        .expect("edit control drawn");
    assert!(edit.center().y > one.top() + px(30.), "below the header");
    let remove = cx.debug_bounds("queue-row-0-remove").expect("remove control drawn");
    assert!((one.right() - px(12.) - remove.right()).abs() <= px(4.), "remove ends the row");
    assert!(edit.right() < remove.left(), "edit leads the row's actions");
    // A follow-up can always jump the queue, whatever its position.
    assert!(
        cx.debug_bounds("queue-row-0-send-now").is_some(),
        "a follow-up can always jump the queue"
    );

    // A second message adds one hairline-separated row, not a second card.
    let two = draw(
        PendingQueue {
            steering: vec!["tighten the hero".into()],
            follow_up: vec!["i need the simple and minimal website design".into()],
        },
        cx,
    )
    .expect("queue strip drawn");
    let row = two.size.height - one.size.height;
    assert!(
        row >= px(29.) && row <= px(35.),
        "one more row should add ~33px, added {row}"
    );
    // Every row is editable…
    assert!(cx.debug_bounds("queue-row-0-edit").is_some());
    assert!(cx.debug_bounds("queue-row-1-edit").is_some());
    // …but the leading steer is already pi's next delivery, so it offers no
    // "send now" while the queued follow-up behind it does.
    assert!(
        cx.debug_bounds("queue-row-0-send-now").is_none(),
        "the message pi delivers next has nowhere to be promoted to"
    );
    assert!(cx.debug_bounds("queue-row-1-send-now").is_some());
}

/// Issue #110: a queued message can be a whole skill file, hundreds of lines
/// long. The row keeps its two-line clamp, so the strip stays a compact card
/// above the composer instead of growing over the session behind it.
#[gpui::test]
fn a_queued_skill_file_stays_clamped_inside_its_row(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};
    use orbit_rpc::PendingQueue;

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| {
        cx.new(|cx| {
            let mut app = OrbitApp::new(cx);
            app.branch = None;
            app.status_at = None;
            app
        })
    });

    let wide = "When this skill is first invoked without a specific question, respond only with a short introduction and wait for the user to ask for something.";
    let skill = "<skill name=\"apple-design\" location=\"/Users/rajeshwar/.agents/skills/apple-design/SKILL.md\">\nReferences are relative to /Users/rajeshwar/.agents/skills/apple-design.\n\n".to_string()
        + &format!("## Section\n{wide}\n{wide}\n").repeat(40)
        + "</skill>";

    let width = px(600.);
    let _ = cx.draw(
        point(px(0.), px(0.)),
        gpui::size(width, px(720.)),
        |_, cx| {
            cx.new(|_| QueueBarProbe {
                app: app.clone(),
                width,
            }).into_element()
        },
    );
    let empty = cx.debug_bounds("queue-bar");
    assert!(empty.is_none(), "the fixture starts with an empty queue");

    app.update(cx, |app, _| {
        app.queue = PendingQueue {
            steering: vec![],
            follow_up: vec![skill],
        }
    });
    let _ = cx.draw(
        point(px(0.), px(0.)),
        gpui::size(width, px(720.)),
        |_, cx| {
            cx.new(|_| QueueBarProbe {
                app: app.clone(),
                width,
            }).into_element()
        },
    );
    let bar = cx.debug_bounds("queue-bar").expect("queue strip drawn");
    // Header plus one row whose two clamped lines measure 32px: ~77px. The
    // file's explicit newlines no longer count as rows, so the strip cannot
    // grow over the session behind it.
    assert!(
        bar.size.height <= px(84.),
        "a queued skill file must stay inside its two-line row, was {}",
        bar.size.height
    );
}

#[gpui::test]
fn sending_hints_match_footer_metrics_and_share_the_context_row(cx: &mut gpui::TestAppContext) {
    use crate::theme::{
        tokens::{button, ButtonSize},
        Theme, ThemeId,
    };

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| {
        cx.new(|cx| {
            let mut app = OrbitApp::new(cx);
            app.branch = None;
            app.status_at = None;
            app.context = Some(orbit_rpc::ContextUsage {
                tokens: Some(64_000),
                context_window: 128_000,
                percent: Some(50.0),
            });
            // Only the running half of the rule is measured here — the idle
            // half has its own test, because an absence can only be observed
            // in a window that has never painted the element.
            app.busy = true;
            app
        })
    });

    for mode in [SendMode::FollowUp, SendMode::Steer] {
        cx.update(|_, cx| {
            cx.global_mut::<Theme>().ui.composer_send_mode = mode;
        });
        for (width, font_size) in [(320., 14.), (600., 14.), (960., 14.), (600., 18.)] {
            let theme = cx.update(|_, cx| {
                let theme = cx.global_mut::<Theme>();
                theme.ui.ui_font_size = font_size;
                *theme
            });
            let width = px(width);
            let _ = cx.draw(
                point(px(0.), px(0.)),
                gpui::size(width, px(80.)),
                |_, cx| {
                    cx.new(|_| ComposerStatusProbe {
                        app: app.clone(),
                        width,
                    }).into_element()
                },
            );
            let hints = cx
                .debug_bounds("composer-send-hints")
                .expect("sending hints laid out in the status row");
            let indicator = cx
                .debug_bounds("composer-context-indicator")
                .expect("context indicator laid out");
            let label = cx
                .debug_bounds("composer-hint-label")
                .expect("hint label laid out");
            let keys = cx
                .debug_bounds("composer-hint-keys")
                .expect("hint shortcut laid out");
            let label_size = button::label_size(ButtonSize::Default).px(&theme)
                * crate::theme::tokens::LABEL_LINE_HEIGHT;
            let key_size = theme.ui_px(20.);

            // GPUI rounds layout to whole pixels, including scaled UI sizes.
            assert!((label.size.height - label_size).abs() <= px(1.));
            assert!((keys.size.height - key_size).abs() <= px(1.));
            assert!((hints.size.height - ButtonSize::Default.height(&theme)).abs() <= px(1.));
            assert!(hints.size.width > px(0.));
            assert!(hints.right() < indicator.left());
            assert!((hints.center().y - indicator.center().y).abs() <= px(1.));
            assert_eq!(indicator.right(), width - context_row_inset(cx));
        }
    }
}

/// The hints teach the steering chords, and those exist only while a run is in
/// flight. Idle, they restate the send button a few pixels above, so they stay
/// out of the chrome and the context indicator carries the right edge alone.
///
/// Its own test because `debug_bounds` reads a registry that survives a redraw:
/// a window that has once painted the hints keeps reporting them, so an absence
/// has to be observed in a window that never has.
#[gpui::test]
fn an_idle_status_row_keeps_the_send_hints_out_of_the_chrome(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| {
        cx.new(|cx| {
            let mut app = OrbitApp::new(cx);
            app.branch = None;
            app.status_at = None;
            app
        })
    });

    for mode in [SendMode::FollowUp, SendMode::Steer] {
        for width in [320., 600., 960.] {
            cx.update(|_, cx| {
                cx.global_mut::<Theme>().ui.composer_send_mode = mode;
            });
            let width = px(width);
            let _ = cx.draw(
                point(px(0.), px(0.)),
                gpui::size(width, px(80.)),
                |_, cx| {
                    cx.new(|_| ComposerStatusProbe {
                        app: app.clone(),
                        width,
                    }).into_element()
                },
            );
            assert!(
                !app.update(cx, |app, _| app.is_running()),
                "the fixture is idle, so the hints have nothing to teach"
            );
            assert!(
                cx.debug_bounds("composer-send-hints").is_none(),
                "an idle status row keeps the send hints out of the chrome"
            );
            let indicator = cx
                .debug_bounds("composer-context-indicator")
                .expect("context indicator laid out");
            assert_eq!(indicator.right(), width - context_row_inset(cx));
        }
    }
}

/// `["off"]` is what pi reports for a model without reasoning and an empty list
/// is what it reports before the levels arrive, so neither offers a level to
/// pick. The chip, the ⌘T shortcut, and the palette entry all read the same
/// predicate, so they cannot disagree about whether the picker has options.
///
/// Each case gets its own window: `debug_bounds` keeps reporting an element once
/// the window has painted it, so presence and absence cannot be measured against
/// each other in one frame registry.
#[gpui::test]
fn the_thinking_chip_appears_only_when_the_model_has_a_ladder(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let app = cx.update(|cx| cx.new(OrbitApp::new));

    for (levels, expected) in [
        (vec!["off".to_string()], false),
        (Vec::new(), false),
        (vec!["off".into(), "low".into(), "high".into()], true),
        // A provider that drops `off` still leaves more than one choice.
        (vec!["low".into(), "high".into(), "max".into()], true),
    ] {
        let window = cx.add_empty_window();
        let can_choose = window.update(|_, cx| {
            app.update(cx, |app, _| {
                app.available_thinking_levels = levels.clone();
                app.can_choose_thinking()
            })
        });
        let _ = window.draw(
            point(px(0.), px(0.)),
            gpui::size(px(900.), px(60.)),
            |_, cx| cx.new(|_| ComposerRowProbe { app: app.clone() }).into_element(),
        );
        assert_eq!(
            can_choose,
            expected,
            "levels {levels:?} should {} a thinking choice",
            if expected { "offer" } else { "not offer" }
        );
        assert_eq!(
            window.debug_bounds("thinking-chip").is_some(),
            expected,
            "levels {levels:?} should {} the thinking chip",
            if expected { "show" } else { "hide" }
        );
    }
}

/// Full access is the default, so its name is not news and the chip keeps the
/// glyph alone; a tightened mode is a departure from the default and keeps the
/// label that says so. The chip itself never leaves either way — hiding it
/// outright would strand the mode on a control that no longer exists.
#[gpui::test]
fn the_access_chip_names_the_mode_only_when_it_is_not_the_default(cx: &mut gpui::TestAppContext) {
    use crate::access::AccessMode;
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let app = cx.update(|cx| cx.new(OrbitApp::new));

    for (mode, labelled) in [
        (AccessMode::Supervised, false),
        (AccessMode::AutoAcceptEdits, true),
        (AccessMode::FullAccess, true),
    ] {
        let window = cx.add_empty_window();
        window.update(|_, cx| {
            app.update(cx, |app, _| app.access_mode = mode);
        });
        let _ = window.draw(
            point(px(0.), px(0.)),
            gpui::size(px(900.), px(60.)),
            |_, cx| cx.new(|_| ComposerRowProbe { app: app.clone() }).into_element(),
        );
        assert!(
            window.debug_bounds("access-chip").is_some(),
            "{mode:?} keeps the access chip on the row"
        );
        assert_eq!(
            window.debug_bounds("access-chip-label").is_some(),
            labelled,
            "{mode:?} should {} the mode name",
            if labelled { "show" } else { "drop" }
        );

        // The chip must not resize when the picker opens: a control that grows
        // a label on click shoves the workflow chip sideways under the pointer.
        let closed = window
            .debug_bounds("access-chip")
            .expect("access chip laid out");
        window.update(|window, cx| {
            app.update(cx, |app, cx| app.toggle_access_menu(window, cx));
        });
        let _ = window.draw(
            point(px(0.), px(0.)),
            gpui::size(px(900.), px(60.)),
            |_, cx| cx.new(|_| ComposerRowProbe { app: app.clone() }).into_element(),
        );
        let open = window
            .debug_bounds("access-chip")
            .expect("access chip still laid out");
        assert_eq!(
            open.size.width, closed.size.width,
            "{mode:?} keeps the chip's width while its picker is open"
        );
        window.update(|window, cx| {
            app.update(cx, |app, cx| app.close_access_menu(window, cx));
        });
    }
}

/// Editing a queued message turns that one row into a real field: the input
/// sits inside the row (never over the bar's edge), Save and Cancel follow it,
/// and the strip keeps its width. Issue #79's inline editor has no modal, so
/// this is the whole affordance.
#[gpui::test]
fn an_edited_row_holds_its_inline_field(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};
    use orbit_rpc::PendingQueue;

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| {
        cx.new(|cx| {
            let mut app = OrbitApp::new(cx);
            app.branch = None;
            app.status_at = None;
            app.queue = PendingQueue {
                steering: vec![],
                follow_up: vec!["tighten the hero copy".into()],
            };
            app
        })
    });

    let width = px(600.);
    let draw = |cx: &mut gpui::VisualTestContext| {
        let _ = cx.draw(
            point(px(0.), px(0.)),
            gpui::size(width, px(400.)),
            |_, cx| {
                cx.new(|_| QueueBarProbe {
                    app: app.clone(),
                    width,
                }).into_element()
            },
        );
    };

    draw(cx);
    let row = cx
        .debug_bounds("queue-row-follow-up-0")
        .expect("row laid out");

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.begin_queue_edit(
                QueuedMessage {
                    lane: QueueLane::Steer,
                    index: 0,
                },
                window,
                cx,
            );
        });
    });
    // The target above is a follow-up, not a steer: nothing opens.
    assert!(app.read_with(cx, |app, _| app.queue_edit.is_none()));

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.begin_queue_edit(
                QueuedMessage {
                    lane: QueueLane::FollowUp,
                    index: 0,
                },
                window,
                cx,
            );
        });
    });
    draw(cx);
    let field = cx
        .debug_bounds("queue-edit-input")
        .expect("the inline field is laid out");
    let edited = cx
        .debug_bounds("queue-row-follow-up-0")
        .expect("the edited row is still laid out");
    assert!(
        field.left() >= edited.left() && field.right() <= edited.right(),
        "the field sits inside its row"
    );
    assert!(
        edited.size.height > row.size.height,
        "the row grows to hold a real field ({:?} → {:?})",
        row.size.height,
        edited.size.height
    );
    // Save and Cancel ride the same row, at its right edge.
    let save = cx
        .debug_bounds("queue-row-0-edit-save")
        .expect("save drawn");
    let cancel = cx
        .debug_bounds("queue-row-0-edit-cancel")
        .expect("cancel drawn");
    assert!(cancel.left() > save.left(), "cancel follows save");
    assert!((edited.right() - px(12.) - cancel.right()).abs() <= px(4.));
}

struct WidgetsProbe {
    app: Entity<OrbitApp>,
    width: Pixels,
}

impl Render for WidgetsProbe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.app.update(cx, |app, cx| {
            div()
                .w(self.width)
                .children(app.extension_widgets_above(cx))
        })
    }
}

#[gpui::test]
fn extension_text_widget_height_is_bounded(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};
    use crate::widgets::{ExtensionWidget, WidgetPlacement};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| {
        cx.new(|cx| {
            let mut app = OrbitApp::new(cx);
            app.extension_widgets = vec![ExtensionWidget {
                key: "long-text".into(),
                placement: WidgetPlacement::AboveEditor,
                lines: vec!["A line of text".into(); 40],
            }];
            app
        })
    });
    let probe = cx.update(|_, cx| {
        cx.new(|_| WidgetsProbe {
            app,
            width: px(360.),
        })
    });
    cx.draw(
        point(px(0.), px(0.)),
        gpui::size(px(360.), px(500.)),
        |_, _| probe.clone().into_element(),
    );
    let card = cx
        .debug_bounds("ext-widget-long-text")
        .expect("widget laid out");
    assert_eq!(card.size.height, px(160.));
}

/// The send control is a labelled pill at rest and mid-run, and both states
/// must wear the shared button metrics. The labelled pill used to
/// reserve a fixed width for its label — no gap, and side padding that shrank
/// as the UI font grew — while the folded state kept the hidden label's space,
/// pushing the glyph off the circle's centre.
#[gpui::test]
fn the_send_control_keeps_the_button_padding_gap_and_centre(cx: &mut gpui::TestAppContext) {
    use crate::theme::tokens::{button, ButtonSize};
    use crate::theme::{MotionPreference, Theme, ThemeId};

    // Reduced Motion resolves the morph on the frame it is asked for, so the
    // geometry below is the state's final one rather than a travelling frame.
    cx.update(|cx| {
        let mut theme = Theme::for_id(ThemeId::Orbit);
        theme.ui.motion = MotionPreference::Reduced;
        cx.set_global(theme);
    });
    let theme = cx.update(|cx| *crate::theme::get(cx));
    let app = cx.update(|cx| cx.new(OrbitApp::new));
    let window = cx.add_empty_window();
    window.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.input
                .update(cx, |input, cx| input.set_text("hello", cx));
        });
    });

    // At rest the pill is exactly its content plus the shared horizontal
    // padding, with the shared icon–label gap in between.
    let _ = window.draw(
        point(px(0.), px(0.)),
        gpui::size(px(900.), px(60.)),
        |_, cx| cx.new(|_| ComposerRowProbe { app: app.clone() }).into_element(),
    );
    let send = window
        .debug_bounds("send-btn")
        .expect("send button laid out");
    let icon = window
        .debug_bounds("send-btn-icon")
        .expect("send glyph laid out");
    let label = window
        .debug_bounds("send-btn-label")
        .expect("send label laid out");
    let pad = ButtonSize::Medium.padding_x(&theme);
    let gap = button::gap(&theme);
    assert!(
        label.size.width > px(0.),
        "the resting pill shows its label: {label:?}"
    );
    let left_pad = icon.origin.x - send.origin.x;
    let icon_gap = label.origin.x - (icon.origin.x + icon.size.width);
    let right_pad = (send.origin.x + send.size.width) - (label.origin.x + label.size.width);
    for (name, actual, expected) in [
        ("left padding", left_pad, pad),
        ("icon–label gap", icon_gap, gap),
        ("right padding", right_pad, pad),
    ] {
        assert!(
            (actual - expected).abs() < px(1.),
            "{name} should be {expected:?}, got {actual:?} — send {send:?}, icon {icon:?}, label {label:?}"
        );
    }

    // Mid-run the primary keeps its label (Queue or Steer) beside the
    // alternate lane, with the same padding and gap: two named choices, never
    // two look-alike glyphs.
    window.update(|_, cx| {
        app.update(cx, |app, _| app.transcript.expect_reply());
    });
    let _ = window.draw(
        point(px(0.), px(0.)),
        gpui::size(px(900.), px(60.)),
        |_, cx| cx.new(|_| ComposerRowProbe { app: app.clone() }).into_element(),
    );
    let send = window
        .debug_bounds("send-btn")
        .expect("mid-run send laid out");
    let icon = window
        .debug_bounds("send-btn-icon")
        .expect("mid-run glyph laid out");
    let label = window
        .debug_bounds("send-btn-label")
        .expect("mid-run label laid out");
    assert!(
        label.size.width > px(0.),
        "the mid-run send names its lane: {label:?}"
    );
    let left_pad = icon.origin.x - send.origin.x;
    let right_pad = (send.origin.x + send.size.width) - (label.origin.x + label.size.width);
    for (name, actual) in [("left padding", left_pad), ("right padding", right_pad)] {
        assert!(
            (actual - pad).abs() < px(1.),
            "mid-run {name} should be {pad:?}, got {actual:?}"
        );
    }
    let alternate = window
        .debug_bounds("send-alternate-label")
        .expect("the alternate lane is labelled too");
    assert!(alternate.size.width > px(0.));
}

/// The model picker opens wholly above its chip, even when the window is too
/// short for its six-row list. gpui's `anchored` only snaps a menu that does
/// not fit back into the window, which used to slide it down over the chip, so
/// the click meant to close the picker landed on the picker instead.
#[gpui::test]
fn the_model_picker_never_covers_its_chip(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    // Reduce Motion measures where the picker rests: its entrance otherwise
    // starts a few pixels low and travels up into place, and a test frame
    // drawn mid-entrance would read that travel as an overlap.
    let mut theme = Theme::for_id(ThemeId::Orbit);
    theme.ui.motion = crate::theme::MotionPreference::Reduced;
    cx.update(|cx| cx.set_global(theme));
    for height in [420., 520., 900.] {
        let cx = cx.add_empty_window();
        cx.simulate_resize(gpui::size(px(960.), px(height)));
        let app = cx.update(|_, cx| {
            cx.new(|cx| {
                let mut app = OrbitApp::new(cx);
                for dependency in &mut app.deps {
                    dependency.installed = true;
                }
                app.setup_open = false;
                app.layout_restored = true;
                app.sidebar_visible = false;
                app.current_workspace = Some(std::env::temp_dir());
                app.transcript.append_user_message("earlier", Vec::new());
                app.available_models = (0..40)
                    .map(|i| ModelEntry {
                        id: format!("model-{i}"),
                        name: format!("Model {i}"),
                        provider: "openai".into(),
                        context_window: Some(500_000),
                        thinking_levels: Vec::new(),
                    })
                    .collect();
                app.model_label = "Model 20".into();
                app.model_id = "model-20".into();
                app.model_provider = "openai".into();
                app
            })
        });
        let draw = |cx: &mut gpui::VisualTestContext| {
            let _ = cx.draw(
                point(px(0.), px(0.)),
                gpui::size(px(960.), px(height)),
                |_, _| app.clone().into_element(),
            );
        };
        // The chip lays out (and records its edge) before the picker opens,
        // exactly as it does in the running app.
        draw(cx);
        cx.update(|window, cx| {
            app.update(cx, |app, cx| app.open_picker(PickerKind::Model, window, cx))
        });
        draw(cx);
        let chip = cx.debug_bounds("model-chip").expect("model chip");
        let surface = cx.debug_bounds("picker-surface").expect("model picker");
        assert!(
            surface.bottom() <= chip.top(),
            "the picker covers its chip in a {height}px window: {surface:?} vs {chip:?}"
        );
        assert!(
            surface.top() >= px(0.),
            "the picker leaves the window in a {height}px window: {surface:?}"
        );
    }
}

/// Only the empty foot of each layer may sit behind the next card.
#[gpui::test]
fn the_queue_tray_is_layered_onto_the_composer(cx: &mut gpui::TestAppContext) {
    use crate::theme::{tokens::input, Theme, ThemeId};
    use orbit_rpc::PendingQueue;

    cx.update(|cx| {
        let mut theme = Theme::for_id(ThemeId::Orbit);
        theme.ui.motion = crate::theme::MotionPreference::Reduced;
        cx.set_global(theme);
    });
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    let size = gpui::size(px(1000.), px(720.));
    cx.simulate_resize(size);
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.setup_open = false;
            app.layout_restored = true;
            app.sidebar_visible = false;
            app.approval = Some(crate::dialog::ApprovalRequest {
                id: "fixture".into(),
                tool: "edit".into(),
                detail: "README.md".into(),
                options: vec!["Allow".into(), "Deny".into()],
            });
            app.queue = PendingQueue {
                steering: vec![],
                follow_up: vec!["tidy the sidebar next".into()],
            };
        });
    });
    let _ = cx.draw(point(px(0.), px(0.)), size, |_, _| app.clone().into_element());

    let tray = cx.debug_bounds("composer-tray").expect("tray drawn");
    let queue = cx.debug_bounds("queue-bar").expect("queue drawn");
    let approval = cx.debug_bounds("approval-bar").expect("approval drawn");
    let composer = cx.debug_bounds("composer-box").expect("composer drawn");
    let radius = cx.update(|_, cx| input::composer_radius(crate::theme::get(cx)));
    let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(1.5);
    assert!(near(tray.left(), composer.left()) && near(tray.right(), composer.right()));
    assert!(near(tray.bottom(), composer.top()));
    assert!(queue.bottom() <= approval.top() && approval.bottom() <= composer.top());
    for (selector, next) in [
        ("composer-layer-0", approval.top()),
        ("composer-layer-1", composer.top()),
    ] {
        let card = cx.debug_bounds(selector).unwrap();
        assert!(near(card.left(), composer.left()) && near(card.right(), composer.right()));
        assert!(card.bottom() > next && card.bottom() <= next + radius + px(1.5));
    }
}

/// What runs outside the sandbox is approved by reading it, so the bar shows
/// all of it, and scrolls when that is long.
#[gpui::test]
fn a_command_leaving_the_sandbox_is_shown_whole(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| {
        let mut theme = Theme::for_id(ThemeId::Orbit);
        theme.ui.motion = crate::theme::MotionPreference::Reduced;
        cx.set_global(theme);
    });
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    let size = gpui::size(px(1000.), px(720.));
    cx.simulate_resize(size);
    let mut hidden = px(0.);
    let mut draw = |tool: &str, detail: String| {
        cx.update(|_, cx| {
            app.update(cx, |app, _| {
                for dependency in &mut app.deps {
                    dependency.installed = true;
                }
                app.setup_open = false;
                app.layout_restored = true;
                app.approval = Some(crate::dialog::ApprovalRequest {
                    id: "fixture".into(),
                    tool: tool.into(),
                    detail,
                    options: vec!["Allow once".into(), "Deny".into()],
                });
            });
        });
        let _ = cx.draw(point(px(0.), px(0.)), size, |_, _| app.clone().into_element());
        let bar = cx.debug_bounds("approval-bar").expect("approval drawn");
        let detail = cx.debug_bounds("approval-detail").expect("detail drawn");
        let composer = cx.debug_bounds("composer-box").expect("composer drawn");
        assert!(bar.contains(&detail.origin) && detail.bottom() <= bar.bottom());
        assert!(detail.right() <= bar.right() && bar.bottom() <= composer.top());
        // What the scroll thumb is drawn from.
        hidden = cx.update(|_, cx| app.read(cx).approval_scroll.max_offset().y);
        (bar.size.height, detail.size.height)
    };
    let (plain, one_line) = draw("bash", "x ".repeat(400));
    let (_, short) = draw("sandbox-exit", "git push".into());
    let (_, wrapped) = draw("sandbox-exit", "word ".repeat(60));
    let (tall, longest) = draw("sandbox-exit", "word ".repeat(400));
    let (_, unbroken) = draw("sandbox-exit", "x".repeat(300));
    assert!(wrapped >= one_line * 2., "{wrapped:?} {one_line:?}");
    assert!(unbroken >= one_line * 2., "{unbroken:?} {one_line:?}");
    assert!(short < wrapped && wrapped < longest);
    assert!(tall > plain && tall < px(260.), "{tall:?}");
    draw("sandbox-exit", "word ".repeat(400));
    assert!(hidden > px(0.), "the thumb shows that there is more");
}

/// A site's whole name and all four answers have to be seen to choose.
#[gpui::test]
fn a_site_question_fits_the_smallest_window(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| {
        let mut theme = Theme::for_id(ThemeId::Orbit);
        theme.ui.motion = crate::theme::MotionPreference::Reduced;
        cx.set_global(theme);
    });
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    let size = gpui::size(px(720.), px(640.));
    cx.simulate_resize(size);
    let mut heights = Vec::new();
    for site in ["a.com".to_string(), format!("{}.example.com", "x".repeat(60)), "y".repeat(250)] {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                for dependency in &mut app.deps {
                    dependency.installed = true;
                }
                app.setup_open = false;
                app.layout_restored = true;
                app.approval = None;
                app.open_approval(
                    crate::dialog::ApprovalRequest {
                        id: "fixture".into(),
                        tool: "sandbox-site".into(),
                        detail: format!("{site} — npm install"),
                        options: ["Allow once", "Allow for this chat", "Always allow", "Deny"]
                            .map(String::from)
                            .to_vec(),
                    },
                    cx,
                );
                assert_eq!(app.approval_highlight, 3, "a stray Enter denies");
            });
        });
        let _ = cx.draw(point(px(0.), px(0.)), size, |_, _| app.clone().into_element());
        let bar = cx.debug_bounds("approval-bar").expect("bar");
        let composer = cx.debug_bounds("composer-box").expect("composer");
        assert!(bar.top() >= px(0.) && bar.bottom() <= composer.top());
        for part in [
            "approval-heading",
            "approval-detail",
            "approval-warning",
            "approval-option-0",
            "approval-option-1",
            "approval-option-2",
            "approval-option-3",
        ] {
            let bounds = cx.debug_bounds(part).expect(part);
            assert!(bounds.left() >= bar.left() && bounds.right() <= bar.right(), "{part} {bounds:?} {bar:?}");
            assert!(bounds.top() >= bar.top() && bounds.bottom() <= bar.bottom(), "{part} {bounds:?} {bar:?}");
        }
        heights.push(cx.debug_bounds("approval-heading").unwrap().size.height);
    }
    assert!(heights[0] < heights[2], "a long name wraps instead of hiding: {heights:?}");
}

/// The guard takes a question back when its command is over.
#[gpui::test]
fn a_question_taken_back_closes_and_returns_the_keyboard(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    let size = gpui::size(px(1000.), px(720.));
    cx.simulate_resize(size);
    let title = "[orbit-guard] sandbox-site\ta.com — curl a.com";
    let mut say = |method: &str, value: serde_json::Value| {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                for dependency in &mut app.deps {
                    dependency.installed = true;
                }
                app.setup_open = false;
                app.layout_restored = true;
                app.handle_extension_ui_request("q".into(), method, &value, cx);
            });
        });
        let _ = cx.draw(point(px(0.), px(0.)), size, |_, _| app.clone().into_element());
        cx.update(|window, cx| {
            let app = app.read(cx);
            (app.approval.is_some(), app.approval_focus.is_focused(window))
        })
    };
    let key = crate::dialog::WITHDRAWN_KEY;
    assert_eq!(say("select", serde_json::json!({"title": title, "options": ["Allow once", "Deny"]})), (true, true));
    let other = title.replace("a.com", "b.com");
    assert_eq!(say("setStatus", serde_json::json!({"statusKey": key, "statusText": other})), (true, true));
    assert_eq!(say("setStatus", serde_json::json!({"statusKey": key, "statusText": title})), (false, false));
}

/// The composer card with an OpenAI model on it, drawn at `width`.
fn fast_mode_composer<'a>(
    cx: &'a mut gpui::TestAppContext,
    width: f32,
    model: (&str, &str),
    on: bool,
) -> (Entity<OrbitApp>, &'a mut gpui::VisualTestContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    cx.simulate_resize(gpui::size(px(width), px(720.)));
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.setup_open = false;
            app.layout_restored = true;
            app.sidebar_visible = false;
            app.current_workspace = Some(std::env::temp_dir());
            app.extensions = BundledExtensions::with_fast_mode();
            app.model_provider = model.0.into();
            app.model_id = model.1.into();
            app.model_label = "GPT-6.3 Astra with a long name".into();
            app.available_thinking_levels = vec!["off".into(), "high".into()];
            app.thinking_label = "high".into();
            app.fast_mode = on;
        });
    });
    crate::motion::panel::settle(crate::motion::panel::SIDEBAR, false);
    draw_composer(cx, &app, width);
    (app, cx)
}

fn draw_composer(cx: &mut gpui::VisualTestContext, app: &Entity<OrbitApp>, width: f32) {
    let _ = cx.draw(
        point(px(0.), px(0.)),
        gpui::size(px(width), px(720.)),
        |_, _| app.clone().into_element(),
    );
}

/// The switch is offered only where it would do something, by one rule the
/// palette row reads too.
#[gpui::test]
fn the_fast_mode_switch_shows_only_where_it_works(cx: &mut gpui::TestAppContext) {
    for (provider, model, expected) in [
        ("openai-codex", "gpt-6.2-sol", true),
        ("openai-codex~work", "gpt-6.2-sol", true),
        ("openai", "gpt-5.6-sol", true),
        ("openai-codex", "gpt-5.6-sol", false),
        ("openrouter", "gpt-6.2-sol", false),
        ("claude-code", "claude-opus-5-6", false),
    ] {
        let (app, cx) = fast_mode_composer(cx, 1200., (provider, model), false);
        let shown = cx.debug_bounds("fast-mode-chip").is_some();
        assert_eq!(shown, expected, "{provider}/{model}");
        app.update(cx, |app, _| {
            assert_eq!(app.fast_rate().is_some(), expected);
            // Without the extension nothing would ask for the tier.
            app.extensions = BundledExtensions::default();
            assert!(app.fast_rate().is_none());
        });
    }
}

#[gpui::test]
fn the_fast_mode_switch_stays_in_the_composer(cx: &mut gpui::TestAppContext) {
    for width in [1200., 960., 520., 400., 320.] {
        for on in [false, true] {
            let (_, cx) = fast_mode_composer(cx, width, ("openai-codex", "gpt-6.3-astra"), on);
            let bounds = |cx: &mut gpui::VisualTestContext, name| cx.debug_bounds(name).expect(name);
            let card = bounds(cx, "composer-box");
            let model = bounds(cx, "model-chip");
            let thinking = bounds(cx, "thinking-chip");
            let fast = bounds(cx, "fast-mode-chip");
            let send = bounds(cx, "send-btn");
            assert!(
                fast.right() <= model.left()
                    && model.right() <= thinking.left()
                    && thinking.right() <= send.left()
                    && send.right() <= card.right(),
                "width {width}, on {on}: {fast:?} {model:?} {thinking:?} {send:?} in {card:?}"
            );
            assert!((fast.center().y - thinking.center().y).abs() <= px(1.));
            assert!(model.size.width > px(24.), "width {width}: {model:?}");
        }
    }
}

/// A new task has no session to save the choice under yet, so it waits for one,
/// and the next new task does not inherit it.
#[gpui::test]
fn clicking_the_switch_turns_fast_mode_on_and_off(cx: &mut gpui::TestAppContext) {
    let (app, cx) = fast_mode_composer(cx, 1200., ("openai-codex", "gpt-6.2-sol"), false);
    let off = cx.debug_bounds("fast-mode-chip").expect("switch");
    cx.simulate_mouse_move(off.center(), None, gpui::Modifiers::none());
    draw_composer(cx, &app, 1200.);
    cx.simulate_click(off.center(), gpui::Modifiers::none());
    app.update(cx, |app, _| {
        assert!(app.fast_mode && app.fast_pending);
    });
    draw_composer(cx, &app, 1200.);
    let on = cx.debug_bounds("fast-mode-chip").expect("switch");
    assert!(
        (on.size.width - off.size.width).abs() <= px(1.),
        "turning it on must not move the row: {off:?} {on:?}"
    );
    cx.simulate_click(on.center(), gpui::Modifiers::none());
    app.update(cx, |app, _| {
        assert!(!app.fast_mode && !app.fast_pending);
    });
}

/// The extension reads the store on every request, so a change made outside
/// this window has to show here: the switch never says off while requests are
/// billed at the fast rate.
#[gpui::test]
fn the_switch_follows_a_change_made_outside_the_window(cx: &mut gpui::TestAppContext) {
    const SESSION: &str = "fast-mode-changed-outside";
    let (app, cx) = fast_mode_composer(cx, 1200., ("openai-codex", "gpt-6.2-sol"), false);
    app.update(cx, |app, _| app.session_id = Some(SESSION.into()));
    let save = |on| {
        let saved = crate::fast_mode::save(SESSION, on).recv();
        saved.expect("answers").expect("writes the store");
    };
    let stored = || crate::fast_mode::load(SESSION).recv().expect("answers");
    // One heartbeat asks, the next takes the answer.
    let look = |cx: &mut gpui::VisualTestContext| {
        app.update(cx, |app, cx| {
            app.read_fast_mode();
            app.tick_fast_mode(cx);
        });
    };
    for on in [true, false] {
        save(on);
        look(cx);
        app.update(cx, |app, _| assert_eq!(app.fast_mode, on));
        // It is not read again on every heartbeat, but it is a second later.
        save(!on);
        app.update(cx, |app, cx| {
            app.tick_fast_mode(cx);
            assert_eq!(app.fast_mode, on);
            let read = app.fast_sync.as_mut().expect("the last look");
            read.asked = read.asked.checked_sub(super::composer_ops::FAST_MODE_SYNC).unwrap();
            app.tick_fast_mode(cx);
            app.tick_fast_mode(cx);
            assert_eq!(app.fast_mode, !on);
        });
    }

    // A press while a read is under way wins over what that read finds.
    save(false);
    look(cx);
    app.update(cx, |app, cx| {
        app.read_fast_mode();
        app.toggle_fast_mode(cx);
        app.tick_fast_mode(cx);
        app.tick_fast_mode(cx);
        assert!(app.fast_mode);
        assert!(app.fast_saves.is_empty() && app.toasts.is_empty());
    });
    assert!(stored());

    // A save that failed is shown, and the switch goes back to what is sent.
    app.update(cx, |app, cx| {
        let (failed, waiting) = std::sync::mpsc::channel();
        failed.send(Err("disk full".to_string())).unwrap();
        app.fast_saves.push(waiting);
        app.fast_mode = false;
        app.read_fast_mode();
        app.tick_fast_mode(cx);
        assert_eq!(app.toasts.len(), 1);
        assert!(app.fast_mode);
    });
    save(false);
}
