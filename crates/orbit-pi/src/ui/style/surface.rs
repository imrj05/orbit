//! Material treatments that preserve the caller's existing fill and geometry.

use gpui::{Hsla, IntoElement, ParentElement, Pixels, Styled};

use crate::theme::{
    tokens::{frosted_edge, FrameExt},
    Theme,
};

pub(crate) trait SurfaceExt: Styled + ParentElement + Sized {
    /// Preserve a card's hairline while its border channel requests frost.
    /// The caller chooses the fill and radius, including the non-glass fallback.
    /// Kept beside [`Self::frosted_floating_card`]: the Git page's cards are
    /// panel-frosted while menus and dialogs are floating-frosted.
    #[allow(dead_code)]
    fn frosted_card(self, theme: &Theme, border: Hsla, radius: Pixels) -> Self {
        match theme.glass_sigma() {
            Some(sigma) => self
                .border_1()
                .border_color(gpui::backdrop_blur_marker(sigma))
                .child(frosted_edge(border, radius)),
            None => self.frame_half(border),
        }
    }

    /// [`Self::frosted_card`] for a floating control (an `elevation_2` layer
    /// with its own radius): frosts under the floating rule, so it also frosts
    /// the workbench in dark palettes with no wallpaper.
    fn frosted_floating_card(self, theme: &Theme, border: Hsla, radius: Pixels) -> Self {
        match theme.floating_glass_sigma() {
            Some(sigma) => self
                .border_1()
                .border_color(gpui::backdrop_blur_marker(sigma))
                .child(frosted_edge(border, radius)),
            None => self.frame_half(border),
        }
    }

    /// The card treatment every frosted card shares: the panel corner, the
    /// frost with its `edge` hairline, and `fill` (resolved by the caller
    /// through `card_fill`, so glass off keeps the same geometry). Content
    /// and padding stay with the caller.
    #[allow(dead_code)]
    fn card_surface(self, theme: &Theme, edge: Hsla, fill: impl Into<gpui::Fill>) -> Self {
        let radius = crate::theme::tokens::panel::RADIUS.px(theme);
        self.rounded(radius)
            .frosted_card(theme, edge, radius)
            .bg(fill)
            .shadow(theme.card_shadow())
    }

    /// A floating card with a caller-owned semantic edge and base surface.
    /// The tint and backdrop follow the same rules as menus and the composer.
    fn floating_card_surface(self, theme: &Theme, edge: Hsla, base: Hsla) -> Self {
        let radius = crate::theme::tokens::panel::RADIUS.px(theme);
        self.rounded(radius)
            .frosted_floating_card(theme, edge, radius)
            .bg(theme.floating_fill(base))
    }

    /// Extend the empty foot behind the next rounded card. The matching
    /// negative margin keeps controls above the overlap at every density.
    fn composer_layer(self, theme: &Theme, base: Hsla) -> Self {
        let radius = crate::theme::tokens::input::composer_radius(theme);
        let edge = theme.hairline();
        let el = self
            .relative()
            .w_full()
            .rounded_t(radius)
            .pb(radius)
            .mb(-radius);
        let el = match theme.floating_glass_sigma() {
            // The border channel carries the blur request, so the visible
            // edge is an overlay: top and sides only.
            Some(sigma) => el
                .border_1()
                .border_color(gpui::backdrop_blur_marker(sigma))
                .child(
                    gpui::div()
                        .absolute()
                        .inset_0()
                        .rounded_t(radius)
                        .border_t_1()
                        .border_l_1()
                        .border_r_1()
                        .border_color(edge),
                ),
            None => el.border_t_1().border_l_1().border_r_1().border_color(edge),
        };
        el.bg(theme.floating_fill(base))
    }

    /// A settings or Usage board: the page-scoped wallpaper treatment, or
    /// contrast-controlled floating glass over a bare dark workbench.
    fn board_surface(self, theme: &Theme, base: Hsla) -> Self {
        let page = theme.for_page();
        let radius = crate::theme::tokens::panel::RADIUS.px(&page);
        let fill = if page.wallpaper.active {
            page.card_fill(base)
        } else {
            page.inspector_fill(base)
        };
        // Quiet chrome (D32): on a flat palette the board's edge is the
        // quiet divider, not the seam — its tonal step alone is too faint to
        // part it from the card (1.02–1.10). Over a wallpaper (where the
        // picture behind varies) the seam stays.
        let edge = if page.wallpaper.active {
            page.hairline()
        } else {
            page.hairline_subtle()
        };
        self.rounded(radius)
            .frosted_floating_card(&page, edge, radius)
            .bg(fill)
    }

    /// The frame of a full page (Git, Usage, Files, Worktrees, the expanded
    /// terminal) or a docked pane (Review, Explorer, session details, the
    /// terminal strip): a flat, square pane flush with its neighbours — no
    /// corner, no gutter — with one hairline on the `edge` where it meets
    /// them, and `body` inside it.
    ///
    /// Over a full-window wallpaper the frame is glass — the contrast-floored
    /// tint over a frosted backdrop — and the page inside paints
    /// [`Theme::page_canvas`] so the glass shows. The hairline is added after
    /// `body`, so nothing the page paints at its edge can cover it. Everywhere
    /// else this is a plain opaque pane on the caller's fill.
    fn page_card(self, theme: &Theme, edge: PaneEdge, body: impl IntoElement) -> Self {
        let page = theme.for_page();
        // The 1px border stays (transparent): its channel carries the blur
        // request, and it keeps a frosted and an opaque pane the same size.
        let el = self.relative().border_1();
        // Every page and dock card sits on the main column, which has already
        // tinted the picture (`panel_fill`). Under page glass the card adds
        // only what that column has not — up to its contrast-floored coverage
        // (`Theme::on_page_glass_fill`, the composer's rule) — instead of a
        // second full tint, which stacked into a near-opaque slab beside the
        // sidebar's single layer of the same glass.
        let tint = page
            .on_page_glass_fill(theme.surface_secondary)
            .unwrap_or_else(|| page.card_fill(theme.surface_secondary));
        let el = match page.glass_sigma() {
            Some(sigma) => el.border_color(gpui::backdrop_blur_marker(sigma)).bg(tint),
            None if page.wallpaper.active => el.border_color(gpui::transparent_black()).bg(tint),
            None => el.border_color(gpui::transparent_black()),
        };
        el.child(body).child(pane_edge(edge, theme.hairline()))
    }

    /// Frost a band laid over scrolling page content (a sticky header): the
    /// rows sliding beneath it blur instead of printing through its
    /// translucent fill. Over a translucent page with the Glass setting off
    /// there is no blur to ask for, so the band takes the page's composited
    /// opaque appearance instead. Opaque pages need nothing: their rows
    /// already paint a solid fill.
    fn page_sticky_frost(self, theme: &Theme) -> Self {
        match theme.for_page().glass_sigma() {
            Some(sigma) => self.border_color(gpui::backdrop_blur_marker(sigma)),
            None if theme.page_glass() => self.bg(theme.page_appearance()),
            None => self,
        }
    }

    /// A band pinned over a frosted structural pane's scrolling rows (the
    /// sidebar's sticky project header). Under glass it takes the pane's own
    /// translucent fill and frosts the rows sliding beneath, so it reads as
    /// the same material as the rail around it. Without glass there is no
    /// blur to hide those rows, so it keeps the opaque `base`.
    fn pane_sticky_frost(self, theme: &Theme, base: Hsla) -> Self {
        match theme.glass_sigma() {
            Some(sigma) => self
                .bg(theme.panel_fill(base))
                .border_color(gpui::backdrop_blur_marker(sigma)),
            None => self.bg(base),
        }
    }

    /// An inspector card in the transcript (a tool call, a thought, a
    /// delegation): the panel corner, frosted under the inspector rule
    /// ([`Theme::inspector_fill`]). It draws **no outline and no edge
    /// highlight**: the tint and the frost carry the shape (an opaque card
    /// keeps the `overlay` plate, and Orbit Light a hairline), so a column of cards reads as one material
    /// instead of a stack of boxes. The 1px border is kept, transparent,
    /// because its channel carries the blur request and keeps a frosted and an
    /// opaque card the same size. `fill` comes from the caller through
    /// `inspector_fill`.
    fn inspector_card(self, theme: &Theme, fill: impl Into<gpui::Fill>) -> Self {
        let radius = crate::theme::tokens::panel::RADIUS.px(theme);
        let el = self.rounded(radius).border_1();
        let el = match theme.floating_glass_sigma() {
            Some(sigma) => el.border_color(gpui::backdrop_blur_marker(sigma)),
            // Orbit Light's cards are white on white: only a line parts them.
            None if theme.has_ink_states() => el.border_color(theme.border),
            None => el.border_color(gpui::transparent_black()),
        };
        el.bg(fill)
    }

    /// The lift an inspector card takes while its detail is open: the larger,
    /// thicker surface reads as raised over the turn. Only while it frosts —
    /// an opaque card stays flat, like the rest of the transcript.
    fn inspector_lift(self, theme: &Theme, open: bool) -> Self {
        if open && theme.floating_glass_sigma().is_some() {
            self.shadow(
                crate::theme::tokens::ElevationIndex::ElevatedSurface.shadow(theme),
            )
        } else {
            self
        }
    }

    /// The frame of a docked pane (session details, Review, Explorer, the
    /// terminal strip): flat and flush like [`Self::page_card`], with its
    /// hairline on `edge`. Over a full-window wallpaper it is the page glass;
    /// with no wallpaper it is inspector glass ([`Theme::dock_glass`]);
    /// otherwise a plain opaque pane. The dock's root paints
    /// [`Theme::dock_canvas`] so the glass shows through it.
    fn dock_card(self, theme: &Theme, edge: PaneEdge, body: impl IntoElement) -> Self {
        match theme.floating_glass_sigma() {
            Some(sigma) if theme.dock_glass() && !theme.page_glass() => self
                .relative()
                .border_1()
                .border_color(gpui::backdrop_blur_marker(sigma))
                .bg(theme.inspector_fill(theme.surface))
                .child(body)
                .child(pane_edge(edge, theme.hairline())),
            _ => self.page_card(theme, edge, body),
        }
    }

    /// Round the workspace card's bottom corners this pane owns (D31), to the
    /// card's radius less its 1px outline so the curves run concentric. Put
    /// it on every element of the pane that paints a full-bleed background:
    /// GPUI clips children to a rectangle, so a square fill under the curve
    /// would poke out past the card's corner.
    fn round_card_corners(self, theme: &Theme, corners: corners::CardCorners) -> Self {
        let radius = crate::theme::tokens::workspace::RADIUS.px(theme)
            - crate::theme::tokens::BORDER_WIDTH;
        let el = if corners.bottom_left {
            self.rounded_bl(radius)
        } else {
            self
        };
        if corners.bottom_right {
            el.rounded_br(radius)
        } else {
            el
        }
    }

    /// Frost an edge-less structural pane without adding a border or hairline.
    fn frosted_pane(self, theme: &Theme) -> Self {
        if let Some(sigma) = theme.glass_sigma() {
            self.border_color(gpui::backdrop_blur_marker(sigma))
        } else {
            self
        }
    }
}

impl<E: Styled + ParentElement> SurfaceExt for E {}

/// The side of a flat pane that meets its neighbour, where its one hairline
/// goes: a page or the terminal strip meets the bar or the chat above it
/// (`Top`); a right dock meets the column beside it (`Leading`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneEdge {
    Top,
    Leading,
}

/// A flat pane's hairline on `edge`, laid over the pane after its body.
fn pane_edge(edge: PaneEdge, color: Hsla) -> gpui::Div {
    let line = gpui::div().absolute().top_0().left_0().bg(color);
    match edge {
        PaneEdge::Top => line.w_full().h(crate::theme::tokens::BORDER_WIDTH),
        PaneEdge::Leading => line.h_full().w(crate::theme::tokens::BORDER_WIDTH),
    }
}

/// Which pane rounds each bottom corner of the workspace card (D31).
///
/// The shared top bar spans the card's whole top edge and paints nothing, so
/// the card's own fill rounds the two top corners and no pane reaches them.
/// Below the bar the panes do: whichever one touches a bottom corner paints
/// its background there, and GPUI clips to a rectangle, not a curve, so that
/// pane rounds its own background ([`SurfaceExt::round_card_corners`]).
pub(crate) mod corners {
    /// A pane inside the workspace card, under the top bar.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum CardPane {
        /// The chat column, or the page showing in it.
        Main,
        /// The open right dock.
        Dock,
        /// The docked terminal strip. An expanded terminal is a page of the
        /// column, so it counts as `Main`.
        Terminal,
    }

    /// The bottom corners one pane rounds.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(crate) struct CardCorners {
        pub bottom_left: bool,
        pub bottom_right: bool,
    }

    /// Who owns each bottom corner, from what is open. The docked terminal is
    /// the card's last row, under the chat and any dock, so it takes both.
    /// Without it an open right dock owns the bottom-right, and the chat or
    /// page owns whatever is left. Opening or closing a pane moves a hairline
    /// inside the card, never its outline.
    pub(crate) fn card_corners(pane: CardPane, dock: bool, terminal: bool) -> CardCorners {
        let bottom_right = if terminal {
            CardPane::Terminal
        } else if dock {
            CardPane::Dock
        } else {
            CardPane::Main
        };
        let bottom_left = if terminal {
            CardPane::Terminal
        } else {
            CardPane::Main
        };
        CardCorners {
            bottom_left: pane == bottom_left,
            bottom_right: pane == bottom_right,
        }
    }

    thread_local! {
        /// Whether the terminal strip is docked under the panes this frame. The
        /// docks are separate views, so the app records it before they render.
        static TERMINAL_DOCKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub(crate) fn set_terminal_docked(docked: bool) {
        TERMINAL_DOCKED.set(docked);
    }

    /// The corners an open right dock rounds.
    pub(crate) fn dock() -> CardCorners {
        card_corners(CardPane::Dock, true, TERMINAL_DOCKED.get())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const PANES: [CardPane; 3] = [CardPane::Main, CardPane::Dock, CardPane::Terminal];

        /// Exactly one owner per bottom corner, in every combination: no two
        /// panes round the same corner, and none is left square.
        #[test]
        fn every_bottom_corner_has_exactly_one_owner() {
            for dock in [false, true] {
                for terminal in [false, true] {
                    let owners = |pick: fn(CardCorners) -> bool| {
                        PANES
                            .iter()
                            .filter(|pane| pick(card_corners(**pane, dock, terminal)))
                            .count()
                    };
                    assert_eq!(owners(|c| c.bottom_left), 1, "dock={dock} terminal={terminal}");
                    assert_eq!(owners(|c| c.bottom_right), 1, "dock={dock} terminal={terminal}");
                }
            }
        }

        #[test]
        fn the_chat_owns_both_corners_with_nothing_else_open() {
            assert_eq!(
                card_corners(CardPane::Main, false, false),
                CardCorners { bottom_left: true, bottom_right: true }
            );
        }

        #[test]
        fn the_strip_takes_both_corners_when_no_dock_is_open() {
            assert_eq!(
                card_corners(CardPane::Terminal, false, true),
                CardCorners { bottom_left: true, bottom_right: true }
            );
            assert_eq!(card_corners(CardPane::Main, false, true), CardCorners::default());
        }

        /// The strip runs under the dock, so it keeps both corners.
        #[test]
        fn a_dock_over_the_strip_rounds_nothing() {
            assert_eq!(
                card_corners(CardPane::Terminal, true, true),
                CardCorners { bottom_left: true, bottom_right: true }
            );
            assert_eq!(card_corners(CardPane::Dock, true, true), CardCorners::default());
            assert_eq!(dock(), CardCorners { bottom_left: false, bottom_right: true });
            assert_eq!(
                card_corners(CardPane::Main, true, false),
                CardCorners { bottom_left: true, bottom_right: false }
            );
        }

        #[test]
        fn the_dock_never_owns_the_bottom_left() {
            for terminal in [false, true] {
                assert!(!card_corners(CardPane::Dock, true, terminal).bottom_left);
            }
        }
    }
}

/// The corner of a child that reaches an inspector card's edge (its header
/// wash, an error strip, the detail plane): the card's radius less its 1px
/// border, so the inner curve runs concentric with the outer one instead of
/// cutting a tighter corner inside it.
pub(crate) fn inspector_inner_radius(theme: &Theme) -> Pixels {
    crate::theme::tokens::panel::RADIUS.px(theme) - crate::theme::tokens::BORDER_WIDTH
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::SurfaceTreatment;
    use gpui::{div, Styled};

    fn treatment(active: bool, full_window: bool, glass: bool) -> SurfaceTreatment {
        SurfaceTreatment {
            active,
            full_window,
            glass,
            card_alpha: 0.8,
            panel_alpha: 0.7,
            ..SurfaceTreatment::OPAQUE
        }
    }

    #[test]
    fn floating_card_preserves_its_tint_and_edge_with_and_without_frost() {
        for theme in [
            Theme::dark(),
            Theme::light(),
            Theme::dark().with_wallpaper(treatment(true, true, true)),
            Theme::dark().with_wallpaper(treatment(true, true, false)),
        ] {
            let edge = theme.accent;
            let mut card = div().floating_card_surface(&theme, edge, theme.surface_elevated);
            let style = card.style();
            assert_eq!(
                style.background,
                Some(theme.floating_fill(theme.surface_elevated).into())
            );
            assert_eq!(
                style.border_color,
                Some(match theme.floating_glass_sigma() {
                    Some(sigma) => gpui::backdrop_blur_marker(sigma),
                    None => edge,
                })
            );
        }
    }

    #[test]
    fn board_material_ignores_hero_wallpaper_and_respects_full_window_setting() {
        let base = Theme::dark();
        let hero = base.with_wallpaper(treatment(true, false, true));
        let mut hero_board = div().board_surface(&hero, hero.surface_secondary);
        let mut bare_board = div().board_surface(&base, base.surface_secondary);
        assert_eq!(hero_board.style().background, bare_board.style().background);
        assert_eq!(hero_board.style().border_color, bare_board.style().border_color);

        let full = base.with_wallpaper(treatment(true, true, false));
        let mut full_board = div().board_surface(&full, full.surface_secondary);
        let style = full_board.style();
        assert_eq!(
            style.background,
            Some(full.card_fill(full.surface_secondary).into())
        );
        assert_eq!(style.border_color, Some(full.hairline()));
    }

    /// The sidebar's sticky header is the rail's material: the rail's
    /// translucent fill under glass, the opaque surface everywhere else, so
    /// rows scrolling beneath never print through a translucent band.
    #[test]
    fn pane_sticky_frost_matches_the_rail_and_stays_opaque_without_glass() {
        for base in [Theme::dark(), Theme::light()] {
            for (active, full_window, glass) in [
                (false, false, false),
                (true, true, false),
                (true, false, true),
                (true, true, true),
            ] {
                let theme = base.with_wallpaper(treatment(active, full_window, glass));
                let mut band = div().pane_sticky_frost(&theme, theme.surface);
                let expected = if theme.glass_sigma().is_some() {
                    theme.panel_fill(theme.surface)
                } else {
                    theme.surface
                };
                assert_eq!(band.style().background, Some(expected.into()));
                if active && full_window && glass {
                    assert!(expected.a < 1.0, "glass lets the frost through");
                }
            }
        }
    }

    /// A child reaching an inspector card's edge nests its corner inside the
    /// 1px border (outer = inner + border), at every corner preference.
    #[test]
    fn inspector_children_run_concentric_with_the_card() {
        let theme = Theme::dark();
        let outer = crate::theme::tokens::panel::RADIUS.px(&theme);
        assert_eq!(
            inspector_inner_radius(&theme) + crate::theme::tokens::BORDER_WIDTH,
            outer
        );
    }

    /// An open card lifts only while it frosts; an opaque card, or a closed
    /// one, stays flat like the rest of the transcript.
    #[test]
    fn inspector_lift_only_raises_an_open_frosted_card() {
        let lifted = crate::theme::tokens::ElevationIndex::ElevatedSurface;
        for base in [Theme::dark(), Theme::light()] {
            for glass in [false, true] {
                let theme = base.with_wallpaper(treatment(true, true, glass));
                for open in [false, true] {
                    let mut card = div().inspector_lift(&theme, open);
                    let shadows = card.style().box_shadow.clone();
                    if open && theme.floating_glass_sigma().is_some() {
                        assert_eq!(shadows, Some(lifted.shadow(&theme)));
                    } else {
                        assert_eq!(shadows, None, "flat: open {open}, glass {glass}");
                    }
                }
            }
        }
    }

    /// A frosted inspector card draws no outline: its border channel only
    /// carries the blur request. Opaque, the 1px border is transparent so the
    /// card keeps its size, except in the Orbit pair, whose light cards are
    /// white on white and need the line.
    #[test]
    fn only_the_orbit_pair_outlines_an_opaque_inspector_card() {
        for base in [Theme::dark(), Theme::light(), Theme::for_id(crate::theme::ThemeId::OrbitAzureLight)] {
            for (active, glass) in [(false, false), (true, false), (true, true)] {
                let theme = base.with_wallpaper(treatment(active, true, glass));
                let mut card = div().inspector_card(&theme, theme.overlay);
                let edge = card.style().border_color;
                match theme.floating_glass_sigma() {
                    Some(sigma) => {
                        assert_eq!(edge, Some(gpui::backdrop_blur_marker(sigma)))
                    }
                    None if theme.has_ink_states() => assert_eq!(edge, Some(theme.border)),
                    None => assert_eq!(edge, Some(gpui::transparent_black())),
                }
            }
        }
    }

    /// Settings sections that own their layout (Skills, Subagents) must stay
    /// clear like `settings_body`, and the surfaces this guard names must keep
    /// their glass-aware fills instead of drifting back to opaque slabs.
    #[test]
    fn glass_surfaces_do_not_paint_opaque_slabs() {
        let skills = include_str!("../../app/skills_ui.rs");
        let subagents = include_str!("../../app/subagents_ui.rs");
        for (name, source, root) in [
            ("skills", skills, "fn render_skills_page("),
            ("subagents", subagents, "fn render_subagents_page("),
        ] {
            let start = source.find(root).expect("page root");
            let end = source[start..].find("\n    }\n").expect("page root's end");
            let body = &source[start..start + end];
            assert!(!body.contains(".bg(theme.background)"), "{name} page root is opaque");
            // The list and its detail are two cards on the canvas, each with
            // the one Settings card's corners and glass-aware fill.
            assert!(
                body.contains("settings_columns(") && source.contains("self.settings_list_pane(&theme)"),
                "{name} is a list card beside a detail card"
            );
        }
        let settings = include_str!("../../app/settings.rs");
        for part in ["fn settings_list_pane(", "fn settings_columns("] {
            let start = settings.find(part).expect("a column");
            let end = settings[start..].find("\n    }\n").expect("its end");
            assert!(settings[start..start + end].contains("settings_pane(div(), "), "{part}");
        }
        let pane = &settings[settings.find("fn settings_pane(").expect("settings pane")..];
        assert!(pane[..400].contains(".bg(theme.card_canvas())"));
        let view = include_str!("../../app/view.rs");
        assert!(view.contains(".pane_sticky_frost(&theme, theme.surface)"));
        let usage = include_str!("../../usage/view.rs");
        let start = usage.find("fn skeleton(").expect("usage skeleton");
        let skeleton = &usage[start..start + 6000];
        assert!(!skeleton.contains(".bg(theme.surface_secondary)"));
    }

    /// Material decided at a call site instead of by the theme: hand-mixed
    /// modal scrims, a page-canvas film over the Git page, container opacity
    /// on the sidebar drag preview, and a hand-rolled `card_surface`.
    #[test]
    fn material_stays_with_the_shared_helpers() {
        for (name, source) in [
            ("settings", include_str!("../../app/settings.rs")),
            ("mcp", include_str!("../../app/mcp_ui.rs")),
            ("accounts", include_str!("../../app/provider_accounts.rs")),
        ] {
            assert!(!source.contains("a: 0.42"), "{name} mixes its own modal scrim");
        }
        let git = include_str!("../../git_panel/mod.rs");
        assert!(!git.contains("theme.background.opacity("));
        let sidebar = include_str!("../../app/sidebar.rs");
        let start = sidebar.find("fn drag_ghost(").expect("drag ghost");
        let ghost = &sidebar[start..start + 900];
        assert!(ghost.contains(".elevation_2(&theme)") && !ghost.contains(".opacity("));
        let settings = include_str!("../../app/settings.rs");
        let start = settings.find("fn empty_resource_card(").expect("empty card");
        assert!(settings[start..start + 700].contains(".board_surface("));
        // The open Settings section is a selection, not a hover.
        let (_, nav) = settings.split_once("settings-nav-{label_key}").expect("nav row");
        let (_, args) = nav.split_once("NavigationItem::new(").expect("shared nav item");
        let (args, _) = args.split_once(");").expect("nav item arguments");
        let args: String = args.split_whitespace().collect();
        assert!(args.trim_end_matches(',').ends_with(",selected,theme.selected_wash()"));
        // Switches are the shared one; the chrome's chip colours are theme roles.
        let mcp = include_str!("../../app/mcp_ui.rs");
        for (source, root) in [(mcp, "fn mcp_switch("), (settings, "fn sidebar_toggle(")] {
            let start = source.find(root).expect("switch fn");
            let body = &source[start..start + 700];
            assert!(body.contains("switch(") && !body.contains("toggle_knob"), "{root} is hand-built");
        }
        let chrome = include_str!("../chrome.rs");
        assert!(!chrome.contains(".a *="));
        // A hand-built faced control (the Sync split button, the composer's
        // stop, a stepper) takes its face from `control_face`, so it turns to
        // glass with every shared button instead of staying an opaque slab.
        for (name, source) in [
            ("git", git),
            ("view", include_str!("../../app/view.rs")),
            ("mcp", mcp),
            ("subagents", include_str!("../../app/subagents_ui.rs")),
            ("ui/button", include_str!("../button.rs")),
            ("ui/chip", include_str!("../chip.rs")),
        ] {
            assert!(
                !source.contains(".raised(theme.surface_elevated"),
                "{name} paints an opaque control face"
            );
        }
    }
}
