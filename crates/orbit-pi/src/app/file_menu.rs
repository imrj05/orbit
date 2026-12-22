//! What a click on a file in the transcript does, and the text menu's file items (issue #199): Open, Reveal in File
//! Manager, Copy Path and Save a Copy As… on a path the agent wrote. The
//! transcript only spots the path; this resolves it against the session's
//! folder and does the file work off the UI thread, reporting through toasts.
use super::*;
use crate::explorer::viewer;
use crate::transcript_view::{FileAction, FileOpener};

/// What a path turned out to be, read off the UI thread.
pub(super) struct FileTarget {
    pub(super) is_dir: bool,
    /// The path inside the project folder, `/`-separated; `None` outside it.
    pub(super) in_project: Option<String>,
    /// The in-app viewer has something to show for it.
    pub(super) viewable: bool,
}

/// Look `path` up on disk; `None` when nothing is there. Both sides are
/// canonical before they are compared, so neither `..` nor a symlink makes an
/// outside file count as the project's.
pub(super) fn inspect(path: &Path, root: &Path) -> Option<FileTarget> {
    let meta = std::fs::metadata(path).ok()?;
    let in_project = path
        .canonicalize()
        .ok()
        .zip(root.canonicalize().ok())
        .and_then(|(path, root)| {
            let relative = path.strip_prefix(root).ok()?;
            Some(relative.to_string_lossy().replace('\\', "/"))
        });
    Some(FileTarget {
        is_dir: meta.is_dir(),
        in_project,
        viewable: meta.is_file() && viewer::can_show(path, meta.len()),
    })
}

impl OrbitApp {
    /// Handed to the transcript each frame. A remote session's files are on
    /// the server, not this machine, so it gets no file items at all.
    pub(super) fn file_opener(&self, cx: &Context<Self>) -> Option<FileOpener> {
        if self.remote.is_some() {
            return None;
        }
        let this = cx.weak_entity();
        Some(Rc::new(move |written, action, _, cx| {
            this.update(cx, |app, cx| app.run_file_action(written, action, cx))
                .ok();
        }))
    }

    /// The open project's files, once its index is built.
    pub(super) fn project_files(&self) -> Option<crate::mentions::ProjectFiles> {
        let root = self.current_workspace.clone()?;
        if self.remote.is_some() || self.mention_index_workspace.as_ref() != Some(&root) {
            return None;
        }
        let index = self.mention_index.clone()?;
        Some(crate::mentions::ProjectFiles { root, index })
    }

    pub(super) fn run_file_action(
        &mut self,
        written: String,
        action: FileAction,
        cx: &mut Context<Self>,
    ) {
        let root = self.workspace_dir();
        // The agent often names a file by its last part (`usage/view.rs`), which
        // only the index can place.
        let known = self
            .project_files()
            .and_then(|files| files.find(&written).map(|path| root.join(path)));
        let path = known.unwrap_or_else(|| {
            crate::path_ref::resolve(&written, &root, &crate::platform::home_dir())
        });
        if action == FileAction::CopyPath {
            cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
            self.toast_success(tr!("transcript.path_copied"));
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let (probe, base) = (path.clone(), root.clone());
            let target = cx
                .background_executor()
                .spawn(async move { inspect(&probe, &base) })
                .await;
            let Some(FileTarget {
                is_dir,
                in_project,
                viewable,
            }) = target
            else {
                let _ = this.update(cx, |app, cx| {
                    app.toast_warning(tr!(
                        "transcript.file_missing",
                        path = path.display().to_string()
                    ));
                    cx.notify();
                });
                return;
            };
            let shown = in_project
                .filter(|_| !is_dir && (viewable || action == FileAction::View));
            match action {
                FileAction::View | FileAction::Open if shown.is_some() => {
                    let relative = shown.unwrap_or_default();
                    let _ = this.update(cx, |app, cx| {
                        app.open_file_in_viewer(root.join(&relative), relative, cx);
                    });
                }
                FileAction::Open => {
                    cx.update(|cx| cx.open_with_system(&path));
                }
                // A click on a folder, or on a file outside the project, shows
                // where it is.
                FileAction::View | FileAction::Reveal => {
                    let target = path.clone();
                    cx.background_executor()
                        .spawn(async move { crate::platform::reveal_in_file_manager(&target) })
                        .await;
                }
                FileAction::SaveAs if is_dir => {
                    let _ = this.update(cx, |app, cx| {
                        app.toast_info(tr!("transcript.save_folder_unsupported"));
                        cx.notify();
                    });
                }
                FileAction::SaveAs => {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let Some(handle) = rfd::AsyncFileDialog::new()
                        .set_file_name(name)
                        .save_file()
                        .await
                    else {
                        return;
                    };
                    let target = handle.path().to_path_buf();
                    let source = path.clone();
                    let copied = cx
                        .background_executor()
                        .spawn(async move { std::fs::copy(&source, &target).map(|_| target) })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        match copied {
                            Ok(target) => app.toast_success(tr!(
                                "transcript.file_saved",
                                path = target.display().to_string()
                            )),
                            Err(err) => app.toast_error(tr!(
                                "transcript.file_save_failed",
                                error = err.to_string()
                            )),
                        }
                        cx.notify();
                    });
                }
                FileAction::CopyPath => {}
            }
        })
        .detach();
    }
}
