use super::*;

/// Collapsed, there is no sidebar column to hug, so the controls take the
/// fixed lead past the OS window buttons — the one position that is correct
/// at any window width.
#[test]
fn collapsed_controls_take_the_fixed_lead() {
    assert_eq!(
        view::titlebar_controls_left(false, 0.),
        view::TRAFFIC_LIGHT_CLEARANCE + view::TITLEBAR_CONTROLS_LEAD
    );
    assert_eq!(
        view::titlebar_controls_left(false, SIDEBAR_DEFAULT_W),
        view::titlebar_controls_left(false, 0.),
        "a hidden sidebar must not shift the fixed lead"
    );
}

/// The title still has to clear the cluster once the sidebar is gone: its
/// leading inset must leave `TITLEBAR_TITLE_GAP` past the chips' edge on top
/// of the cluster's own trailing pad, or the two sit flush.
#[test]
fn collapsed_title_clears_the_controls() {
    let chips_end = view::titlebar_controls_left(false, 0.) + view::TITLEBAR_CONTROLS_W;
    assert_eq!(
        view::TITLEBAR_LEADING - chips_end,
        view::TITLEBAR_TITLE_GAP,
        "the title must start a real gap past the controls"
    );
}

/// Open, the cluster right-aligns inside the sidebar's strip: whatever the
/// sidebar's width, its right edge lands `SIDEBAR_EDGE_PAD` off the column's
/// edge (clearing the 6px resize handle that lives against it) and its left
/// edge clears the traffic lights.
///
/// Not on Windows, where nothing occupies the window's left edge and the
/// cluster left-aligns instead (see `windows_controls_left_align_at_the_edge`).
#[cfg(not(windows))]
#[test]
fn open_controls_hug_the_sidebar_edge() {
    for width in [SIDEBAR_MIN_W, SIDEBAR_DEFAULT_W, 420.] {
        let left = view::titlebar_controls_left(true, width);
        assert_eq!(
            left + view::TITLEBAR_CONTROLS_W + view::SIDEBAR_EDGE_PAD,
            width,
            "cluster must sit SIDEBAR_EDGE_PAD off the sidebar edge at {width}px"
        );
        assert!(
            left >= view::TRAFFIC_LIGHT_CLEARANCE,
            "at {width}px the chips would ride into the OS window buttons"
        );
    }
}

#[test]
fn wordmark_and_controls_fit_at_minimum_sidebar_width() {
    let controls_left = view::titlebar_controls_left(true, SIDEBAR_MIN_W);
    if cfg!(windows) {
        let mark_left = controls_left + view::TITLEBAR_CONTROLS_W + view::TITLEBAR_TITLE_GAP;
        assert!(mark_left + view::SIDEBAR_WORDMARK_W + view::SIDEBAR_EDGE_PAD <= SIDEBAR_MIN_W);
    } else {
        let mark_right =
            view::TRAFFIC_LIGHT_CLEARANCE + view::TITLEBAR_CONTROLS_LEAD + view::SIDEBAR_WORDMARK_W;
        assert!(mark_right + view::TITLEBAR_TITLE_GAP <= controls_left);
    }
}

/// Windows paints its own caption buttons on the window's *right*, so the
/// titlebar row is empty at the left and the cluster left-aligns there —
/// open or collapsed, and never moving with the sidebar's width (there is no
/// column edge to hug). The lead still clears the window edge.
#[cfg(windows)]
#[test]
fn windows_controls_left_align_at_the_edge() {
    let lead = view::TRAFFIC_LIGHT_CLEARANCE + view::TITLEBAR_CONTROLS_LEAD;
    for visible in [false, true] {
        for width in [SIDEBAR_MIN_W, SIDEBAR_DEFAULT_W, 420.] {
            assert_eq!(
                view::titlebar_controls_left(visible, width),
                lead,
                "with the sidebar visible={visible} at {width}px the controls must left-align"
            );
        }
    }
}

/// The OS window buttons, the sidebar toggle and history arrows, and the title
/// (or Git's Back) are one row, so they share one centre line, with the
/// sidebar open or collapsed and on the full-window Git page.
#[gpui::test]
fn the_header_row_shares_one_centre_line(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    let theme = Theme::for_id(ThemeId::Orbit);
    cx.update(|cx| cx.set_global(theme));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| cx.new(OrbitApp::new));
    // Not the arrangement another test saved, docks included.
    cx.update(|_, cx| app.update(cx, |app, _| app.layout_restored = true));
    let viewport = gpui::size(px(1280.), px(820.));
    let line = view::header_center(&theme);

    for (sidebar, git) in [(true, false), (false, false), (false, true)] {
        cx.update(|_, cx| {
            app.update(cx, |app, _| {
                for dependency in &mut app.deps {
                    dependency.installed = true;
                }
                app.setup_open = false;
                app.sidebar_visible = sidebar;
                app.git_open = git;
            });
            crate::motion::panel::settle(crate::motion::panel::SIDEBAR, sidebar);
        });
        let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| {
            app.clone().into_element()
        });
        let row: &[&str] = if git {
            &["git-top-bar-leading"]
        } else {
            &["titlebar-controls", "top-bar-title"]
        };
        for id in row {
            let bounds = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("{id} is on screen"));
            assert!(
                (bounds.center().y - line).abs() <= px(0.5),
                "{id} is off the header's centre line (sidebar {sidebar}, git {git})"
            );
        }
        if !sidebar && !git {
            let controls = cx.debug_bounds("titlebar-controls").unwrap();
            let title = cx.debug_bounds("top-bar-title").unwrap();
            assert_eq!(
                title.left() - controls.right(),
                px(view::TITLEBAR_TITLE_GAP),
                "the title starts one gap past the controls"
            );
        }
    }
}

/// The caption buttons the app draws on Windows are part of the header row:
/// on its centre line, evenly inset from the card's top-right corner, and
/// inside the room the headers keep for them.
#[cfg(windows)]
#[gpui::test]
fn windows_caption_buttons_sit_on_the_header_row(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    let theme = Theme::for_id(ThemeId::Orbit);
    cx.update(|cx| cx.set_global(theme));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| cx.new(OrbitApp::new));
    let viewport = gpui::size(px(1280.), px(820.));
    let inset = view::card_inset(&theme);
    let card_right = viewport.width - inset;

    for settings in [false, true] {
        cx.update(|_, cx| {
            app.update(cx, |app, _| app.settings_open = settings);
        });
        let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| {
            app.clone().into_element()
        });
        let [minimize, maximize, close] = ["window-minimize", "window-maximize", "window-close"]
            .map(|id| cx.debug_bounds(id).expect("the button is on screen"));
        for button in [minimize, maximize, close] {
            assert_eq!(button.center().y, view::header_center(&theme));
        }
        assert_eq!(card_right - close.right(), close.top() - inset);
        assert_eq!(maximize.left() - minimize.right(), px(8.));
        assert_eq!(close.left() - maximize.right(), px(8.));
        assert_eq!(
            card_right - minimize.left(),
            px(crate::platform::WINDOW_CONTROLS_W - 16.),
            "the headers' reserve no longer matches the buttons"
        );
    }
}

/// The window opens with its lights already on the header line, and their last
/// button ends before the app's own controls begin.
#[cfg(target_os = "macos")]
#[test]
fn the_window_opens_with_its_lights_on_the_header_line() {
    use crate::theme::{Theme, ThemeId};

    let line = view::header_center(&Theme::for_id(ThemeId::Orbit));
    let lights = crate::platform::traffic_light_position(line);
    assert_eq!(
        crate::platform::titlebar_options().traffic_light_position,
        Some(lights)
    );
    // Three 14px buttons, 23px apart.
    let end = lights.x + px(23. * 2. + 14.);
    assert!(end <= px(view::TRAFFIC_LIGHT_CLEARANCE));
}

/// Each toggle says whether its panel is open, and every glyph ships.
#[test]
fn the_panel_toggle_glyphs_follow_their_panels() {
    use gpui::AssetSource as _;

    for glyph in [view::sidebar_toggle_icon, view::side_panel_toggle_icon] {
        let [shown, hidden] = [true, false].map(glyph);
        assert_ne!(shown, hidden);
        for path in [shown, hidden] {
            let asset = crate::assets::Assets.load(path).unwrap();
            assert!(asset.is_some(), "{path} is embedded");
        }
    }
}
