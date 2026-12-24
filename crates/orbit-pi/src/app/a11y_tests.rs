//! What a screen reader is given: these read the accessibility tree GPUI built
//! for a drawn window, as assistive technology would.

use std::cell::Cell;
use std::rc::Rc;

use gpui::VisualTestContext;
use serde_json::{json, Value};

use super::*;
use crate::theme::{Theme, ThemeId};

struct Tree(Value);

impl Tree {
    fn of(cx: &mut VisualTestContext) -> Self {
        cx.simulate_accessibility_activation();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let json = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("a tree is built while assistive technology is connected");
        Self(serde_json::from_str(&json).expect("the dump is JSON"))
    }

    fn nodes(&self) -> impl Iterator<Item = &Value> {
        self.0["nodes"].as_object().expect("nodes").values()
    }

    /// The text of a node: its label, or what the text inside it says.
    fn name(&self, node: &Value) -> String {
        if let Some(label) = node["aria"]["label"].as_str() {
            return label.to_string();
        }
        if node["aria"]["role"] == "Label" {
            return node["aria"]["value"].as_str().unwrap_or("").to_string();
        }
        let children = node["children"].as_array().into_iter().flatten();
        children
            .map(|id| self.name(&self.0["nodes"][id.as_str().expect("an id")]))
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn find(&self, role: &str, name: &str) -> &Value {
        self.nodes()
            .find(|node| node["aria"]["role"] == role && self.name(node) == name)
            .unwrap_or_else(|| panic!("no {role} named {name:?} in {:#}", self.0["nodes"]))
    }

    /// Every control a screen reader would announce by its role alone, or
    /// announce and then be unable to press.
    fn broken_controls(&self) -> Vec<String> {
        const NAMED: [&str; 3] = ["Dialog", "Heading", "TextInput"];
        const PRESSED: [&str; 9] = [
            "Button", "CheckBox", "Link", "ListItem", "MenuItem", "RadioButton", "Switch", "Tab",
            "TreeItem",
        ];
        self.nodes()
            .filter_map(|node| {
                let role = node["aria"]["role"].as_str()?;
                let pressed = PRESSED.contains(&role);
                let actions = node["aria"]["on_action"].to_string();
                // Pressing the chosen radio button changes nothing.
                let inert = node["aria"]["disabled"] == true
                    || (role == "RadioButton" && node["aria"]["toggled"] == "True");
                let fault = if (pressed || NAMED.contains(&role)) && self.name(node).trim().is_empty() {
                    "no name"
                } else if pressed && !inert && !actions.contains("Click") {
                    "no press"
                } else {
                    return None;
                };
                Some(format!(
                    "{fault}: {role} {:?} {} at {}",
                    self.name(node),
                    node["element_id"],
                    node["source_location"]
                ))
            })
            .collect()
    }
}

/// The app at rest: these tests read and point at a settled window. A panel
/// that is still sliding open takes the pointer only where it has been
/// revealed, so with motion on, what a test hits depends on how fast it runs.
fn app(cx: &mut gpui::TestAppContext) -> (Entity<OrbitApp>, &mut VisualTestContext) {
    cx.update(|cx| {
        let mut theme = Theme::for_id(ThemeId::Orbit);
        theme.ui.motion = crate::theme::MotionPreference::Reduced;
        cx.set_global(theme);
        cx.set_global(crate::theme::AppearancePrefs::default());
        crate::bind_keys(cx);
    });
    let (app, cx) = cx.add_window_view(|_, cx| {
        let mut app = OrbitApp::new(cx);
        app.setup_open = false;
        app.layout_restored = true;
        app
    });
    (app, cx)
}

#[gpui::test]
fn every_settings_page_has_named_controls_that_can_be_pressed(cx: &mut gpui::TestAppContext) {
    use SettingsSection::*;
    let (app, cx) = app(cx);
    let mut broken = Vec::new();
    for section in [
        General, Appearance, Shortcuts, Privacy, Runtime, Agent, Worktrees, GitAccounts,
        Providers, Skills, Subagents, Permissions, Plugins, Mcp, RemoteHosts, About, ReportBug,
    ] {
        app.update(cx, |app, cx| {
            app.settings_open = true;
            app.settings_section = section;
            cx.notify();
        });
        let tree = Tree::of(cx);
        assert!(tree.nodes().count() > 20, "{section:?} drew nothing");
        let open = tree
            .nodes()
            .filter(|node| node["aria"]["role"] == "Tab" && node["aria"]["selected"] == true)
            .count();
        assert_eq!(open, 1, "{section:?} is marked in the page list");
        broken.extend(
            tree.broken_controls()
                .into_iter()
                .map(|control| format!("{section:?}: {control}")),
        );
    }
    assert!(broken.is_empty(), "{broken:#?}");
}

#[gpui::test]
fn a_chat_reads_as_messages_with_headings_and_named_controls(cx: &mut gpui::TestAppContext) {
    let (app, cx) = app(cx);
    app.update(cx, |app, cx| {
        app.current_session_path = Some("/sessions/one.jsonl".into());
        app.transcript.load_from(&json!({"messages": [
            {"role": "user", "content": "Fix the parser"},
            {"role": "assistant", "content": [
                {"type": "text", "text": "## The **cause**\n\nA missing check.\n\n```rust\nlet a = 1;\n```"},
                {"type": "toolCall", "id": "t1", "name": "bash", "arguments": {"command": "cargo test"}}
            ]},
            {"role": "toolResult", "toolCallId": "t1", "toolName": "bash",
             "content": [{"type": "text", "text": "ok"}], "isError": false},
            {"role": "assistant", "content": [{"type": "text", "text": "Done."}]}
        ]}));
        cx.notify();
    });
    let tree = Tree::of(cx);
    let you = tree.find("Article", "You");
    assert_eq!(you["aria"]["position_in_set"], 1, "{you:#}");
    tree.find("Article", "pi");
    let back = tree.find("Button", "Back");
    assert_eq!(back["aria"]["disabled"], true, "{back}");
    tree.find("Heading", "The cause");
    tree.find("Label", "Fix the parser");
    tree.find("Label", "A missing check.");
    let broken = tree.broken_controls();
    assert!(broken.is_empty(), "{broken:#?}");
}

#[gpui::test]
fn review_drafts_are_named_rows_with_a_button_that_can_be_pressed(cx: &mut gpui::TestAppContext) {
    use super::review_comments_ui::{DraftKind, ReviewDraft};
    use crate::review_comments::{Anchor, Side};

    let (app, cx) = app(cx);
    app.update(cx, |app, cx| {
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        let comment = ReviewDraft {
            id: "r7k2mq4".into(),
            kind: DraftKind::Comment(Anchor {
                path: "src/move.rs".into(),
                side: Side::New,
                start: 10,
                end: 11,
                quote: vec!["a".into(), "b".into()],
            }),
            body: "This races.\nLock it.".into(),
        };
        let reply = ReviewDraft {
            id: "reply-r3f9aa1".into(),
            kind: DraftKind::Reply {
                thread: "r3f9aa1".into(),
            },
            body: "Still flickers.".into(),
        };
        assert!(app.save_review_draft(comment, cx));
        assert!(app.save_review_draft(reply, cx));
        let long = ReviewDraft {
            id: "reply-r0000l0".into(),
            kind: DraftKind::Reply {
                thread: "r0000l0".into(),
            },
            body: "x".repeat(4_000),
        };
        assert!(app.save_review_draft(long, cx));
    });
    let tree = Tree::of(cx);
    tree.find("Group", "Review comments to send: 3");
    tree.find("Group", "src/move.rs:10–11 This races. Lock it.");
    tree.find("Group", "Reply: Still flickers.");
    tree.find("Group", &format!("Reply: {}…", "x".repeat(200)));
    tree.find("Button", "Remove comment");
    let broken = tree.broken_controls();
    assert!(broken.is_empty(), "{broken:#?}");
}

#[gpui::test]
fn commenting_in_review_is_named(cx: &mut gpui::TestAppContext) {
    use super::review_comments_ui::{DraftKind, ReviewDraft};
    use crate::review_comments::{Anchor, Side};

    let (app, cx) = app(cx);
    cx.simulate_resize(gpui::size(px(1600.), px(900.)));
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            let comment = ReviewDraft {
                id: "r7k2mq4".into(),
                kind: DraftKind::Comment(Anchor {
                    path: "src/lib.rs".into(),
                    side: Side::New,
                    start: 1,
                    end: 1,
                    quote: vec!["one".into()],
                }),
                body: "This races.".into(),
            };
            assert!(app.save_review_draft(comment, cx));
            app.sidepane
                .update(cx, |pane, cx| pane.write_test_comment("half", window, cx));
        });
    });
    cx.run_until_parked();
    let card = cx.debug_bounds("review-draft-open-r7k2mq4").expect("the card");
    let line = gpui::point(card.center().x, card.top() - px(20.));
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_move(line, None, gpui::Modifiers::default());
    let tree = Tree::of(cx);
    tree.find("Button", "Comment on line 1");
    tree.find("Button", "Edit comment: Line 1");
    tree.find("Group", "Line 2");
    tree.find("Alert", "Not saved. Cancel again to discard this comment.");
    let broken = tree.broken_controls();
    assert!(broken.is_empty(), "{broken:#?}");
}

#[gpui::test]
fn review_threads_are_named_open_and_resolved(cx: &mut gpui::TestAppContext) {
    use crate::review_comments::{format, Anchor, Block, Side};

    let (app, cx) = app(cx);
    cx.simulate_resize(gpui::size(px(1600.), px(900.)));
    let block = |thread: &str, line: u32, text: &str| Block::Comment {
        thread: thread.into(),
        anchor: Anchor {
            path: "src/lib.rs".into(),
            side: Side::New,
            start: line,
            end: line,
            quote: vec![text.into()],
        },
        body: format!("About {text}."),
    };
    let sent = format::fold("", &[block("r7k2mq4", 2, "two"), block("r3f9aa1", 1, "one")]);
    let entries = [
        serde_json::json!({
            "type": "message", "id": "u1", "parentId": null,
            "message": {"role": "user", "content": sent}
        }),
        serde_json::json!({
            "type": "custom", "id": "c1", "parentId": "u1", "customType": "orbit:review",
            "data": {"v": 1, "thread": "r3f9aa1", "resolved": true}
        }),
    ];
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.review_log.extend(&entries, Some("c1"));
            app.sidepane
                .update(cx, |pane, cx| pane.write_test_comment("half", window, cx));
            cx.notify();
        });
    });
    cx.run_until_parked();
    let tree = Tree::of(cx);
    // The field, the open thread on its line and the folded one above it.
    tree.find("Button", "Add comment");
    tree.find("Button", "Reply");
    tree.find("Button", "Resolve");
    tree.find("Button", "Reopen");
    tree.find("Group", "Comments on: Line 2");
    tree.find("Group", "Comments on: Line 1");
    let broken = tree.broken_controls();
    assert!(broken.is_empty(), "{broken:#?}");
}

/// The row and the card inside it are two elements; a press lands on the card.
#[gpui::test]
fn a_screen_reader_opens_a_chat_from_the_sidebar(cx: &mut gpui::TestAppContext) {
    let (app, cx) = app(cx);
    // The first disk scan finds no sessions; let it land before adding one.
    cx.simulate_accessibility_activation();
    let path = std::path::PathBuf::from("/sessions/first.jsonl");
    app.update(cx, |app, cx| {
        app.sidebar_visible = true;
        app.workspaces = vec!["/work/a11y".into()];
        app.current_workspace = Some("/work/a11y".into());
        app.sessions = vec![SessionInfo {
            path: path.clone(),
            id: "first".into(),
            cwd: "/work/a11y".into(),
            title: "Fix the parser".into(),
            first_message: String::new(),
            modified: std::time::SystemTime::now(),
        }];
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1200.), px(800.)));
    let tree = Tree::of(cx);
    let broken = tree.broken_controls();
    assert!(broken.is_empty(), "{broken:#?}");
    let row = tree.find("Tab", "Fix the parser");
    let row = row["accesskit_id"].as_str().unwrap().parse().unwrap();
    cx.simulate_accessibility_action(row, gpui::accesskit::Action::Click, None);
    app.read_with(cx, |app, _| assert_eq!(app.current_session_path.as_ref(), Some(&path)));
}

#[gpui::test]
fn the_open_chats_status_is_announced(cx: &mut gpui::TestAppContext) {
    let (app, cx) = app(cx);
    app.update(cx, |app, cx| {
        app.execution.start();
        app.toast_error("The disk is full");
        cx.notify();
    });
    let tree = Tree::of(cx);
    let said: Vec<_> = tree
        .nodes()
        .filter(|node| node["aria"]["role"] == "Status" && node["aria"]["live"] == "Polite")
        .map(|node| node["aria"]["value"].as_str().unwrap_or(""))
        .collect();
    assert!(said.contains(&"Running"), "{said:?}");
    assert!(said.contains(&"The disk is full"), "{said:?}");
}

#[gpui::test]
fn the_palette_says_the_row_the_arrow_keys_are_on(cx: &mut gpui::TestAppContext) {
    let (app, cx) = app(cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.on_toggle_command_palette(&crate::ToggleCommandPalette, window, cx)
        });
    });
    let highlight = |cx: &mut VisualTestContext| {
        let tree = Tree::of(cx);
        let broken = tree.broken_controls();
        assert!(broken.is_empty(), "{broken:#?}");
        let said = tree
            .nodes()
            .find(|node| node["element_id"] == "Name(\"palette-highlight\")")
            .and_then(|node| node["aria"]["value"].as_str())
            .expect("the palette speaks")
            .to_string();
        said
    };
    let first = highlight(cx);
    cx.simulate_keystrokes("down");
    let second = highlight(cx);
    assert!(!first.is_empty() && !second.is_empty());
    assert_ne!(first, second);
}

/// The shared controls, each with a state only the tree can show.
struct Controls {
    secret: Entity<ComposerInput>,
    flips: Rc<Cell<usize>>,
}

impl Render for Controls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::ui::button::{Button, ButtonVariant, IconButton};
        let theme = *theme::get(cx);
        let flips = self.flips.clone();
        div()
            .size_full()
            .child(crate::ui::switch::switch(
                "switch",
                "Check spelling",
                flips.get() % 2 == 1,
                &theme,
                move |window, _| {
                    flips.set(flips.get() + 1);
                    window.refresh();
                },
            ))
            .child(
                Button::new("send", ButtonVariant::Primary)
                    .label("Send")
                    .tip("Send (⌘↵)")
                    .disabled(true)
                    .render(&theme),
            )
            .child(
                IconButton::new("back", "icons/arrow-left.svg")
                    .tip("Back (⌘[)")
                    .on_click(&theme, |_, _, _| {}),
            )
            .child(self.secret.clone())
            // Clickable, with no role of their own.
            .child(div().id("plain").on_click(|_, _, _| {}).child("Open file"))
            .child(
                div()
                    .id("row")
                    .on_click(|_, _, _| {})
                    .child("A row")
                    .child(Button::new("inner", ButtonVariant::Ghost).label("Delete").render(&theme)),
            )
    }
}

#[gpui::test]
fn shared_controls_carry_their_name_state_and_action(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let flips = Rc::new(Cell::new(0));
    let (controls, cx) = cx.add_window_view({
        let flips = flips.clone();
        move |_, cx| Controls {
            secret: cx.new(|cx| {
                ComposerInput::new(cx)
                    .with_masked(true)
                    .with_max_lines(1)
                    .with_text("hunter2")
            }),
            flips,
        }
    });

    let tree = Tree::of(cx);
    let send = &tree.find("Button", "Send")["aria"];
    assert!(send["description"].is_null(), "the label is not said twice: {send}");
    assert_eq!(send["keyboard_shortcut"], "⌘↵", "{send}");
    assert_eq!(send["disabled"], true, "{send}");
    tree.find("Button", "Back");
    let switch = tree.find("Switch", "Check spelling");
    assert_eq!(switch["aria"]["toggled"], "False", "{switch}");

    // A plain click listener makes a button; one that holds another control is
    // a group, or a screen reader would hide what is inside it.
    let plain = tree.find("Button", "Open file");
    assert_eq!(plain["aria"]["on_action"][0], "Click", "{plain}");
    tree.find("Group", "A row Delete");
    tree.find("Button", "Delete");

    let secret = tree
        .nodes()
        .find(|node| node["aria"]["role"] == "PasswordInput")
        .expect("the secret field");
    assert!(secret["aria"]["on_action"].to_string().contains("SetValue"));
    assert_eq!(secret["aria"]["value"].as_str().map(|v| v.chars().count()), Some(7));
    assert!(!tree.0.to_string().contains("hunter2"), "a secret never reaches the tree");

    // What a screen reader asks for happens.
    let id = |node: &Value| node["accesskit_id"].as_str().unwrap().parse().unwrap();
    let (switch, secret) = (id(switch), id(secret));
    cx.simulate_accessibility_action(switch, gpui::accesskit::Action::Click, None);
    assert_eq!(flips.get(), 1);
    cx.simulate_accessibility_action(
        secret,
        gpui::accesskit::Action::SetValue,
        Some(gpui::accesskit::ActionData::Value("swordfish".into())),
    );
    let typed = controls.read_with(cx, |controls, cx| controls.secret.read(cx).text());
    assert_eq!(typed, "swordfish");
}

#[gpui::test]
fn editing_a_shortcut_is_named_and_announced(cx: &mut gpui::TestAppContext) {
    use super::shortcuts_ui::RecordTarget;
    use crate::commands::CommandId;
    let (app, cx) = app(cx);
    let start = |target: RecordTarget, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.settings_open = true;
                app.settings_section = SettingsSection::Shortcuts;
                app.start_recording(target, window, cx);
            })
        });
        cx.run_until_parked();
    };
    let said = |expected: String, cx: &mut VisualTestContext| {
        let tree = Tree::of(cx);
        assert!(
            tree.nodes().any(|node| node["aria"]["role"] == "Status"
                && node["aria"]["value"].as_str() == Some(&expected)),
            "nothing says {expected:?}"
        );
        let broken = tree.broken_controls();
        assert!(broken.is_empty(), "{broken:#?}");
        tree
    };
    let worktrees = crate::commands::title(CommandId::OpenWorktrees, false);

    start(RecordTarget::Command(CommandId::OpenWorktrees), cx);
    said(tr!("shortcut.recording"), cx).find("Group", &worktrees);

    cx.simulate_keystrokes("secondary-a");
    let keys = crate::platform::shortcuts::label("secondary-a");
    said(tr!("shortcut.reserved", keys = keys), cx);

    cx.simulate_keystrokes("secondary-j");
    let keys = crate::platform::shortcuts::label("secondary-j");
    let terminal = crate::commands::title(CommandId::ToggleTerminal, false);
    let conflict = tr!("shortcut.used_by", keys = keys.clone(), commands = terminal.clone());
    let tree = said(conflict, cx);
    tree.find("Button", &tr!("shortcut.replace"));
    tree.find("Button", &tr!("shortcut.remove", keys = keys, command = terminal.clone()));
    // An icon is named in full; a button with words keeps them as its name.
    tree.find("Button", &tr!("shortcut.add_for", command = terminal));
    let described = tr!("shortcut.add_for", command = worktrees);
    assert!(tree
        .nodes()
        .any(|node| node["aria"]["description"].as_str() == Some(&described)));

    start(RecordTarget::Filter, cx);
    said(tr!("shortcut.recording"), cx);
}
