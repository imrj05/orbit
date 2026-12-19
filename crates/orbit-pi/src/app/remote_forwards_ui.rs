//! Per-host loopback forwards and confirmed previews.
//!
//! Each forward is a dedicated `ssh -N -L 127.0.0.1:local:127.0.0.1:remote`
//! process owned by the app. A detected loopback port is only an offer: the
//! user confirms in the shared card, Orbit starts the forward, waits for the
//! local listener, and only then opens its own `http://127.0.0.1:local/` URL.
//! No URL printed by a command is ever opened.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use super::confirm_ui::PendingConfirm;
use super::mcp_ui::mcp_text_button;
use super::ssh_auth_ui::AuthThen;
use super::*;
use crate::remote_hosts::RemoteHost;
use crate::remote_ports;
use crate::theme::tokens::{input, DynamicSpacing, TextSize};
use crate::ui::banner::{Banner, BannerTone};
use crate::ui::button::ButtonVariant;
use crate::ui::dialog::modal_button;
use crate::ui::field::TextField;
use crate::ui::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DetectedPort {
    pub(crate) host: String,
    pub(crate) port: u16,
}

/// The request carried through the connection check so password prompts and
/// host-key approval work exactly as for a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ForwardRequest {
    pub(crate) host: RemoteHost,
    pub(crate) remote_port: u16,
    pub(crate) local_port: u16,
    pub(crate) preview: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RemoteForwardStatus {
    Starting,
    Running,
    Conflict(String),
    Failed(String),
}

impl RemoteForwardStatus {
    fn label(&self) -> String {
        match self {
            Self::Starting => tr!("remote_ports.starting"),
            Self::Running => tr!("remote_ports.running"),
            Self::Conflict(_) => tr!("remote_ports.conflict"),
            Self::Failed(_) => tr!("remote_ports.failed"),
        }
    }

    fn detail(&self) -> Option<&str> {
        match self {
            Self::Conflict(message) | Self::Failed(message) => Some(message),
            Self::Starting | Self::Running => None,
        }
    }
}

pub(crate) struct RemoteForward {
    pub(crate) id: u64,
    pub(crate) host: RemoteHost,
    pub(crate) remote_port: u16,
    pub(crate) local_port: u16,
    pub(crate) status: RemoteForwardStatus,
    child: Option<Child>,
    open_preview: bool,
    /// A regular file for ssh stderr. Never a pipe on the UI thread: a
    /// ProxyCommand grandchild can keep a pipe open after ssh exits.
    log: PathBuf,
}

impl RemoteForward {
    pub(crate) fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.local_port)
    }
}

impl Drop for RemoteForward {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
        if !self.log.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.log);
        }
    }
}

pub(crate) struct RemoteForwardEditor {
    pub(crate) host: RemoteHost,
    pub(crate) remote: Entity<ComposerInput>,
    pub(crate) local: Entity<ComposerInput>,
    pub(crate) error: Option<String>,
}

impl OrbitApp {
    // ── detection ──────────────────────────────────────────────────

    /// Called from `ToolExecutionEnd` for the active remote session. Shell
    /// output can only add an offer; it never starts a forward or opens a URL.
    pub(super) fn observe_remote_tool_end(&mut self, value: &Value, cx: &mut Context<Self>) {
        let Some(host) = self.remote.as_ref() else {
            return;
        };
        let tool = value
            .get("toolName")
            .and_then(Value::as_str)
            .or_else(|| value.get("tool").and_then(Value::as_str));
        if !tool.is_some_and(remote_ports::is_shell_tool) {
            return;
        }
        let Some(text) = remote_ports::tool_result_text(value) else {
            return;
        };
        let host_name = host.name.clone();
        let mut changed = false;
        for port in remote_ports::detect_ports(&text) {
            let known = self
                .detected_ports
                .iter()
                .any(|detected| detected.host == host_name && detected.port == port);
            let forwarded = self
                .remote_forwards
                .iter()
                .any(|forward| forward.host.name == host_name && forward.remote_port == port);
            if !known && !forwarded {
                self.detected_ports.push(DetectedPort {
                    host: host_name.clone(),
                    port,
                });
                changed = true;
            }
        }
        if changed {
            // Keep the offer list bounded per host.
            let mut seen = 0;
            self.detected_ports.retain(|detected| {
                if detected.host != host_name {
                    return true;
                }
                seen += 1;
                seen <= 12
            });
            cx.notify();
        }
    }

    /// Close forwards and drop offers whose host entry was removed or switched
    /// off: an orphan forward would have no Close control left in Settings.
    pub(super) fn prune_remote_forwards(&mut self, hosts: &[RemoteHost]) {
        self.remote_forwards.retain(|forward| {
            hosts
                .iter()
                .any(|host| host.enabled && host.account_key() == forward.host.account_key())
        });
        self.detected_ports.retain(|detected| {
            hosts
                .iter()
                .any(|host| host.enabled && host.name == detected.host)
        });
    }

    pub(super) fn dismiss_detected_port(&mut self, host: &str, port: u16, cx: &mut Context<Self>) {
        self.detected_ports
            .retain(|detected| detected.host != host || detected.port != port);
        cx.notify();
    }

    /// Ask before starting a forward and previewing a detected port.
    pub(super) fn request_port_preview(
        &mut self,
        host: RemoteHost,
        port: u16,
        cx: &mut Context<Self>,
    ) {
        self.request_confirm(
            PendingConfirm::PreviewPort {
                host,
                remote_port: port,
                local_port: port,
            },
            cx,
        );
    }

    // ── manual forward dialog ──────────────────────────────────────

    pub(super) fn open_remote_forward_editor(
        &mut self,
        host: RemoteHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.remote_forward_editor.is_some() {
            return;
        }
        let remote = cx.new(|cx| {
            ComposerInput::new(cx)
                .with_element_id("remote-forward-remote")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
                .with_placeholder("3000")
        });
        let local = cx.new(|cx| {
            ComposerInput::new(cx)
                .with_element_id("remote-forward-local")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
                .with_placeholder(tr!("remote_ports.local_same"))
        });
        let focus = remote.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.remote_forward_editor = Some(RemoteForwardEditor {
            host,
            remote,
            local,
            error: None,
        });
        cx.notify();
    }

    pub(super) fn close_remote_forward_editor(&mut self, cx: &mut Context<Self>) {
        if self.remote_forward_editor.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn save_remote_forward_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.remote_forward_editor.as_ref() else {
            return;
        };
        if crate::composer::any_composing(cx, &[&editor.remote, &editor.local]) {
            return;
        }
        let remote_text = editor.remote.read(cx).text().trim().to_string();
        let local_text = editor.local.read(cx).text().trim().to_string();
        let remote_port = match remote_text.parse::<u16>() {
            Ok(port) if port > 0 => port,
            _ => {
                if let Some(editor) = self.remote_forward_editor.as_mut() {
                    editor.error = Some(tr!("remote_ports.invalid_remote"));
                }
                cx.notify();
                return;
            }
        };
        let local_port = if local_text.is_empty() {
            remote_port
        } else {
            match local_text.parse::<u16>() {
                Ok(port) if port > 0 => port,
                _ => {
                    if let Some(editor) = self.remote_forward_editor.as_mut() {
                        editor.error = Some(tr!("remote_ports.invalid_local"));
                    }
                    cx.notify();
                    return;
                }
            }
        };
        let Some(editor) = self.remote_forward_editor.take() else {
            return;
        };
        self.run_remote_probe(
            editor.host.clone(),
            AuthThen::Forward(ForwardRequest {
                host: editor.host,
                remote_port,
                local_port,
                preview: false,
            }),
            0,
            cx,
        );
    }

    pub(super) fn remote_forward_layer(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let theme = theme.for_floating();
        let editor = self.remote_forward_editor.as_ref()?;
        let field = |label: String, input: Entity<ComposerInput>, hint: Option<String>| {
            div()
                .flex()
                .flex_col()
                .gap(input::gap(&theme))
                .child(
                    input_label(label, &theme)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary),
                )
                .child(TextField::new(input, theme.background).render(&theme))
                .children(hint.map(|hint| {
                    div()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(hint)
                }))
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(field(
                tr!("remote_ports.remote_port"),
                editor.remote.clone(),
                Some(tr!("remote_ports.remote_hint")),
            ))
            .child(field(
                tr!("remote_ports.local_port"),
                editor.local.clone(),
                Some(tr!("remote_ports.local_hint")),
            ));
        if let Some(error) = &editor.error {
            body = body.child(Banner::note(BannerTone::Error, error.clone(), &theme));
        }
        let footer = div()
            .flex_none()
            .px(crate::theme::tokens::modal::footer_padding(&theme))
            .py(crate::theme::tokens::modal::footer_padding(&theme))
            .flex()
            .items_center()
            .gap(crate::theme::tokens::modal::footer_gap(&theme))
            .border_t_1()
            .border_color(theme.hairline())
            .child(div().flex_1())
            .child({
                let this = this.clone();
                modal_button(
                    "remote-forward-cancel",
                    tr!("remote_hosts.cancel"),
                    ButtonVariant::Secondary,
                    &self.modal_cancel_focus,
                )
                .on_click(&theme, move |_, _, cx| {
                    this.update(cx, |app, cx| app.close_remote_forward_editor(cx))
                })
            })
            .child({
                let this = this.clone();
                modal_button(
                    "remote-forward-start",
                    tr!("remote_ports.start"),
                    ButtonVariant::Primary,
                    &self.modal_confirm_focus,
                )
                .on_click(&theme, move |_, _, cx| {
                    this.update(cx, |app, cx| app.save_remote_forward_editor(cx))
                })
            });
        let card = crate::ui::dialog::modal_card(&theme)
            .debug_selector(|| "remote-forward-dialog".to_string())
            .modal_width(px(460.))
            .max_h(relative(1.))
            .key_context("Picker")
            .on_action(cx.listener(|app, _: &crate::PickerCancel, _, cx| {
                app.close_remote_forward_editor(cx)
            }))
            .on_action(cx.listener(|app, _: &crate::PickerConfirm, _, cx| {
                app.save_remote_forward_editor(cx)
            }))
            .child(crate::ui::dialog::modal_header(
                &theme,
                tr!("remote_ports.add_title", host = editor.host.name.clone()),
                None,
            ))
            .child(
                div()
                    .id("remote-forward-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(crate::theme::tokens::modal::section_padding_x(
                        &theme, false,
                    ))
                    .py(DynamicSpacing::Base16.px(&theme))
                    .child(body),
            )
            .child(footer);
        Some(
            crate::ui::dialog::modal_scrim(&theme)
                .child(crate::motion::enter(
                    card,
                    "remote-forward-in",
                    &theme,
                    crate::theme::tokens::Motion::Layout,
                    None,
                ))
                .into_any_element(),
        )
    }

    // ── forward lifecycle ──────────────────────────────────────────

    fn forward_failed_entry(
        &mut self,
        request: &ForwardRequest,
        status: RemoteForwardStatus,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let id = self.remote_forward_next_id.max(1);
        self.remote_forward_next_id = id.wrapping_add(1).max(1);
        self.remote_forwards.push(RemoteForward {
            id,
            host: request.host.clone(),
            remote_port: request.remote_port,
            local_port: request.local_port,
            status,
            child: None,
            open_preview: false,
            log: PathBuf::new(),
        });
        self.toast_error(message);
        cx.notify();
    }

    /// Start the dedicated forward after the connection check succeeded.
    pub(super) fn start_remote_forward(&mut self, request: ForwardRequest, cx: &mut Context<Self>) {
        let account = request.host.account_key();
        if self.remote_forwards.iter().any(|forward| {
            forward.host.account_key() == account
                && forward.local_port == request.local_port
                && matches!(
                    forward.status,
                    RemoteForwardStatus::Starting | RemoteForwardStatus::Running
                )
        }) {
            self.toast_warning(tr!(
                "remote_ports.already_forwarded",
                port = request.local_port
            ));
            cx.notify();
            return;
        }
        // Replace an older conflict/failed row for the same local port.
        self.remote_forwards.retain(|forward| {
            !(forward.host.account_key() == account && forward.local_port == request.local_port)
        });
        self.detected_ports.retain(|detected| {
            detected.host != request.host.name || detected.port != request.remote_port
        });
        let bind_error = TcpListener::bind(("127.0.0.1", request.local_port)).err();
        if let Some(error) = bind_error {
            self.forward_failed_entry(
                &request,
                RemoteForwardStatus::Conflict(error.to_string()),
                tr!(
                    "remote_ports.conflict_message",
                    port = request.local_port,
                    error = error.to_string()
                ),
                cx,
            );
            return;
        }
        let target = match request.host.target() {
            Ok(target) => target,
            Err(error) => {
                self.forward_failed_entry(
                    &request,
                    RemoteForwardStatus::Failed(format!("{error:#}")),
                    tr!(
                        "remote_ports.failed_message",
                        host = request.host.name.clone(),
                        error = format!("{error:#}")
                    ),
                    cx,
                );
                return;
            }
        };
        let args = match orbit_rpc::remote::forward_args(
            &target,
            request.local_port,
            request.remote_port,
            self.remote_secret(&request.host).is_some(),
        ) {
            Ok(args) => args,
            Err(error) => {
                self.forward_failed_entry(
                    &request,
                    RemoteForwardStatus::Failed(format!("{error:#}")),
                    tr!(
                        "remote_ports.failed_message",
                        host = request.host.name.clone(),
                        error = format!("{error:#}")
                    ),
                    cx,
                );
                return;
            }
        };
        let id = self.remote_forward_next_id.max(1);
        self.remote_forward_next_id = id.wrapping_add(1).max(1);
        let log =
            std::env::temp_dir().join(format!("orbit-forward-{}-{id}.log", std::process::id()));
        let log_file = match std::fs::File::create(&log) {
            Ok(file) => file,
            Err(error) => {
                self.forward_failed_entry(
                    &request,
                    RemoteForwardStatus::Failed(error.to_string()),
                    tr!(
                        "remote_ports.failed_message",
                        host = request.host.name.clone(),
                        error = error.to_string()
                    ),
                    cx,
                );
                return;
            }
        };
        let mut command = Command::new("ssh");
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(log_file));
        if let Some(secret) = self.remote_secret(&request.host) {
            match crate::remote_hosts::askpass_path() {
                Ok(askpass) => orbit_rpc::remote::apply_password(
                    &mut command,
                    orbit_rpc::remote::SshPassword {
                        askpass: &askpass,
                        secret: &secret,
                    },
                ),
                Err(error) => {
                    let _ = std::fs::remove_file(&log);
                    self.forward_failed_entry(
                        &request,
                        RemoteForwardStatus::Failed(format!("{error:#}")),
                        format!("{error:#}"),
                        cx,
                    );
                    return;
                }
            }
        }
        orbit_rpc::hide_console(&mut command);
        let child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let _ = std::fs::remove_file(&log);
                self.forward_failed_entry(
                    &request,
                    RemoteForwardStatus::Failed(error.to_string()),
                    tr!(
                        "remote_ports.failed_message",
                        host = request.host.name.clone(),
                        error = error.to_string()
                    ),
                    cx,
                );
                return;
            }
        };
        self.remote_forwards.push(RemoteForward {
            id,
            host: request.host,
            remote_port: request.remote_port,
            local_port: request.local_port,
            status: RemoteForwardStatus::Starting,
            child: Some(child),
            open_preview: request.preview,
            log,
        });
        let local_port = request.local_port;
        cx.spawn(async move |this, cx| {
            // Whether the local end accepts connections yet. The timed connect
            // runs off the UI thread; only its answer reaches the poll.
            let mut listening = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let Ok(keep) =
                    this.update(cx, |app, cx| app.poll_remote_forward(id, listening, cx))
                else {
                    break;
                };
                if !keep {
                    break;
                }
                listening = cx
                    .background_executor()
                    .spawn(async move {
                        let addr = SocketAddr::from(([127, 0, 0, 1], local_port));
                        TcpStream::connect_timeout(&addr, Duration::from_millis(50)).is_ok()
                    })
                    .await;
            }
        })
        .detach();
        cx.notify();
    }

    /// One poll of a starting or running forward. `listening` is the result
    /// of the last off-thread connect to its local port; nothing here does
    /// network I/O. Returns whether to keep polling.
    fn poll_remote_forward(&mut self, id: u64, listening: bool, cx: &mut Context<Self>) -> bool {
        let Some(index) = self
            .remote_forwards
            .iter()
            .position(|forward| forward.id == id)
        else {
            return false;
        };
        let log = self.remote_forwards[index].log.clone();
        let exited = {
            let Some(child) = self.remote_forwards[index].child.as_mut() else {
                return false;
            };
            match child.try_wait() {
                Ok(Some(status)) => {
                    let message = std::fs::File::open(&log)
                        .map(|file| {
                            use std::io::Read;
                            let mut text = String::new();
                            let _ = file.take(64 * 1024).read_to_string(&mut text);
                            text
                        })
                        .unwrap_or_default();
                    Some((status, message))
                }
                Ok(None) => None,
                Err(error) => Some((std::process::ExitStatus::default(), error.to_string())),
            }
        };
        if let Some((status, stderr)) = exited {
            self.remote_forwards[index].child = None;
            let detail = stderr
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .map(|line| crate::sessions::cap_chars(line.trim(), 160))
                .unwrap_or_else(|| format!("exit status {status}"));
            let conflict = stderr.contains("Address already in use") || stderr.contains("bind");
            let forward = &self.remote_forwards[index];
            let host = forward.host.name.clone();
            let local = forward.local_port;
            self.remote_forwards[index].status = if conflict {
                RemoteForwardStatus::Conflict(detail.clone())
            } else {
                RemoteForwardStatus::Failed(detail.clone())
            };
            let _ = std::fs::remove_file(&log);
            self.toast_error(if conflict {
                tr!(
                    "remote_ports.conflict_message",
                    port = local,
                    error = detail
                )
            } else {
                tr!("remote_ports.failed_message", host = host, error = detail)
            });
            cx.notify();
            return false;
        }
        if self.remote_forwards[index].status == RemoteForwardStatus::Starting && listening {
            self.remote_forwards[index].status = RemoteForwardStatus::Running;
            if self.remote_forwards[index].open_preview {
                self.remote_forwards[index].open_preview = false;
                let url = self.remote_forwards[index].url();
                if let Err(error) = crate::platform::open_url(&url) {
                    self.toast_error(error);
                } else {
                    self.toast_success(tr!("remote_ports.preview_opened", url = url));
                }
            }
            cx.notify();
        }
        true
    }

    pub(super) fn open_remote_forward_preview(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(forward) = self.remote_forwards.iter().find(|forward| forward.id == id) else {
            return;
        };
        if forward.status != RemoteForwardStatus::Running {
            self.toast_warning(tr!("remote_ports.not_ready"));
            cx.notify();
            return;
        }
        let url = forward.url();
        if let Err(error) = crate::platform::open_url(&url) {
            self.toast_error(error);
        }
        cx.notify();
    }

    pub(super) fn close_remote_forward(&mut self, id: u64, cx: &mut Context<Self>) {
        let before = self.remote_forwards.len();
        self.remote_forwards.retain(|forward| forward.id != id);
        if self.remote_forwards.len() != before {
            self.toast_info(tr!("remote_ports.closed"));
        }
        cx.notify();
    }

    /// Current host's first detected port that has no active forward. Used for
    /// the status-bar offer.
    pub(super) fn current_remote_port_offer(&self) -> Option<(RemoteHost, u16)> {
        let host = self.remote.as_ref()?;
        let active: Vec<u16> = self
            .remote_forwards
            .iter()
            .filter(|forward| {
                forward.host.account_key() == host.account_key()
                    && matches!(
                        forward.status,
                        RemoteForwardStatus::Starting | RemoteForwardStatus::Running
                    )
            })
            .map(|forward| forward.remote_port)
            .collect();
        self.detected_ports
            .iter()
            .find(|detected| detected.host == host.name && !active.contains(&detected.port))
            .map(|detected| (host.clone(), detected.port))
    }

    // ── rendering ──────────────────────────────────────────────────

    pub(super) fn remote_detected_port_chip(
        &self,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (host, port) = self.current_remote_port_offer()?;
        let button = crate::ui::status_bar::status_button(
            "status-remote-port",
            "icons/terminal.svg",
            tr!("remote_ports.preview_chip", port = port),
            &theme,
        )
        .tip(tr!("remote_ports.preview_chip_tip", port = port))
        .debug_selector(|| "status-remote-port".to_string())
        .on_click(cx.listener(move |app, _, _, cx| {
            app.request_port_preview(host.clone(), port, cx);
        }));
        Some(button.into_any_element())
    }

    /// The host card's Port forwards section: active/error rows with Close,
    /// plus detected-port offers with Preview/Dismiss and a manual Add.
    pub(super) fn remote_ports_section(
        &self,
        host: &RemoteHost,
        theme: Theme,
        this: Entity<OrbitApp>,
    ) -> AnyElement {
        let account = host.account_key();
        let forwards: Vec<&RemoteForward> = self
            .remote_forwards
            .iter()
            .filter(|forward| forward.host.account_key() == account)
            .collect();
        let active_remote_ports: Vec<u16> = forwards
            .iter()
            .filter(|forward| {
                matches!(
                    forward.status,
                    RemoteForwardStatus::Starting | RemoteForwardStatus::Running
                )
            })
            .map(|forward| forward.remote_port)
            .collect();
        let detected: Vec<u16> = self
            .detected_ports
            .iter()
            .filter(|detected| detected.host == host.name)
            .map(|detected| detected.port)
            .filter(|port| !active_remote_ports.contains(port))
            .collect();

        let add_host = host.clone();
        let mut header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(DynamicSpacing::Base02.px(&theme))
                    .child(
                        div()
                            .text_size(TextSize::Small.px(&theme))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_secondary)
                            .child(tr!("remote_ports.title")),
                    )
                    .child(
                        div()
                            .text_size(TextSize::XSmall.px(&theme))
                            .text_color(theme.text_muted)
                            .child(tr!("remote_ports.hint")),
                    ),
            );
        header = header.child(mcp_text_button(
            format!("remote-forward-add-{}", host.name),
            tr!("remote_ports.add"),
            theme,
            false,
            this.clone(),
            move |app, window, cx| app.open_remote_forward_editor(add_host.clone(), window, cx),
        ));

        let mut rows = div()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base06.px(&theme))
            .child(header);
        for forward in forwards {
            let id = forward.id;
            let status = forward.status.label();
            let ink = match forward.status {
                RemoteForwardStatus::Running => theme.success,
                RemoteForwardStatus::Starting => theme.text_secondary,
                RemoteForwardStatus::Conflict(_) | RemoteForwardStatus::Failed(_) => theme.error,
            };
            let mut line = div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base06.px(&theme))
                .flex_wrap()
                .child(
                    div()
                        .text_size(TextSize::Small.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ink)
                        .child(status),
                )
                .child(
                    div()
                        .font_family(theme::code_font_family())
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_secondary)
                        .child(format!(
                            "127.0.0.1:{} → 127.0.0.1:{}",
                            forward.local_port, forward.remote_port
                        )),
                );
            if let Some(detail) = forward.status.detail() {
                line = line.child(
                    div()
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_muted)
                        .child(detail.to_string()),
                );
            }
            if forward.status == RemoteForwardStatus::Running {
                let open_this = this.clone();
                line = line.child(mcp_text_button(
                    format!("remote-forward-open-{id}"),
                    tr!("remote_ports.open"),
                    theme,
                    false,
                    open_this,
                    move |app, _, cx| app.open_remote_forward_preview(id, cx),
                ));
            }
            let close_this = this.clone();
            line = line.child(mcp_text_button(
                format!("remote-forward-close-{id}"),
                tr!("remote_ports.close"),
                theme,
                false,
                close_this,
                move |app, _, cx| app.close_remote_forward(id, cx),
            ));
            rows = rows.child(
                div()
                    .debug_selector(move || format!("remote-forward-row-{id}"))
                    .flex()
                    .items_center()
                    .child(line),
            );
        }
        for port in detected {
            let preview_host = host.clone();
            let dismiss_name = host.name.clone();
            let row = div()
                .debug_selector(move || format!("remote-port-offer-{port}"))
                .flex()
                .items_center()
                .justify_between()
                .gap(DynamicSpacing::Base06.px(&theme))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base06.px(&theme))
                        .child(
                            div()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_primary)
                                .child(tr!("remote_ports.detected", port = port)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base04.px(&theme))
                        .child(mcp_text_button(
                            format!("remote-port-preview-{}-{port}", host.name),
                            tr!("remote_ports.preview"),
                            theme,
                            true,
                            this.clone(),
                            move |app, _, cx| {
                                app.request_port_preview(preview_host.clone(), port, cx);
                            },
                        ))
                        .child(mcp_text_button(
                            format!("remote-port-dismiss-{}-{port}", host.name),
                            tr!("remote_ports.dismiss"),
                            theme,
                            false,
                            this.clone(),
                            move |app, _, cx| {
                                app.dismiss_detected_port(&dismiss_name, port, cx);
                            },
                        )),
                );
            rows = rows.child(row);
        }
        div()
            .debug_selector(move || format!("remote-ports-section-{}", host.name))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base06.px(&theme))
            .pt(DynamicSpacing::Base08.px(&theme))
            .border_t_1()
            .border_color(theme.hairline())
            .child(rows)
            .into_any_element()
    }
}
