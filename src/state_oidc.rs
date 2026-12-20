use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use hobel::{AuthSessionRequest, AuthSessionResult, TextEdit, Tx};

use super::State;
#[cfg(not(target_arch = "wasm32"))]
use super::onboarding::SignIn;
use super::onboarding::{OnboardingStep, sign_in_from_account};
use super::sources::list_libraries_for_account;
use super::storage::background;
#[cfg(not(target_arch = "wasm32"))]
use crate::api::OidcStartError;
#[cfg(target_arch = "wasm32")]
use crate::api::oidc::WEB_CALLBACK_PATH;
#[cfg(not(target_arch = "wasm32"))]
use crate::api::oidc::{
    CUSTOM_REDIRECT_URI, LoopbackListener, LoopbackWaitError, generate_pkce_and_state,
};
use crate::api::oidc::{
    CallbackTarget, OIDC_TIMEOUT_SECS, OidcCallback, OidcChallenge, validate_callback,
};
use crate::api::{Client, Error};
use crate::sources::default_server_name;

pub(crate) struct OidcPending {
    pub attempt: u64,
    pub conn_seq: u64,
    pub challenge: OidcChallenge,
    pub cookies: String,
    pub source_name: String,
    pub reconnect: Option<String>,
    pub remembered_library: Option<Option<String>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub cancel_flag: Option<Arc<AtomicBool>>,
}

impl fmt::Debug for OidcPending {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcPending")
            .field("attempt", &self.attempt)
            .field("conn_seq", &self.conn_seq)
            .field("challenge", &self.challenge)
            .field("cookies", &"<redacted>")
            .field("source_name", &self.source_name)
            .field("reconnect", &self.reconnect)
            .finish()
    }
}

impl OidcPending {
    pub fn cancel(self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(flag) = self.cancel_flag {
            flag.store(true, Ordering::Release);
        }
    }
}

impl State {
    pub(super) fn poll_onboarding(&mut self, now: f64, tx: &mut Tx) -> bool {
        if let Some(pending) = &self.onboarding.oidc
            && now >= pending.challenge.expires_at
        {
            if let Some(expired) = self.onboarding.oidc.take() {
                expired.cancel();
            }
            self.onboarding.seq += 1;
            self.onboarding.busy = false;
            self.onboarding.status_msg = None;
            self.onboarding.error = Some(crate::t!("onboarding.oidc_expired").into());
            return true;
        }
        if !self.onboarding.open
            || self.onboarding.step != OnboardingStep::AddServer
            || self.onboarding.busy
            || self.handle.is_none()
        {
            return false;
        }
        let current = self.onboarding.server_url.text.trim().to_owned();
        if current != self.onboarding.status_probe_url {
            self.onboarding.status_probe_url = current.clone();
            self.onboarding.server_status = None;
            self.onboarding.status_checking = false;
            self.onboarding.status_seq += 1;
            if Client::new(&current).is_ok() {
                let due = now + 0.35;
                self.onboarding.status_probe_due = Some(due);
                tx.wake_at(due);
            } else {
                self.onboarding.status_probe_due = None;
            }
        }
        if self
            .onboarding
            .status_probe_due
            .is_some_and(|due| now >= due)
        {
            self.onboarding.status_probe_due = None;
            self.probe_server_status();
            return true;
        }
        false
    }

    pub fn check_server_methods(&mut self) {
        if self.onboarding.busy {
            return;
        }
        if Client::new(&self.onboarding.server_url.text).is_err() {
            self.onboarding.error = Some(crate::t!("onboarding.enter_server_url").into());
            return;
        }
        self.onboarding.error = None;
        self.onboarding.status_probe_due = None;
        self.onboarding.status_probe_url = self.onboarding.server_url.text.trim().to_owned();
        self.probe_server_status();
    }

    pub(super) fn probe_server_status(&mut self) {
        let Ok(client) = Client::new(&self.onboarding.server_url.text) else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.onboarding.status_seq += 1;
        let seq = self.onboarding.status_seq;
        let conn_seq = self.connection_seq;
        self.onboarding.status_checking = true;
        if !background("server-status", async move {
            let result = client.server_status().await;
            handle.update_if(move |state, _| {
                if !state.onboarding.open
                    || state.onboarding.step != OnboardingStep::AddServer
                    || state.onboarding.status_seq != seq
                    || state.connection_seq != conn_seq
                {
                    return false;
                }
                state.onboarding.status_checking = false;
                if let Ok(status) = result {
                    state.onboarding.server_status = Some(status);
                }
                true
            });
        }) {
            self.onboarding.status_checking = false;
        }
    }

    pub fn cancel_oidc_sign_in(&mut self) {
        if self.onboarding.oidc.is_none() {
            return;
        }
        if let Some(pending) = self.onboarding.oidc.take() {
            pending.cancel();
        }
        self.onboarding.seq += 1;
        self.onboarding.busy = false;
        self.onboarding.status_msg = None;
        self.onboarding.error = Some(crate::t!("onboarding.oidc_cancelled").into());
    }

    pub fn start_oidc_sign_in(&mut self, tx: &mut Tx) {
        if self.onboarding.busy {
            return;
        }
        let server = self.onboarding.server_url.text.trim().to_owned();
        let Ok(client) = Client::new(&server) else {
            self.onboarding.error = Some(crate::t!("onboarding.enter_server_url").into());
            return;
        };
        let normalized_server = client.base().as_str().trim_end_matches('/').to_owned();
        if let Some(status) = &self.onboarding.server_status
            && status.server == normalized_server
            && !status.supports_oidc()
        {
            self.onboarding.error = Some(crate::t!("onboarding.oidc_disabled").into());
            return;
        }
        let reconnect = self.onboarding.reconnect.clone();
        let remembered_library = match &reconnect {
            Some(id) => match self.server_sources.iter().find(|s| &s.id == id) {
                Some(config) => Some(config.library_id.clone()),
                None => {
                    self.onboarding.error = Some(crate::t!("settings.account_gone").into());
                    return;
                }
            },
            None => None,
        };
        let typed_name = self.onboarding.server_name.text.trim().to_owned();
        let source_name = if typed_name.is_empty() {
            default_server_name(&server)
        } else {
            typed_name
        };
        let Some(handle) = self.handle.clone() else {
            self.onboarding.error = Some(crate::t!("toast.server_requires_app").into());
            return;
        };

        self.onboarding.password = TextEdit::new("").secure();
        self.onboarding.api_key = TextEdit::new("").secure();
        if let Some(stale) = self.onboarding.oidc.take() {
            stale.cancel();
        }
        let (attempt, conn_seq) = self.begin_attempt();
        self.onboarding.busy = true;
        self.onboarding.error = None;
        self.onboarding.status_msg = Some(crate::t!("onboarding.oidc_starting").into());

        #[cfg(target_arch = "wasm32")]
        {
            let Some((page_origin, page_scheme)) = web_page_origin() else {
                self.onboarding.busy = false;
                self.onboarding.status_msg = None;
                self.onboarding.error = Some(crate::t!("onboarding.oidc_web_origin").into());
                return;
            };
            if client.base().origin().ascii_serialization() != page_origin {
                self.onboarding.busy = false;
                self.onboarding.status_msg = None;
                self.onboarding.error = Some(crate::t!("onboarding.oidc_web_origin").into());
                return;
            }
            let callback_url = format!("{page_origin}{WEB_CALLBACK_PATH}");
            let auth_url = client.web_oidc_url(&callback_url);
            let expires_at = tx.clock() + OIDC_TIMEOUT_SECS;
            self.onboarding.oidc = Some(OidcPending {
                attempt,
                conn_seq,
                challenge: OidcChallenge {
                    server: normalized_server,
                    state: String::new(),
                    code_verifier: String::new(),
                    target: CallbackTarget::WebSameOrigin {
                        origin: page_origin,
                        path: WEB_CALLBACK_PATH.into(),
                    },
                    expires_at,
                },
                cookies: String::new(),
                source_name,
                reconnect,
                remembered_library,
            });
            self.onboarding.status_msg = Some(crate::t!("onboarding.oidc_waiting").into());
            tx.wake_at(expires_at);
            tx.open_auth_session(
                AuthSessionRequest::new(auth_url, page_scheme),
                move |result| {
                    handle.update_if(move |state, tx| {
                        state.finish_browser_auth_session(attempt, conn_seq, result, tx)
                    });
                },
            );
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let (state_tok, code_verifier, code_challenge) = generate_pkce_and_state();
            if !background("oidc-start", async move {
                let prepared = prepare_native_oidc(&client, &state_tok, &code_challenge).await;
                let inner_handle = handle.clone();
                handle.update_if(move |state, tx| {
                    if !state.attempt_is_current((attempt, conn_seq), OnboardingStep::AddServer) {
                        return false;
                    }
                    match prepared {
                        Ok(started) => {
                            let expires_at = tx.clock() + OIDC_TIMEOUT_SECS;
                            let cancel_flag = started
                                .listener
                                .as_ref()
                                .map(LoopbackListener::cancel_handle);
                            state.onboarding.oidc = Some(OidcPending {
                                attempt,
                                conn_seq,
                                challenge: OidcChallenge {
                                    server: normalized_server,
                                    state: state_tok,
                                    code_verifier,
                                    target: started.target,
                                    expires_at,
                                },
                                cookies: started.cookies,
                                source_name,
                                reconnect,
                                remembered_library,
                                cancel_flag,
                            });
                            state.onboarding.status_msg =
                                Some(crate::t!("onboarding.oidc_waiting").into());
                            tx.wake_at(expires_at);
                            if cfg!(target_os = "android") {
                                let open_handle = inner_handle.clone();
                                tx.open_auth_session(
                                    AuthSessionRequest::new(
                                        started.authorization_url,
                                        "openaudible",
                                    ),
                                    move |result| {
                                        open_handle.update_if(move |state, tx| {
                                            state.finish_browser_auth_session(
                                                attempt, conn_seq, result, tx,
                                            )
                                        });
                                    },
                                );
                            } else {
                                let open_res = tx.open_url_then(
                                    &started.authorization_url,
                                    move |state: &mut State, result, _| {
                                        if result.is_err()
                                            && state.attempt_is_current(
                                                (attempt, conn_seq),
                                                OnboardingStep::AddServer,
                                            )
                                        {
                                            if let Some(pending) = state.onboarding.oidc.take() {
                                                pending.cancel();
                                            }
                                            state.onboarding.seq += 1;
                                            state.onboarding.busy = false;
                                            state.onboarding.status_msg = None;
                                            state.onboarding.error = Some(
                                                crate::t!("onboarding.oidc_no_browser").into(),
                                            );
                                        }
                                    },
                                );
                                if open_res.is_err() {
                                    if let Some(pending) = state.onboarding.oidc.take() {
                                        pending.cancel();
                                    }
                                    state.onboarding.seq += 1;
                                    state.onboarding.busy = false;
                                    state.onboarding.status_msg = None;
                                    state.onboarding.error =
                                        Some(crate::t!("onboarding.oidc_no_browser").into());
                                    return true;
                                }
                                if let Some(listener) = started.listener {
                                    let listen_handle = inner_handle.clone();
                                    if !background("oidc-loopback", async move {
                                        let outcome = listener
                                            .wait(Duration::from_secs(OIDC_TIMEOUT_SECS as u64));
                                        listen_handle.update_if(move |state, tx| match outcome {
                                            Ok(url) => state
                                                .handle_oidc_callback(attempt, conn_seq, &url, tx),
                                            Err(LoopbackWaitError::Expired) => {
                                                state.expire_oidc_attempt(attempt, conn_seq)
                                            }
                                            Err(LoopbackWaitError::Cancelled) => false,
                                            Err(LoopbackWaitError::Io(msg)) => {
                                                state.fail_oidc_attempt(attempt, conn_seq, msg)
                                            }
                                        });
                                    }) {
                                        if let Some(pending) = state.onboarding.oidc.take() {
                                            pending.cancel();
                                        }
                                        state.onboarding.seq += 1;
                                        state.onboarding.busy = false;
                                        state.onboarding.status_msg = None;
                                        state.onboarding.error = Some(
                                            "Could not start local OpenID callback listener."
                                                .into(),
                                        );
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            state.onboarding.busy = false;
                            state.onboarding.status_msg = None;
                            state.onboarding.error = Some(err.to_string());
                        }
                    }
                    true
                });
            }) {
                self.onboarding.busy = false;
                self.onboarding.status_msg = None;
                self.onboarding.error = Some("Could not start the OpenID sign-in request.".into());
                self.toast("Could not start the OpenID sign-in request", tx);
            }
        }
    }

    pub(super) fn finish_browser_auth_session(
        &mut self,
        attempt: u64,
        conn_seq: u64,
        result: AuthSessionResult,
        tx: &mut Tx,
    ) -> bool {
        if !self.attempt_is_current((attempt, conn_seq), OnboardingStep::AddServer)
            || self
                .onboarding
                .oidc
                .as_ref()
                .is_none_or(|p| p.attempt != attempt)
        {
            return false;
        }
        match result {
            AuthSessionResult::CallbackUrl(url) => {
                self.handle_oidc_callback(attempt, conn_seq, &url, tx)
            }
            AuthSessionResult::Cancelled => {
                if let Some(pending) = self.onboarding.oidc.take() {
                    pending.cancel();
                }
                self.onboarding.seq += 1;
                self.onboarding.busy = false;
                self.onboarding.status_msg = None;
                self.onboarding.error = Some(crate::t!("onboarding.oidc_cancelled").into());
                true
            }
            AuthSessionResult::Unsupported => {
                if let Some(pending) = self.onboarding.oidc.take() {
                    pending.cancel();
                }
                self.onboarding.seq += 1;
                self.onboarding.busy = false;
                self.onboarding.status_msg = None;
                self.onboarding.error = Some(crate::t!("onboarding.oidc_no_browser").into());
                true
            }
            AuthSessionResult::Failed(_) => {
                if let Some(pending) = self.onboarding.oidc.take() {
                    pending.cancel();
                }
                self.onboarding.seq += 1;
                self.onboarding.busy = false;
                self.onboarding.status_msg = None;
                self.onboarding.error = Some(crate::t!("onboarding.oidc_wrong_context").into());
                true
            }
        }
    }

    pub(super) fn handle_incoming_oidc_link(&mut self, link: &str, tx: &mut Tx) {
        if let Some(pending) = &self.onboarding.oidc
            && matches!(pending.challenge.target, CallbackTarget::CustomScheme)
        {
            let attempt = pending.attempt;
            let conn_seq = pending.conn_seq;
            self.handle_oidc_callback(attempt, conn_seq, link, tx);
            return;
        }
        if self.onboarding.open && self.onboarding.step == OnboardingStep::AddServer {
            self.onboarding.error = Some(crate::t!("onboarding.oidc_wrong_context").into());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn expire_oidc_attempt(&mut self, attempt: u64, conn_seq: u64) -> bool {
        if !self.attempt_is_current((attempt, conn_seq), OnboardingStep::AddServer)
            || self
                .onboarding
                .oidc
                .as_ref()
                .is_none_or(|p| p.attempt != attempt)
        {
            return false;
        }
        if let Some(pending) = self.onboarding.oidc.take() {
            pending.cancel();
        }
        self.onboarding.seq += 1;
        self.onboarding.busy = false;
        self.onboarding.status_msg = None;
        self.onboarding.error = Some(crate::t!("onboarding.oidc_expired").into());
        true
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn fail_oidc_attempt(&mut self, attempt: u64, conn_seq: u64, message: String) -> bool {
        if !self.attempt_is_current((attempt, conn_seq), OnboardingStep::AddServer)
            || self
                .onboarding
                .oidc
                .as_ref()
                .is_none_or(|p| p.attempt != attempt)
        {
            return false;
        }
        if let Some(pending) = self.onboarding.oidc.take() {
            pending.cancel();
        }
        self.onboarding.seq += 1;
        self.onboarding.busy = false;
        self.onboarding.status_msg = None;
        self.onboarding.error = Some(message);
        true
    }

    pub(crate) fn handle_oidc_callback(
        &mut self,
        attempt: u64,
        conn_seq: u64,
        raw_url: &str,
        tx: &mut Tx,
    ) -> bool {
        if !self.attempt_is_current((attempt, conn_seq), OnboardingStep::AddServer) {
            return false;
        }
        let Some(pending) = self.onboarding.oidc.take() else {
            return false;
        };
        if pending.attempt != attempt || pending.conn_seq != conn_seq {
            self.onboarding.oidc = Some(pending);
            return false;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(flag) = &pending.cancel_flag {
            flag.store(true, Ordering::Release);
        }
        let callback = match validate_callback(&pending.challenge, raw_url, tx.clock()) {
            Ok(cb) => cb,
            Err(err) => {
                self.onboarding.seq += 1;
                self.onboarding.busy = false;
                self.onboarding.status_msg = None;
                self.onboarding.error = Some(err.to_string());
                return true;
            }
        };
        let Some(handle) = self.handle.clone() else {
            self.onboarding.seq += 1;
            self.onboarding.busy = false;
            self.onboarding.status_msg = None;
            self.onboarding.error = Some(crate::t!("toast.server_requires_app").into());
            return true;
        };
        let (exchange_attempt, exchange_conn) = self.begin_attempt();
        self.onboarding.status_msg = Some(crate::t!("toast.contacting_server").into());
        let server = pending.challenge.server;
        let code_verifier = pending.challenge.code_verifier;
        let cookies = pending.cookies;
        let remembered = pending.remembered_library;
        let name = pending.source_name;
        let reconnect = pending.reconnect;

        if !background("oidc-exchange", async move {
            let result = match callback {
                #[cfg(not(target_arch = "wasm32"))]
                OidcCallback::Code { code, state } => {
                    exchange_oidc_code(server, cookies, code, state, code_verifier, remembered)
                        .await
                }
                #[cfg(target_arch = "wasm32")]
                OidcCallback::Code { .. } => Err(Error::from(String::from(crate::t!(
                    "onboarding.oidc_wrong_context"
                )))),
                OidcCallback::Token { token } => {
                    let _ = (cookies, code_verifier);
                    exchange_oidc_token(server, token, remembered).await
                }
            };
            handle.update_if(move |state, tx| {
                if !state.attempt_is_current(
                    (exchange_attempt, exchange_conn),
                    OnboardingStep::AddServer,
                ) {
                    return false;
                }
                tx.instant();
                state.onboarding.busy = false;
                state.onboarding.status_msg = None;
                match result {
                    Ok(done) => state.finish_sign_in(name, reconnect, done, tx),
                    Err(err) => state.onboarding.error = Some(err.to_string()),
                }
                true
            });
        }) {
            self.onboarding.seq += 1;
            self.onboarding.busy = false;
            self.onboarding.status_msg = None;
            self.onboarding.error = Some("Could not finish OpenID sign-in.".into());
        }
        true
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct PreparedNativeOidc {
    authorization_url: String,
    cookies: String,
    target: CallbackTarget,
    listener: Option<LoopbackListener>,
}

#[cfg(not(target_arch = "wasm32"))]
async fn prepare_native_oidc(
    client: &Client,
    state: &str,
    code_challenge: &str,
) -> Result<PreparedNativeOidc, Error> {
    if cfg!(target_os = "android") {
        let (authorization_url, cookies) = client
            .start_oidc(CUSTOM_REDIRECT_URI, state, code_challenge)
            .await
            .map_err(|err| match err {
                OidcStartError::RejectedRedirectUri => {
                    Error::from(String::from(crate::t!("onboarding.oidc_redirect_rejected")))
                }
                OidcStartError::Error(err) => err,
            })?;
        return Ok(PreparedNativeOidc {
            authorization_url,
            cookies,
            target: CallbackTarget::CustomScheme,
            listener: None,
        });
    }
    if let Ok(listener) = LoopbackListener::bind() {
        let redirect_uri = listener.redirect_uri();
        match client
            .start_oidc(&redirect_uri, state, code_challenge)
            .await
        {
            Ok((authorization_url, cookies)) => {
                return Ok(PreparedNativeOidc {
                    authorization_url,
                    cookies,
                    target: CallbackTarget::Loopback {
                        port: listener.port(),
                    },
                    listener: Some(listener),
                });
            }
            Err(OidcStartError::RejectedRedirectUri) => drop(listener),
            Err(OidcStartError::Error(err)) => return Err(err),
        }
    }
    let (authorization_url, cookies) = client
        .start_oidc(CUSTOM_REDIRECT_URI, state, code_challenge)
        .await
        .map_err(|err| match err {
            OidcStartError::RejectedRedirectUri => {
                Error::from(String::from(crate::t!("onboarding.oidc_redirect_rejected")))
            }
            OidcStartError::Error(err) => err,
        })?;
    Ok(PreparedNativeOidc {
        authorization_url,
        cookies,
        target: CallbackTarget::CustomScheme,
        listener: None,
    })
}

#[cfg(not(target_arch = "wasm32"))]
async fn exchange_oidc_code(
    server: String,
    cookies: String,
    code: String,
    state: String,
    code_verifier: String,
    remembered: Option<Option<String>>,
) -> Result<SignIn, Error> {
    let client = Client::new(&server)?;
    let account = client
        .finish_oidc(&cookies, &code, &state, &code_verifier)
        .await?;
    let (account, libraries) = list_libraries_for_account(account).await?;
    sign_in_from_account(account, libraries, remembered).await
}

async fn exchange_oidc_token(
    server: String,
    token: String,
    remembered: Option<Option<String>>,
) -> Result<super::onboarding::SignIn, Error> {
    let client = Client::new(&server)?;
    let account = client.login_with_oidc_token(token).await?;
    let (account, libraries) = list_libraries_for_account(account).await?;
    sign_in_from_account(account, libraries, remembered).await
}

#[cfg(target_arch = "wasm32")]
fn web_page_origin() -> Option<(String, String)> {
    let location = web_sys::window()?.location();
    let origin = location.origin().ok()?;
    let protocol = location.protocol().ok()?;
    let scheme = protocol.trim_end_matches(':').to_ascii_lowercase();
    if origin == "null" || !matches!(scheme.as_str(), "http" | "https") {
        return None;
    }
    Some((origin, scheme))
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use hobel::AuthSessionResult;
    use hobel::test::TestApp;

    use super::*;
    use crate::api::Account;
    use crate::api::oidc::{CallbackTarget, OidcChallenge};
    use crate::spec;

    fn pending_state(
        target: CallbackTarget,
        expires_at: f64,
    ) -> (TestApp<State>, u64, u64, Arc<AtomicBool>) {
        let mut state = State::default();
        state.onboarding.open = true;
        state.onboarding.step = OnboardingStep::AddServer;
        let (attempt, conn_seq) = state.begin_attempt();
        state.onboarding.busy = true;
        let cancel_flag = Arc::new(AtomicBool::new(false));
        state.onboarding.oidc = Some(OidcPending {
            attempt,
            conn_seq,
            challenge: OidcChallenge {
                server: "https://books.example.com".into(),
                state: "secret-state-token".into(),
                code_verifier: "secret-pkce-verifier".into(),
                target,
                expires_at,
            },
            cookies: "abs_oidc=secret-cookie".into(),
            source_name: "Books".into(),
            reconnect: None,
            remembered_library: None,
            cancel_flag: Some(Arc::clone(&cancel_flag)),
        });
        (
            TestApp::phone(state, spec().view),
            attempt,
            conn_seq,
            cancel_flag,
        )
    }

    #[test]
    fn pending_oidc_debug_redacts_secrets_and_cancel_trips_listener_flag() {
        let (mut app, _, _, flag) = pending_state(CallbackTarget::Loopback { port: 41234 }, 200.0);
        let debug = format!("{:?}", app.state().onboarding.oidc);
        assert!(!debug.contains("secret-state-token"));
        assert!(!debug.contains("secret-pkce-verifier"));
        assert!(!debug.contains("secret-cookie"));

        app.runtime_mut().update(|s, _| s.cancel_oidc_sign_in());
        assert!(flag.load(Ordering::Acquire));
        assert!(!app.state().onboarding.busy);
        assert!(!app.state().onboarding.oidc_pending());
        assert!(app.state().onboarding.error.is_some());
    }

    #[test]
    fn browser_auth_session_cancel_unsupported_failed_and_stale_are_handled() {
        for (result, expected_msg) in [
            (
                AuthSessionResult::Cancelled,
                crate::t!("onboarding.oidc_cancelled"),
            ),
            (
                AuthSessionResult::Unsupported,
                crate::t!("onboarding.oidc_no_browser"),
            ),
            (
                AuthSessionResult::Failed("boom".into()),
                crate::t!("onboarding.oidc_wrong_context"),
            ),
        ] {
            let (mut app, attempt, conn_seq, flag) =
                pending_state(CallbackTarget::CustomScheme, 200.0);
            app.runtime_mut().update(|s, tx| {
                assert!(!s.finish_browser_auth_session(attempt + 1, conn_seq, result.clone(), tx));
                assert!(s.finish_browser_auth_session(attempt, conn_seq, result, tx));
            });
            assert!(flag.load(Ordering::Acquire));
            assert!(!app.state().onboarding.busy);
            assert!(!app.state().onboarding.oidc_pending());
            assert_eq!(app.state().onboarding.error.as_deref(), Some(expected_msg));
        }
    }

    #[test]
    fn poll_onboarding_expires_oidc_and_rejects_late_callback() {
        let (mut app, attempt, conn_seq, flag) = pending_state(CallbackTarget::CustomScheme, 100.0);
        app.runtime_mut().update(|s, tx| {
            assert!(!s.poll_onboarding(99.0, tx));
        });
        assert!(app.state().onboarding.oidc_pending());

        app.runtime_mut().update(|s, tx| {
            assert!(s.poll_onboarding(100.0, tx));
        });
        assert!(flag.load(Ordering::Acquire));
        assert!(!app.state().onboarding.busy);
        assert!(!app.state().onboarding.oidc_pending());
        assert_eq!(
            app.state().onboarding.error.as_deref(),
            Some(crate::t!("onboarding.oidc_expired"))
        );

        app.runtime_mut().update(|s, tx| {
            assert!(!s.handle_oidc_callback(
                attempt,
                conn_seq,
                "openaudible://oauth?code=abc&state=secret-state-token",
                tx,
            ));
        });
    }

    #[test]
    fn deep_link_when_expecting_loopback_reports_wrong_context() {
        let (mut app, _, _, flag) = pending_state(CallbackTarget::Loopback { port: 41234 }, 200.0);
        app.runtime_mut().update(|s, tx| {
            s.open_link("openaudible://oauth?code=abc&state=secret-state-token", tx);
        });
        assert!(
            !flag.load(Ordering::Acquire),
            "loopback waiter stays isolated"
        );
        assert!(app.state().onboarding.oidc_pending());
        assert_eq!(
            app.state().onboarding.error.as_deref(),
            Some(crate::t!("onboarding.oidc_wrong_context"))
        );
    }

    #[test]
    fn oidc_sign_in_reconnect_boundary_and_401_session_expiry_work() {
        use crate::model::{AuthSession, Book, Library, UserContext, demo_books};
        use crate::sources::{ServerAuthKind, SourceStatus};

        let mut app = TestApp::phone(State::default(), spec().view);
        let lib = Library {
            id: "lib-1".into(),
            name: "Books".into(),
            media_type: "book".into(),
            folders: vec![],
        };
        let book = Book {
            id: "item-1".into(),
            remote_id: Some("item-1".into()),
            ..demo_books().remove(0)
        };
        let account = Account::test_account(
            AuthSession {
                is_admin: false,
                server: "https://books.example.com".into(),
                username: "alice".into(),
                token: "oidc-access-1".into(),
                refresh_token: Some("oidc-refresh-1".into()),
            },
            UserContext::default(),
            ServerAuthKind::Oidc,
        );

        app.runtime_mut().update(move |s, tx| {
            s.finish_sign_in(
                "Books".into(),
                None,
                SignIn::Done(crate::state::sources::ServerCatalog {
                    podcasts: vec![],
                    account,
                    library: lib,
                    books: vec![book],
                }),
                tx,
            );
        });
        assert_eq!(app.state().server_sources.len(), 1);
        assert_eq!(
            app.state().server_sources[0].auth_kind,
            ServerAuthKind::Oidc
        );
        assert_eq!(app.state().onboarding.step, OnboardingStep::Ready);

        let src_id = app.state().server_sources[0].id.clone();
        app.runtime_mut().update(|s, _| {
            s.expire_server_session(&src_id);
            s.begin_reconnect(&src_id);
        });
        assert!(app.state().client_for(&src_id).is_none());
        assert!(!app.state().onboarding.use_key);
        assert!(matches!(
            app.state().source_statuses.get(&src_id),
            Some(SourceStatus::Error(_))
        ));

        // Wrong username during OIDC reconnect is rejected and keeps source signed out.
        let wrong = Account::test_account(
            AuthSession {
                is_admin: false,
                server: "https://books.example.com".into(),
                username: "mallory".into(),
                token: "oidc-access-2".into(),
                refresh_token: None,
            },
            UserContext::default(),
            ServerAuthKind::Oidc,
        );
        let src_for_wrong = src_id.clone();
        app.runtime_mut().update(move |s, tx| {
            s.finish_sign_in(
                "Books".into(),
                Some(src_for_wrong),
                SignIn::Done(crate::state::sources::ServerCatalog {
                    podcasts: vec![],
                    account: wrong,
                    library: Library {
                        id: "lib-1".into(),
                        name: "Books".into(),
                        folders: vec![],
                        media_type: "book".into(),
                    },
                    books: Vec::new(),
                }),
                tx,
            );
        });
        assert!(app.state().onboarding.error.is_some());
        assert!(app.state().client_for(&src_id).is_none());

        // Matching account updates the existing source and restores session.
        let right = Account::test_account(
            AuthSession {
                is_admin: false,
                server: "https://books.example.com".into(),
                username: "alice".into(),
                token: "oidc-access-2".into(),
                refresh_token: Some("oidc-refresh-2".into()),
            },
            UserContext::default(),
            ServerAuthKind::Oidc,
        );
        let src_for_right = src_id.clone();
        app.runtime_mut().update(move |s, tx| {
            s.finish_sign_in(
                "Books".into(),
                Some(src_for_right),
                SignIn::Done(crate::state::sources::ServerCatalog {
                    podcasts: vec![],
                    account: right,
                    library: Library {
                        id: "lib-1".into(),
                        name: "Books".into(),
                        folders: vec![],
                        media_type: "book".into(),
                    },
                    books: Vec::new(),
                }),
                tx,
            );
        });
        assert_eq!(app.state().server_sources.len(), 1);
        assert!(app.state().client_for(&src_id).is_some());
        assert!(!app.state().onboarding.open);
    }
}
