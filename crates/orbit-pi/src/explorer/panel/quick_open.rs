//! A separate picker keeps the tree's filter, expansion and scroll position
//! intact while the user searches the complete file snapshot.
use super::*;
use gpui::Focusable;
use crate::ui::field::search_field;
use crate::ui::row::{picker_entry, picker_row_height, PickerRow};
use std::sync::Arc;

pub(super) struct FileSearch {
    input: Entity<ComposerInput>,
    _subscription: Subscription,
    query: Option<String>,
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
        window.focus(&input.read(cx).focus_handle(cx), cx);
        self.search = Some(FileSearch {
            input,
            _subscription: subscription,
            query: None,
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
        search.selected = 0;
        search.hits.clear();
        search.list.reset(0);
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
                search.list.reset(hits.len());
                search.hits = hits;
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

    fn finish_search(&mut self, file: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.search = None;
        window.focus(&self.focus, cx);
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
        let (dir, name) = path.rsplit_once('/').unwrap_or((".", path));
        let label = PickerRow::new(name, theme.text_primary, theme.text_muted)
            .detail(dir)
            .into_element(theme);
        let path = path.clone();
        picker_entry(div().id(("quick-file", ix)), theme)
            .h(picker_row_height(theme))
            .cursor_pointer()
            .lift(theme, Lift::wash(theme))
            .cursor(search.selected == ix, theme.hover_wash())
            .child(label)
            .on_click(cx.listener(move |panel, _: &ClickEvent, window, cx| {
                panel.finish_search(Some(path.clone()), window, cx);
            }))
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
        } else if search.pending || (self.loading && search.hits.is_empty()) {
            loading_state(&theme)
        } else if search.hits.is_empty() {
            let query = search.query.as_deref().unwrap_or_default();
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
                if let Some(path) = search.hits.get(search.selected).cloned() {
                    panel.finish_search(Some(path), window, cx);
                }
            }))
            .child(search_field(search.input.clone(), &theme).child(ghost_icon(
                &theme,
                "quick-close",
                "icons/x.svg",
                theme.text_muted,
                tr!("explorer.cancel"),
                cx.listener(|panel, _: &ClickEvent, window, cx| {
                    panel.finish_search(None, window, cx)
                }),
            )))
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
}
