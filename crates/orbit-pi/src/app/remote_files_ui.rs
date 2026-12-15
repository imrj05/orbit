//! Remote Explorer and composer mentions share the panel's session-relative
//! index. The local editor stays alive separately, including any dirty tabs.

use super::*;
use crate::explorer::{
    panel::RemoteExplorerRequest, tree::TreeIndex, walk::Snapshot, FileViewer, ProjectPanel,
};
use crate::mentions::MentionIndex;

fn indexes(mut snapshot: Snapshot, show_hidden: bool) -> (TreeIndex, MentionIndex) {
    let mentions = MentionIndex::build(&snapshot.dirs, &snapshot.files);
    if !show_hidden {
        let visible = |path: &String| !path.split('/').any(|part| part.starts_with('.'));
        snapshot.files.retain(visible);
        snapshot.dirs.retain(visible);
    }
    (TreeIndex::build(snapshot, Default::default()), mentions)
}

impl OrbitApp {
    pub(super) fn active_viewer(&self) -> &Entity<FileViewer> {
        if self.remote.is_some() {
            &self.remote_viewer
        } else {
            &self.file_viewer
        }
    }

    pub(super) fn sync_explorer_target(&self, cx: &mut Context<Self>) {
        if self.remote.is_some()
            && self.project_panel.read(cx).remote_host() == self.remote.as_ref()
        {
            return;
        }
        self.reset_explorer_target(cx);
    }

    /// Starting a new session on the same account and folder also retires
    /// the old preview and any in-flight response.
    pub(super) fn reset_explorer_target(&self, cx: &mut Context<Self>) {
        if self.remote.is_some() || self.project_panel.read(cx).remote_host().is_some() {
            self.remote_viewer
                .update(cx, |viewer, cx| viewer.clear_remote(cx));
            if self.file_viewer.read(cx).is_open() {
                self.file_viewer.update(cx, |viewer, cx| viewer.hide(cx));
            }
        }
        self.project_panel
            .update(cx, |panel, cx| match &self.remote {
                Some(host) => panel.reset_target(None, Some(host.clone()), cx),
                None => panel.set_workspace(
                    self.current_workspace
                        .clone()
                        .or_else(|| std::env::current_dir().ok()),
                    cx,
                ),
            });
    }

    pub(super) fn on_remote_explorer_request(
        &mut self,
        panel: Entity<ProjectPanel>,
        request: &RemoteExplorerRequest,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = &self.remote else { return };
        match request {
            RemoteExplorerRequest::List {
                host,
                generation,
                show_hidden,
            } => {
                if host != active || cfg!(test) {
                    return;
                }
                let host = host.clone();
                let generation = *generation;
                let show_hidden = *show_hidden;
                let secret = self.remote_secret(&host);
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            crate::remote_hosts::list_files(&host, secret.as_deref())
                                .map(|snapshot| indexes(snapshot, show_hidden))
                        })
                        .await;
                    let _ = this.update(cx, |_, cx| {
                        panel.update(cx, |panel, cx| {
                            panel.finish_remote_list(generation, result, cx)
                        });
                        // The composer may be waiting on its first @ query.
                        cx.notify();
                    });
                })
                .detach();
            }
            RemoteExplorerRequest::Open { host, relative } => {
                if host != active || self.settings_open {
                    return;
                }
                let secret = self.remote_secret(host);
                self.git_open = false;
                self.usage_open = false;
                self.worktrees_open = false;
                self.remote_viewer.update(cx, |viewer, cx| {
                    viewer.show_remote(host.clone(), relative.clone(), secret, cx);
                });
                self.sync_terminal_active(cx);
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiding_dotfiles_in_explorer_does_not_remove_mentions() {
        let snapshot = Snapshot {
            dirs: vec![".config".into(), "src".into()],
            files: vec![".config/app.yml".into(), "src/main.rs".into()],
            truncated: true,
        };
        let (tree, mentions) = indexes(snapshot.clone(), false);
        assert!(tree.truncated);
        assert_eq!(tree.file_count, 1);
        assert_eq!(tree.root.children[0].name, "src");
        assert_eq!(mentions.query("app.yml", 10), [".config/app.yml"]);
        assert_eq!(indexes(snapshot, true).0.file_count, 2);
    }
}
