//! Shell commands typed into the composer (`!command`).
//!
//! pi's own convention: `!command` runs in the session's folder and joins the
//! conversation, `!!command` runs the same way but the model never sees it. pi
//! runs it, streams the output, and stores the result as a `bashExecution`
//! message. It sends no message event for that record, so the row is added
//! here from the response, at the moment pi stores it: at once when the agent
//! is idle, and when the run settles otherwise.

use super::*;
use crate::theme::tokens::{ButtonSize, DynamicSpacing, IconSize, TextSize};
use crate::ui::button::{Button, ButtonVariant};
use crate::ui::prelude::*;

/// How much live output the card keeps. The stored row has the full result.
const LIVE_OUTPUT_BYTES: usize = 8 * 1024;
/// Output lines the live card shows.
const LIVE_OUTPUT_LINES: usize = 6;

/// A command as typed in the composer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ShellCommand {
    pub(super) command: String,
    /// `!!command`: kept out of the model's context.
    pub(super) excluded: bool,
}

impl ShellCommand {
    /// Read composer text as a shell command. A bare `!` is ordinary text.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let rest = text.trim().strip_prefix('!')?;
        let (rest, excluded) = match rest.strip_prefix('!') {
            Some(rest) => (rest, true),
            None => (rest, false),
        };
        let command = rest.trim();
        (!command.is_empty()).then(|| Self {
            command: command.to_string(),
            excluded,
        })
    }

    /// The text that would be typed to run this again.
    fn typed(&self) -> String {
        format!("{}{}", if self.excluded { "!!" } else { "!" }, self.command)
    }
}

/// The command pi is running now.
struct ShellRun {
    /// The `bash` request; its output events and response carry this id.
    id: String,
    shell: ShellCommand,
    /// The end of the output so far.
    output: String,
    /// A stop went out and pi has not answered yet.
    stopping: bool,
}

/// A session's shell command, and results waiting for its run to settle.
/// Travels with the session when it is parked.
#[derive(Default)]
pub(super) struct ShellState {
    run: Option<ShellRun>,
    held: Vec<Value>,
}

/// What an event did to the shell state.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ShellChange {
    None,
    Output,
    /// The command ended; `true` when its result reached the model's context.
    Finished { in_context: bool },
    /// pi refused it. The text goes back to the composer.
    Failed(String),
}

impl ShellState {
    pub(super) fn is_running(&self) -> bool {
        self.run.is_some()
    }

    fn start(&mut self, id: String, shell: ShellCommand) {
        self.run = Some(ShellRun {
            id,
            shell,
            output: String::new(),
            stopping: false,
        });
    }

    /// Follow one event. Call it after the transcript has applied the event,
    /// so a held row lands under the answer it waited for. `agent_running`
    /// is whether pi would hold the result too.
    pub(super) fn apply(
        &mut self,
        event: &Event,
        agent_running: bool,
        transcript: &mut Transcript,
    ) -> ShellChange {
        match event {
            Event::BashExecutionUpdate { value } => {
                let Some(run) = self.run.as_mut() else {
                    return ShellChange::None;
                };
                if value.get("id").and_then(Value::as_str) != Some(run.id.as_str()) {
                    return ShellChange::None;
                }
                run.output
                    .push_str(value.get("delta").and_then(Value::as_str).unwrap_or_default());
                keep_tail(&mut run.output, LIVE_OUTPUT_BYTES);
                ShellChange::Output
            }
            Event::Response {
                id,
                command,
                success,
                data,
                ..
            } if command == "bash" => {
                let Some(run) = self.run.take_if(|run| run.id == *id) else {
                    return ShellChange::None;
                };
                if !*success {
                    return ShellChange::Failed(run.shell.typed());
                }
                let mut record = data.clone().unwrap_or_else(|| serde_json::json!({}));
                record["command"] = run.shell.command.into();
                record["excludeFromContext"] = run.shell.excluded.into();
                record["timestamp"] = crate::transcript::now_millis().into();
                if agent_running {
                    self.held.push(record);
                } else {
                    transcript.append_shell_row(&record);
                }
                ShellChange::Finished {
                    in_context: !run.shell.excluded,
                }
            }
            Event::AgentSettled { .. } => {
                for record in self.held.drain(..) {
                    transcript.append_shell_row(&record);
                }
                ShellChange::None
            }
            // The command was the process's child, and a held result died
            // before pi could store it.
            Event::ProcessExited => {
                *self = Self::default();
                ShellChange::None
            }
            _ => ShellChange::None,
        }
    }
}

/// Drop the start of `text` until it fits, on a character boundary.
fn keep_tail(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut cut = text.len() - max;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    text.drain(..cut);
}

/// The last lines of live output, without trailing blank ones.
fn tail_lines(output: &str) -> String {
    let lines: Vec<&str> = output.trim_end().lines().collect();
    lines[lines.len().saturating_sub(LIVE_OUTPUT_LINES)..].join("\n")
}

impl ParkedSession {
    /// Something in this process would be lost if it were stopped.
    pub(super) fn has_live_work(&self) -> bool {
        self.busy || self.shell.is_running()
    }
}

impl OrbitApp {
    /// Whether restarting or replacing the active process would cut work off.
    pub(super) fn has_live_work(&self) -> bool {
        self.busy || self.shell.is_running()
    }

    /// Say why the session cannot be moved or replaced while a command runs.
    pub(super) fn shell_blocks(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.shell.is_running() {
            return false;
        }
        self.toast_warning(tr!("shell.stop_first"));
        cx.notify();
        true
    }

    /// Refuse, with the reason, a restart that would cut off a run or a
    /// command. Work done off-thread first has to ask again when it lands.
    pub(super) fn restart_blocked(&mut self, cx: &mut Context<Self>) -> bool {
        if self.shell_blocks(cx) {
            return true;
        }
        if self.busy || self.transcript.is_streaming() {
            self.toast_warning(tr!("settings.finish_turn_before_restart"));
            cx.notify();
            return true;
        }
        false
    }

    /// The composer's text as the shell command a send would run.
    pub(super) fn typed_shell(&self, cx: &App) -> Option<ShellCommand> {
        ShellCommand::parse(&self.input.read(cx).text())
    }

    /// Send what the user typed. Only the composer's own send paths come
    /// here: text from anywhere else (a regenerated prompt) goes straight to
    /// [`Self::submit_as`], so it can never run as a command.
    pub(super) fn submit_typed(&mut self, text: String, mode: SendMode, cx: &mut Context<Self>) {
        match ShellCommand::parse(&text) {
            Some(shell) => self.run_shell(shell, cx),
            None => self.submit_as(text, mode, cx),
        }
    }

    fn run_shell(&mut self, shell: ShellCommand, cx: &mut Context<Self>) {
        if self.new_task_pending() {
            return;
        }
        if self.remote_detached() {
            self.toast_warning(tr!("remote.transport_disconnected"));
            return;
        }
        if self.rewind_transition_pending(cx) || self.shell_blocks(cx) {
            return;
        }
        let body = CommandBody::Bash {
            command: shell.command.clone(),
            exclude_from_context: shell.excluded,
        };
        let Some(id) = self.send_tracked(body, "bash") else {
            // The text stays in the composer, so nothing is lost.
            cx.notify();
            return;
        };
        self.composer_is_new_task = false;
        self.prompt_history.borrow_mut().record(&shell.typed());
        self.shell.start(id, shell);
        // Attachments and quotes belong to the next message; only the typed
        // command leaves the composer.
        self.input.update(cx, |input, cx| input.clear(cx));
        cx.notify();
    }

    /// Stop the running command. Returns `false` when there is none, or a
    /// stop is already on its way, so the key can reach the agent's run.
    pub(super) fn stop_shell(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.shell.run.as_ref().is_some_and(|run| !run.stopping) {
            return false;
        }
        if self.send(CommandBody::AbortBash, "abort_bash") {
            if let Some(run) = self.shell.run.as_mut() {
                run.stopping = true;
            }
        }
        cx.notify();
        true
    }

    /// Follow one event of the visible session, after its transcript has.
    pub(super) fn on_shell_event(&mut self, event: &Event, cx: &mut Context<Self>) {
        let was_empty = self.transcript.is_empty();
        let agent_running = self.is_running();
        match self
            .shell
            .apply(event, agent_running, &mut self.transcript)
        {
            ShellChange::None => return,
            ShellChange::Output => {}
            ShellChange::Finished { in_context } => {
                // No settle follows a command, so pick up what waited for it.
                self.mcp_after_settle(cx);
                if in_context {
                    self.refresh_context_stats();
                }
                // The first row turns the empty page into a session; let the
                // composer settle into place as it does for a first prompt.
                if was_empty && !self.transcript.is_empty() {
                    self.new_task_settle_gen = self.new_task_settle_gen.wrapping_add(1);
                    self.new_task_settle_at = None;
                    self.new_task_settle_pending = true;
                }
            }
            ShellChange::Failed(text) => {
                self.mcp_after_settle(cx);
                if self.input.read(cx).text().trim().is_empty() {
                    self.input.update(cx, |input, cx| input.set_text(text, cx));
                }
            }
        }
        cx.notify();
    }

    /// The strip above the composer: the running command with its latest
    /// output and Stop, or what a typed `!` is about to do.
    pub(super) fn shell_strip(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = *theme::get(cx);
        let row = || {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(icon(
                    "icons/terminal.svg",
                    IconSize::XSmall.px(&theme),
                    theme.text_muted,
                ))
        };
        let Some(run) = &self.shell.run else {
            let shell = self.typed_shell(cx)?;
            return Some(
                row()
                    .debug_selector(|| "shell-hint".to_string())
                    .px(px(10.))
                    .py(px(7.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_secondary)
                            .child(if shell.excluded {
                                tr!("shell.hint_private")
                            } else {
                                tr!("shell.hint")
                            }),
                    )
                    .into_any_element(),
            );
        };
        let output = tail_lines(&run.output);
        Some(
            div()
                .debug_selector(|| "shell-run".to_string())
                .w_full()
                .px(px(10.))
                .py(px(7.))
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base06.px(&theme))
                .child(
                    row()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::code_font_family())
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_primary)
                                .child(run.shell.command.replace('\n', " ")),
                        )
                        .child(
                            Button::new("shell-stop", ButtonVariant::Ghost)
                                .size(ButtonSize::Compact)
                                .label(if run.stopping {
                                    tr!("shell.stopping")
                                } else {
                                    tr!("shell.stop")
                                })
                                .faded(&theme, |el| {
                                    el.debug_selector(|| "shell-stop".to_string()).on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.stop_shell(cx);
                                        }),
                                    )
                                }),
                        ),
                )
                .when(!output.is_empty(), |card| {
                    card.child(
                        div()
                            .debug_selector(|| "shell-output".to_string())
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .font_family(theme::code_font_family())
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_muted)
                            .children(output.lines().map(|line| {
                                div().w_full().min_w_0().truncate().child(line.to_string())
                            })),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
#[path = "shell_run_tests.rs"]
mod tests;
