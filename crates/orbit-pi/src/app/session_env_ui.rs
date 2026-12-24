//! Session details: the instruction files the agent reads for this folder and
//! the MCP servers it can reach.

use std::path::{Path, PathBuf};

use super::session::{SESSION_DETAILS_ROW_H, SESSION_DETAILS_TEXT};
use super::*;
use gpui::Div;

use crate::mcp::McpServerStatus;
use crate::theme::tokens::DynamicSpacing;
use crate::ui::prelude::*;
use crate::ui::row::{list_row, RowState};

/// Servers listed before the rest fold behind "Show more".
const SERVERS_SHOWN: usize = 3;

/// The names pi looks for in each folder; the first one found wins.
const INSTRUCTION_NAMES: [&str; 5] = [
    "AGENTS.override.md",
    "AGENTS.md",
    "AGENTS.MD",
    "CLAUDE.md",
    "CLAUDE.MD",
];

/// The instruction files read for one workspace.
#[derive(Default)]
pub(super) struct DetailsInstructions {
    pub(super) workspace: PathBuf,
    /// In pi's order: the user's own file first, the nearest folder's last.
    pub(super) files: Vec<PathBuf>,
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn instruction_file(dir: &Path) -> Option<PathBuf> {
    INSTRUCTION_NAMES
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

/// In a worktree nested inside its main checkout, the main checkout's file:
/// pi skips it, because the worktree carries its own copy.
fn shadowed_file(cwd: &Path) -> Option<PathBuf> {
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists())?;
    // A directory here is an ordinary checkout, which the read then refuses.
    let link = std::fs::read_to_string(root.join(".git")).ok()?;
    let git_dir = root.join(link.trim().strip_prefix("gitdir:")?.trim());
    let common = std::fs::read_to_string(git_dir.join("commondir")).ok()?;
    let common = canonical(&git_dir.join(common.trim()));
    let main = common.parent()?;
    let worktree = canonical(root);
    if worktree == main || !worktree.starts_with(main) || canonical(&main.join(".git")) != common {
        return None;
    }
    Some(main.join(instruction_file(root)?.file_name()?))
}

/// The instruction files pi loads for `cwd`, by its own rules
/// (`loadProjectContextFiles`): the agent folder's, then one per folder from
/// the filesystem root down to `cwd`.
fn instruction_files(cwd: &Path, agent_dir: &Path) -> Vec<PathBuf> {
    let shadowed = shadowed_file(cwd);
    let mut seen = Vec::new();
    let mut fresh = |path: &PathBuf| {
        let key = canonical(path);
        let fresh = !seen.contains(&key);
        seen.push(key);
        fresh
    };
    let mut files: Vec<PathBuf> = instruction_file(agent_dir).into_iter().collect();
    files.iter().for_each(|path| {
        fresh(path);
    });
    let mut project: Vec<PathBuf> = cwd
        .ancestors()
        .filter_map(|dir| {
            let path = instruction_file(dir)?;
            let real = canonical(dir).join(path.file_name()?);
            (shadowed.as_ref() != Some(&real)).then_some(path)
        })
        .filter(|path| fresh(path))
        .collect();
    project.reverse();
    files.append(&mut project);
    files
}

/// Servers that need the reader come first, so folding never hides one.
fn needs_attention(status: McpServerStatus) -> bool {
    matches!(status, McpServerStatus::Failed | McpServerStatus::NeedsAuth)
}

impl OrbitApp {
    /// Re-read which instruction files apply, if the panel is open.
    pub(super) fn refresh_details_instructions(&mut self, cx: &mut Context<Self>) {
        if !self.session_details_open || self.remote.is_some() {
            return;
        }
        let Some(workspace) = self.current_workspace.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move {
                    let files = instruction_files(&workspace, &crate::pi_install::agent_dir());
                    DetailsInstructions { workspace, files }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.current_workspace.as_ref() == Some(&read.workspace) {
                    app.details_instructions = read;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The instruction files in force; a click opens the nearest one. `None`
    /// for a remote session, whose files are the host's.
    pub(super) fn instructions_row(&self, theme: Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let read = &self.details_instructions;
        if self.remote.is_some() || self.current_workspace.as_ref() != Some(&read.workspace) {
            return None;
        }
        let nearest = read.files.last()?.clone();
        let name = nearest.file_name()?.to_string_lossy().into_owned();
        let value = match read.files.len() - 1 {
            0 => name.clone(),
            more => format!("{name} +{more}"),
        };
        let paths: Vec<String> = read
            .files
            .iter()
            .map(|path| crate::skills::display_path(path))
            .collect();
        let this = cx.entity();
        let row = Self::details_row(
            "sess-instructions",
            "icons/file.svg",
            tr!("session.instructions"),
            Some(value),
            theme,
        )
        .debug_selector(|| "sess-instructions".into())
        .tip(paths.join("\n"))
        .on_click(move |_, _, cx| {
            this.update(cx, |app, cx| {
                app.open_file_in_viewer(nearest.clone(), name.clone(), cx)
            });
        });
        Some(list_row(row, "sess-instructions", RowState::Rest, &theme))
    }

    /// The enabled MCP servers and how each one stands; a click opens that
    /// server in Settings. `None` without any, and for a remote session, whose
    /// servers are the host's.
    pub(super) fn servers_section(&self, theme: Theme, cx: &Context<Self>) -> Option<Div> {
        if self.remote.is_some() {
            return None;
        }
        let mut servers: Vec<(String, McpServerStatus)> = self
            .mcp
            .servers()
            .iter()
            .filter(|server| server.def.enabled)
            .map(|server| (server.name.clone(), self.mcp.runtime(&server.name).status))
            .collect();
        if servers.is_empty() {
            return None;
        }
        servers.sort_by_key(|(_, status)| !needs_attention(*status));
        // Folding a single server would trade its row for another row.
        let folds = servers.len() > SERVERS_SHOWN + 1;
        let hidden = servers.len() - SERVERS_SHOWN.min(servers.len());
        if folds && !self.details_all_servers {
            servers.truncate(SERVERS_SHOWN);
        }
        let this = cx.entity();
        let rows = servers.into_iter().map(|(name, status)| {
            let id = SharedString::from(format!("sess-server-{name}"));
            let ink = match status {
                McpServerStatus::Failed => theme.error,
                McpServerStatus::NeedsAuth => theme.warning,
                _ => theme.text_muted,
            };
            let this = this.clone();
            let row = Self::details_line(id.clone(), "icons/tools/mcp.svg", theme)
                .debug_selector({
                    let id = id.clone();
                    move || id.to_string()
                })
                .child(
                    Self::details_ends(theme)
                        .child(
                            div()
                                .max_w_full()
                                .truncate()
                                .text_color(theme.text_primary)
                                .child(name.clone()),
                        )
                        // Not asked yet is not a status worth a word.
                        .when(status != McpServerStatus::Unknown, |line| {
                            line.child(
                                div()
                                    .max_w_full()
                                    .truncate()
                                    .text_color(ink)
                                    .child(tr!(status.label_key())),
                            )
                        }),
                )
                .on_click(move |_, _, cx| {
                    this.update(cx, |app, cx| {
                        app.mcp_popup_open_settings(Some(name.clone()), cx)
                    });
                });
            list_row(row, id, RowState::Rest, &theme)
        });
        let section = Self::details_section(tr!("session.mcp_servers"), true, theme)
            .debug_selector(|| "sess-servers".into())
            .children(rows);
        let this = this.clone();
        Some(section.children(folds.then(|| {
            let row = div()
                .id("sess-servers-more")
                .debug_selector(|| "sess-servers-more".into())
                .min_h(theme.ui_px(SESSION_DETAILS_ROW_H))
                .px(DynamicSpacing::Base12.px(&theme))
                .flex()
                .items_center()
                .text_size(SESSION_DETAILS_TEXT.px(&theme))
                .text_color(theme.text_muted)
                .child(if self.details_all_servers {
                    tr!("sidebar.show_less")
                } else {
                    tr!("session.show_more", count = hidden)
                })
                .on_click(move |_, _, cx| {
                    this.update(cx, |app, cx| {
                        app.details_all_servers = !app.details_all_servers;
                        cx.notify();
                    });
                });
            list_row(row, "sess-servers-more", RowState::Rest, &theme)
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    /// Files under `root` only: a developer's own home may hold one too.
    fn under(root: &Path, cwd: &Path) -> Vec<PathBuf> {
        instruction_files(cwd, &root.join("agent"))
            .into_iter()
            .filter(|path| path.starts_with(root))
            .collect()
    }

    #[test]
    fn one_file_per_folder_the_users_first_and_the_nearest_last() {
        let temp = tempfile::tempdir().unwrap();
        let root = canonical(temp.path());
        let own = write(root.join("agent/AGENTS.md"), "");
        let outer = write(root.join("repo/CLAUDE.md"), "");
        let inner = write(root.join("repo/app/AGENTS.md"), "");
        write(root.join("repo/app/CLAUDE.md"), "loses to AGENTS.md");
        assert_eq!(under(&root, &root.join("repo/app")), [own, outer, inner]);
    }

    #[test]
    fn a_nested_worktree_uses_its_own_copy_only() {
        let temp = tempfile::tempdir().unwrap();
        let root = canonical(temp.path());
        write(root.join("repo/AGENTS.md"), "");
        write(root.join("repo/.git/worktrees/x/commondir"), "../..\n");
        let copy = write(root.join("repo/trees/x/AGENTS.md"), "");
        write(
            root.join("repo/trees/x/.git"),
            &format!("gitdir: {}\n", root.join("repo/.git/worktrees/x").display()),
        );
        assert_eq!(under(&root, &root.join("repo/trees/x")), [copy]);
    }
}
