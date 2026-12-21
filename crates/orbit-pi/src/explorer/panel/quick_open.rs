//! A separate picker keeps the tree's filter, expansion and scroll position
//! intact while the user searches the complete file snapshot.
use super::*;
use crate::theme::tokens::picker;
use crate::ui::row::{picker_entry, picker_row_height, picker_title_slot, PickerRow};
use gpui::{Focusable, WeakFocusHandle};
use std::sync::Arc;

pub(super) struct FileSearch {
    input: Entity<ComposerInput>,
    _subscription: Subscription,
    /// What had the keyboard before, so Escape hands it back.
    return_focus: Option<WeakFocusHandle>,
    query: Option<String>,
    /// The query `hits` answer. They stay up while the next one runs, so the
    /// list never blinks between keystrokes.
    shown: Option<String>,
    hits: Vec<String>,
    selected: usize,
    list: ListState,
    pending: bool,
}

impl ProjectPanel {
    #[cfg(test)]
    pub(crate) fn quick_open_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.as_ref().is_some_and(|search| {
            search.input.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    pub(crate) fn quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.entry.is_some() || self.pending_delete.is_some() {
            return;
        }
        self.header_menu_open = false;
        self.menu = None;
        if let Some(search) = &self.search {
            window.focus(&search.input.read(cx).focus_handle(cx), cx);
            return;
        }
        let input = cx.new(|cx| {
            ComposerInput::new(cx)
                .with_placeholder_key("explorer.quick_open")
                .with_key_context("Composer Picker")
        });
        let subscription = cx.observe(&input, |panel, _, cx| panel.search_files(cx));
        let return_focus = window.focused(cx).map(|focus| focus.downgrade());
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.search = Some(FileSearch {
            input,
            _subscription: subscription,
            return_focus,
            query: None,
            shown: None,
            selected: 0,
            hits: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            pending: false,
        });
        self.search_files(cx);
    }

    pub(super) fn refresh_search(&mut self, cx: &mut Context<Self>) {
        if let Some(search) = &mut self.search {
            search.query = None;
            self.search_files(cx);
        }
    }

    fn search_files(&mut self, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let query = search.input.read(cx).text().trim().to_owned();
        if search.query.as_ref() == Some(&query) {
            return;
        }
        search.query = Some(query.clone());
        search.pending = true;
        cx.notify();
        let files = self.index.files.clone();
        let input = search.input.entity_id();
        cx.spawn(async move |panel, cx| {
            let index = files.clone();
            let needle = query.clone();
            let hits = cx
                .background_executor()
                .spawn(async move { index.query(&needle, usize::MAX) })
                .await;
            let _ = panel.update(cx, |panel, cx| {
                let Some(search) = &mut panel.search else {
                    return;
                };
                // A new target, snapshot, picker or keystroke supersedes this job.
                if !Arc::ptr_eq(&files, &panel.index.files)
                    || search.input.entity_id() != input
                    || search.query.as_ref() != Some(&query)
                {
                    return;
                }
                search.pending = false;
                // Files changing on disk rerun the same query: keep the
                // reader's place. A new query starts from its best match.
                let same_query = search.shown.as_ref() == Some(&query);
                search.shown = Some(query);
                if !same_query || search.hits != hits {
                    let top = search.list.logical_scroll_top();
                    search.selected = if same_query {
                        let path = search.hits.get(search.selected);
                        path.and_then(|path| hits.iter().position(|hit| hit == path))
                            .unwrap_or(search.selected)
                            .min(hits.len().saturating_sub(1))
                    } else {
                        0
                    };
                    search.list.reset(hits.len());
                    if same_query {
                        search.list.scroll_to(top);
                    }
                    search.hits = hits;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn step_search(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.hits.is_empty() {
            return;
        }
        search.selected = search
            .selected
            .saturating_add_signed(delta)
            .min(search.hits.len() - 1);
        search.list.scroll_to_reveal_item(search.selected);
        cx.notify();
    }

    /// The file Enter opens. While a new query is still running the rows on
    /// screen answer the old one, so ask the index for its best match.
    fn search_choice(&self) -> Option<String> {
        let search = self.search.as_ref()?;
        if search.shown == search.query {
            return search.hits.get(search.selected).cloned();
        }
        self.index.files.query(search.query.as_deref()?, 1).pop()
    }

    fn finish_search(&mut self, file: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let return_focus = self
            .search
            .take()
            .filter(|_| file.is_none())
            .and_then(|search| search.return_focus?.upgrade());
        window.focus(return_focus.as_ref().unwrap_or(&self.focus), cx);
        if let Some(path) = file {
            self.reveal_path(&path);
            self.refresh_rows(cx);
            self.cursor = self.rows.iter().position(|row| row.path == path);
            if let Some(ix) = self.cursor {
                self.list.scroll_to_reveal_item(ix);
            }
            self.open_file(path, cx);
        }
        cx.notify();
    }

    fn search_hit(&self, ix: usize, cx: &Context<Self>) -> AnyElement {
        let Some(search) = &self.search else {
            return div().into_any_element();
        };
        let Some(path) = search.hits.get(ix) else {
            return div().into_any_element();
        };
        let theme = theme::get(cx);
        // A file at the root sits in the workspace folder itself.
        let (dir, name) = match path.rsplit_once('/') {
            Some((dir, name)) => (dir.to_owned(), name),
            None => (self.title(), path.as_str()),
        };
        let glyph = file_glyph(
            path,
            theme.mode == ThemeMode::Dark,
            nerd_font_family(cx).as_ref(),
            IconSize::Medium.px(theme),
            file_badge(path, *theme),
        );
        let label = PickerRow::new(name, theme.text_primary, theme.text_muted)
            .detail(dir)
            .into_element(theme);
        let path = path.clone();
        let row = picker_entry(div().id(("quick-file", ix)), theme)
            .debug_selector(move || format!("quick-file-{ix}"))
            .h(picker_row_height(theme))
            .items_start()
            .cursor_pointer()
            .lift(theme, Lift::wash(theme))
            .cursor(search.selected == ix, theme.selected_wash())
            // The pointer moves the one highlight, so two rows never look
            // chosen. Not `on_hover`: rows sliding under a still pointer must
            // not take it from the arrow keys.
            .on_mouse_move(cx.listener(move |panel, _, _, cx| {
                if let Some(search) = &mut panel.search {
                    if search.selected != ix {
                        search.selected = ix;
                        cx.notify();
                    }
                }
            }))
            .child(picker_title_slot(theme).child(glyph))
            .child(label)
            .on_click(cx.listener(move |panel, _: &ClickEvent, window, cx| {
                panel.finish_search(Some(path.clone()), window, cx);
            }));
        // A bare flex row in a list sizes to its content; this gives it the
        // panel's width to fill and to ellipsize in (see `render_row`).
        div()
            .w_full()
            .pb(picker::row_gap(theme))
            .child(row)
            .into_any_element()
    }

    pub(super) fn search_view(&self, theme: Theme, cx: &Context<Self>) -> AnyElement {
        let Some(search) = self.search.as_ref() else {
            return div().into_any_element();
        };
        let entity = cx.weak_entity();
        let body = if let Some(error) = &self.error {
            empty_state(
                theme,
                "icons/circle-x.svg",
                &tr!("explorer.load_error"),
                Some(error),
                EmptyFill::Full,
            )
        } else if search.hits.is_empty() && (search.shown.is_none() || self.loading) {
            loading_state(&theme)
        } else if search.hits.is_empty() {
            let query = search.shown.as_deref().unwrap_or_default();
            let title = if query.is_empty() {
                tr!("explorer.no_files")
            } else {
                tr!("explorer.no_matches", query = query)
            };
            empty_state(theme, "icons/search.svg", &title, None, EmptyFill::Full)
        } else {
            virtual_list(search.list.clone(), move |ix, _, cx| {
                entity
                    .upgrade()
                    .map(|panel| panel.update(cx, |panel, cx| panel.search_hit(ix, cx)))
                    .unwrap_or_else(|| div().into_any_element())
            })
            .w_full()
            .py(picker::list_padding_y(&theme))
            .into_any_element()
        };
        div()
            .id("explorer-quick-open")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .on_action(cx.listener(|panel, _: &crate::PickerCancel, window, cx| {
                panel.finish_search(None, window, cx)
            }))
            .on_action(
                cx.listener(|panel, _: &crate::PickerSelectNext, _, cx| panel.step_search(1, cx)),
            )
            .on_action(
                cx.listener(|panel, _: &crate::PickerSelectPrev, _, cx| panel.step_search(-1, cx)),
            )
            .on_action(cx.listener(|panel, _: &crate::PickerConfirm, window, cx| {
                let Some(search) = &panel.search else { return };
                if search.input.read(cx).is_composing() {
                    return;
                }
                if let Some(path) = panel.search_choice() {
                    panel.finish_search(Some(path), window, cx);
                }
            }))
            .child(search_box(
                theme,
                &search.input,
                Some(ghost_icon(
                    &theme,
                    "quick-close",
                    "icons/x.svg",
                    theme.text_muted,
                    tr!("explorer.cancel"),
                    cx.listener(|panel, _: &ClickEvent, window, cx| {
                        panel.finish_search(None, window, cx)
                    }),
                )),
            ))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::KeyBinding;

    #[gpui::test]
    fn quick_open_searches_collapsed_files_and_routes_enter(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Theme::for_id(theme::ThemeId::Orbit));
            cx.bind_keys([
                KeyBinding::new("down", crate::PickerSelectNext, Some("Picker")),
                KeyBinding::new("enter", crate::PickerConfirm, Some("Picker")),
                KeyBinding::new("escape", crate::PickerCancel, Some("Picker")),
            ]);
        });
        let opened = Rc::new(std::cell::RefCell::new(Vec::new()));
        let received = opened.clone();
        let (panel, cx) = cx.add_window_view(move |_, cx| {
            ProjectPanel::new(
                Rc::new(move |_, path, _| received.borrow_mut().push(path)),
                Rc::new(|_, _| {}),
                Rc::new(|_| {}),
                cx,
            )
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open = true;
                panel.workspace = Some(std::env::temp_dir());
                panel.index = TreeIndex::build(
                    walk::Snapshot {
                        files: vec![
                            "lib/main.rs".into(),
                            "src/main.rs".into(),
                            "README.md".into(),
                        ],
                        ..Default::default()
                    },
                    Default::default(),
                );
                panel.refresh_rows(cx);
                panel.quick_open(window, cx);
                let input = panel.search.as_ref().unwrap().input.clone();
                input.update(cx, |input, cx| input.set_text("mnrs", cx));
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            assert!(panel.expanded.is_empty());
            assert_eq!(
                panel.search.as_ref().unwrap().hits,
                ["lib/main.rs", "src/main.rs"]
            );
        });
        cx.simulate_keystrokes("down enter");
        assert_eq!(*opened.borrow(), ["src/main.rs"]);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                assert!(panel.expanded.contains("src"));
                panel.quick_open(window, cx);
            })
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.update(|_, cx| panel.read(cx).search.is_none()));
        assert_eq!(opened.borrow().len(), 1);
    }

    #[test]
    fn quick_open_ranks_ten_thousand_paths() {
        let files = (0..10_000)
            .map(|n| format!("src/group{}/file{n}.rs", n % 50))
            .collect::<Vec<_>>();
        let index = crate::mentions::MentionIndex::build(&[], &files);
        for query in ["", "file", "f9999rs"] {
            let started = Instant::now();
            let hits = index.query(query, usize::MAX);
            eprintln!(
                "10k quick open {query:?}: {:?} for {} hits",
                started.elapsed(),
                hits.len()
            );
            if query == "f9999rs" {
                assert_eq!(hits, ["src/group49/file9999.rs"]);
            } else {
                assert_eq!(hits.len(), files.len());
            }
        }
    }

    /// A panel over `files` in a 300px window, with Quick Open showing.
    fn searching<'a>(
        cx: &'a mut gpui::TestAppContext,
        files: &[&str],
    ) -> (Entity<ProjectPanel>, &'a mut gpui::VisualTestContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(theme::ThemeId::Orbit)));
        let (panel, cx) = cx.add_window_view(|_, cx| {
            ProjectPanel::new(
                Rc::new(|_, _, _| {}),
                Rc::new(|_, _| {}),
                Rc::new(|_| {}),
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(300.), px(500.)));
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.open = true;
                panel.width = px(300.);
                set_files(panel, files);
                panel.quick_open(window, cx);
            })
        });
        cx.run_until_parked();
        (panel, cx)
    }

    fn set_files(panel: &mut ProjectPanel, files: &[&str]) {
        panel.index = TreeIndex::build(
            walk::Snapshot {
                files: files.iter().map(|file| file.to_string()).collect(),
                ..Default::default()
            },
            Default::default(),
        );
    }

    fn type_query(panel: &Entity<ProjectPanel>, query: &str, cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| {
            let input = panel.read(cx).search.as_ref().unwrap().input.clone();
            input.update(cx, |input, cx| input.set_text(query, cx));
        });
    }

    #[gpui::test]
    fn every_result_fills_the_panel_whatever_its_path(cx: &mut gpui::TestAppContext) {
        let long = format!("{}/main.rs", ["a_long_folder_name"; 8].join("/"));
        let (_, cx) = searching(cx, &["a.rs", "src/lib.rs", &long]);
        let panel = cx.debug_bounds("project-panel").unwrap();
        let first = cx.debug_bounds("quick-file-0").unwrap();
        assert!(first.size.width > panel.size.width - px(16.), "{first:?}");
        for row in ["quick-file-1", "quick-file-2"] {
            let row = cx.debug_bounds(row).unwrap();
            assert_eq!(row.size.width, first.size.width);
            assert!(row.right() <= panel.right(), "{row:?} leaves {panel:?}");
        }
    }

    #[gpui::test]
    fn the_search_box_keeps_the_filters_place(cx: &mut gpui::TestAppContext) {
        let (panel, cx) = searching(cx, &["a.rs"]);
        let quick = cx.debug_bounds("explorer-search-box").unwrap();
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.finish_search(None, window, cx))
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("explorer-search-box").unwrap(), quick);
    }

    #[gpui::test]
    fn typing_keeps_the_results_up_and_enter_answers_the_new_query(cx: &mut gpui::TestAppContext) {
        let (panel, cx) = searching(cx, &["alpha.rs", "beta.rs"]);
        // Not parked: the new query is still running.
        type_query(&panel, "beta", cx);
        cx.update(|_, cx| {
            let panel = panel.read(cx);
            let search = panel.search.as_ref().unwrap();
            assert!(search.pending);
            assert_eq!(search.hits, ["alpha.rs", "beta.rs"]);
            assert_eq!(panel.search_choice().as_deref(), Some("beta.rs"));
        });
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(panel.read(cx).search.as_ref().unwrap().hits, ["beta.rs"]));
    }

    #[gpui::test]
    fn a_refresh_keeps_the_selected_file_and_a_new_query_does_not(cx: &mut gpui::TestAppContext) {
        let (panel, cx) = searching(cx, &["b.rs", "c.rs", "d.rs"]);
        let selected = |panel: &Entity<ProjectPanel>, cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| panel.read(cx).search_choice())
        };
        panel.update(cx, |panel, cx| {
            panel.step_search(1, cx);
            // A file appears above it on disk.
            set_files(panel, &["a.rs", "b.rs", "c.rs", "d.rs"]);
            panel.refresh_search(cx);
        });
        cx.run_until_parked();
        assert_eq!(selected(&panel, cx).as_deref(), Some("c.rs"));
        panel.update(cx, |panel, cx| {
            set_files(panel, &["a.rs"]);
            panel.refresh_search(cx);
        });
        cx.run_until_parked();
        assert_eq!(selected(&panel, cx).as_deref(), Some("a.rs"));
        panel.update(cx, |panel, cx| {
            set_files(panel, &["a.rs", "b.rs"]);
            panel.refresh_search(cx);
        });
        cx.run_until_parked();
        panel.update(cx, |panel, cx| panel.step_search(1, cx));
        type_query(&panel, "rs", cx);
        cx.run_until_parked();
        assert_eq!(selected(&panel, cx).as_deref(), Some("a.rs"));
    }

    #[gpui::test]
    fn the_pointer_moves_the_one_highlight(cx: &mut gpui::TestAppContext) {
        let (panel, cx) = searching(cx, &["a.rs", "b.rs"]);
        let row = cx.debug_bounds("quick-file-1").unwrap();
        cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
        cx.update(|_, cx| assert_eq!(panel.read(cx).search.as_ref().unwrap().selected, 1));
    }

    #[gpui::test]
    fn cancelling_returns_the_keyboard_and_opening_moves_it_to_the_tree(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, cx) = searching(cx, &["a.rs"]);
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.finish_search(None, window, cx);
                assert!(panel.focus.is_focused(window), "nothing to return to");
                let before = panel.filter.read(cx).focus_handle(cx);
                window.focus(&before, cx);
                panel.quick_open(window, cx);
                panel.finish_search(None, window, cx);
                assert!(before.is_focused(window));
                panel.quick_open(window, cx);
                panel.finish_search(Some("a.rs".into()), window, cx);
                assert!(panel.focus.is_focused(window));
            })
        });
    }
}
