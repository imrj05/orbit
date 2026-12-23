//! Export the whole session as one HTML page (`export_html`).
//!
//! pi builds the page and writes it on its own machine, replacing whatever is
//! at the path it is given. So it writes into a private folder, and Orbit
//! copies the page to the chosen place without ever replacing a file.

use super::*;
use std::path::Path;

/// An export pi is writing.
pub(super) struct HtmlExport {
    request_id: String,
    /// Holds the page until it is copied; removed when this is dropped.
    folder: tempfile::TempDir,
    destination: PathBuf,
}

impl HtmlExport {
    fn page(folder: &Path) -> PathBuf {
        folder.join("session.html")
    }
}

/// Copy the page to a new file only; never replace one silently.
fn save_page(page: &Path, destination: &Path) -> std::io::Result<()> {
    let mut from = std::fs::File::open(page)?;
    let mut to = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    std::io::copy(&mut from, &mut to)?;
    Ok(())
}

impl OrbitApp {
    /// The open session has content and is a file on this machine. pi writes an export where
    /// it runs, and a parent is found by its path, so neither works for a
    /// session on a server.
    pub(super) fn has_local_session(&self) -> bool {
        self.current_session_path.is_some()
            && self.remote.is_none()
            && !self.transcript.is_empty()
    }

    pub(super) fn export_session_html(&mut self, cx: &mut Context<Self>) {
        if !self.has_local_session() {
            return;
        }
        let session = self.current_session_path.clone();
        let title = tr!("transcript_export.html_title").to_string();
        let disclosure = tr!("transcript_export.html_disclosure").to_string();
        cx.spawn(async move |this, cx| {
            let answer = rfd::AsyncMessageDialog::new()
                .set_title(title)
                .set_description(disclosure)
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show()
                .await;
            if answer != rfd::MessageDialogResult::Ok {
                return;
            }
            let Some(handle) = rfd::AsyncFileDialog::new()
                .set_file_name("orbit-session.html")
                .add_filter("HTML", &["html"])
                .save_file()
                .await
            else {
                return;
            };
            let destination = handle.path().to_path_buf();
            let _ = this.update(cx, |app, cx| {
                // The dialogs named the session that was open; never export
                // a different one.
                if app.current_session_path != session {
                    app.toast_warning(tr!("transcript_export.html_session_changed"));
                    cx.notify();
                    return;
                }
                app.request_html_export(destination, cx);
            });
        })
        .detach();
    }

    /// Ask pi for the page.
    pub(super) fn request_html_export(&mut self, destination: PathBuf, cx: &mut Context<Self>) {
        let folder = match super::transcript_export::private_tempdir() {
            Ok(folder) => folder,
            Err(error) => {
                self.html_export_failed(error.to_string(), cx);
                return;
            }
        };
        let page = HtmlExport::page(folder.path());
        let request = self.send_tracked(
            CommandBody::ExportHtml {
                output_path: Some(page.to_string_lossy().into_owned()),
            },
            "export_html",
        );
        // Beside any export pi is still writing: each has its own folder.
        self.html_exports.extend(request.map(|request_id| HtmlExport {
            request_id,
            folder,
            destination,
        }));
        cx.notify();
    }

    pub(super) fn on_html_export_response(
        &mut self,
        id: &str,
        success: bool,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self
            .html_exports
            .iter()
            .position(|export| export.request_id == id)
        else {
            return;
        };
        let export = self.html_exports.remove(at);
        if !success {
            let error = error.map_or_else(|| tr!("runtime.unspecified_error"), str::to_string);
            self.html_export_failed(error, cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let destination = export.destination.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    save_page(&HtmlExport::page(export.folder.path()), &export.destination)
                })
                .await;
            let _ = this.update(cx, |app, cx| match result {
                Ok(()) => {
                    app.toast_success(tr!(
                        "transcript_export.html_saved",
                        path = destination.display().to_string()
                    ));
                    cx.notify();
                }
                Err(error) => app.html_export_failed(error.to_string(), cx),
            });
        })
        .detach();
    }

    fn html_export_failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.toast_error(tr!("transcript_export.html_failed", error = error));
        cx.notify();
    }
}
