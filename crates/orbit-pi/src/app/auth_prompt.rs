//! OAuth answers exist only in a transient ComposerInput and the outgoing RPC.
//! Authorization codes are masked; provider text questions remain readable.
//! The single-window shell owns this transient UI state as an app global; the
//! auth reducer remains display-only and independent of GPUI.
use super::*;
use crate::theme::tokens::{ButtonSize, DynamicSpacing};
use crate::ui::button::{Button, ButtonVariant};
use gpui::{Global, RenderOnce};

#[derive(Default)]
struct AuthPromptUi {
    prompt: Option<PromptInput>,
}
impl Global for AuthPromptUi {}

struct PromptInput {
    session_id: String,
    provider: String,
    request_id: String,
    input: Entity<ComposerInput>,
    focus_pending: bool,
}

impl OrbitApp {
    /// Called for every auth event and heartbeat, even when there are no effects.
    /// Drop/clear answers on close, cancel, timeout, restart, or account switch.
    pub(super) fn sync_auth_prompt(&self, cx: &mut Context<Self>) {
        cx.default_global::<AuthPromptUi>();
        let wanted = self
            .auth
            .login()
            .filter(|login| !login.phase.is_terminal())
            .and_then(|login| login.prompt.as_ref().map(|prompt| (login, prompt)));
        let unchanged = match (wanted, cx.global::<AuthPromptUi>().prompt.as_ref()) {
            (Some((login, prompt)), Some(ui)) => {
                login.id == ui.session_id
                    && login.provider == ui.provider
                    && prompt.request_id == ui.request_id
            }
            (None, None) => true,
            _ => false,
        };
        if unchanged {
            return;
        }
        if let Some(old) = cx.global_mut::<AuthPromptUi>().prompt.take() {
            old.input.update(cx, |input, cx| input.clear(cx));
        }
        if let Some((login, prompt)) = wanted {
            let input = cx.new(|cx| {
                ComposerInput::new(cx)
                    .with_element_id("oauth-prompt-input")
                    .with_key_context("Composer Picker")
                    .with_max_lines(1)
                    .with_wrap(false)
                    .with_masked(prompt.kind == "manual_code")
                    .with_placeholder(prompt.placeholder.clone().unwrap_or_default())
            });
            cx.global_mut::<AuthPromptUi>().prompt = Some(PromptInput {
                session_id: login.id.clone(),
                provider: login.provider.clone(),
                request_id: prompt.request_id.clone(),
                input,
                focus_pending: true,
            });
        }
    }

    fn auth_submit_prompt(&mut self, request_id: &str, cx: &mut Context<Self>) {
        let Some(ui) = cx.global::<AuthPromptUi>().prompt.as_ref() else {
            return;
        };
        if ui.request_id != request_id || crate::composer::any_composing(cx, &[&ui.input]) {
            return;
        }
        let value = ui.input.read(cx).text();
        if value.encode_utf16().count() > 16384 {
            return;
        }
        let session_id = ui.session_id.clone();
        let provider = ui.provider.clone();
        if !self.auth.take_prompt(&session_id, &provider, request_id) {
            return;
        }
        self.sync_auth_prompt(cx);
        let result = self.client.as_ref().map(|client| {
            client.send(CommandBody::AuthRespond {
                session_id: session_id.clone(),
                request_id: request_id.to_owned(),
                value,
            })
        });
        if let Some(Ok((_, rx))) = result {
            cx.spawn(async move |this, cx| {
                let response = cx
                    .background_executor()
                    .spawn(async move { rx.recv_timeout(Duration::from_secs(30)).ok() })
                    .await;
                if !matches!(response, Some(Event::Response { success: true, .. })) {
                    let _ = this.update(cx, |app, cx| app.auth_prompt_failed(&session_id, cx));
                }
            })
            .detach();
        } else {
            self.auth_prompt_failed(&session_id, cx);
        }
        cx.notify();
    }

    fn auth_prompt_failed(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self
            .auth
            .login()
            .is_none_or(|login| login.id != session_id || login.phase.is_terminal())
        {
            return;
        }
        // Do not display a server's error text: an older server may echo input.
        self.auth
            .on_login_response(false, None, Some(&tr!("auth.sign_in_incomplete")));
        self.send(
            CommandBody::AuthCancel {
                session_id: session_id.to_owned(),
            },
            "auth.cancel",
        );
        self.sync_auth_prompt(cx);
        cx.notify();
    }
}

#[derive(IntoElement)]
pub(super) struct AuthPromptView {
    pub app: Entity<OrbitApp>,
    pub request_id: String,
}

impl RenderOnce for AuthPromptView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = *theme::get(cx);
        let Some((input, focus_pending)) = cx
            .try_global::<AuthPromptUi>()
            .and_then(|state| state.prompt.as_ref())
            .filter(|ui| ui.request_id == self.request_id)
            .map(|ui| (ui.input.clone(), ui.focus_pending))
        else {
            return div();
        };
        if focus_pending {
            if let Some(prompt) = cx.global_mut::<AuthPromptUi>().prompt.as_mut() {
                prompt.focus_pending = false;
            }
            window.focus(&input.read(cx).focus_handle(cx), cx);
        }
        let confirm = self.app.clone();
        let request = self.request_id.clone();
        let cancel = self.app.clone();
        let click = self.app;
        let click_request = self.request_id;
        div()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme))
            .on_action(move |_: &crate::PickerConfirm, _, cx| {
                confirm.update(cx, |app, cx| app.auth_submit_prompt(&request, cx));
            })
            .on_action(move |_: &crate::PickerCancel, _, cx| {
                cancel.update(cx, |app, cx| {
                    app.auth_cancel_login(cx);
                    app.sync_auth_prompt(cx);
                });
            })
            .child(input)
            .child(
                Button::new("oauth-prompt-submit", ButtonVariant::Primary)
                    .size(ButtonSize::Medium)
                    .label(tr!("ask.submit"))
                    .on_click(&theme, move |_, _, cx| {
                        click.update(cx, |app, cx| app.auth_submit_prompt(&click_request, cx));
                    }),
            )
    }
}
