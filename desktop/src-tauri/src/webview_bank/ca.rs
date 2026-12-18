//! Crédit Agricole (Paris Île-de-France first) native WebView connector.
//!
//! Opens a window on the bank's own page: the member types the identifier, clicks the keypad and
//! approves in the Sécuripass app there, so Picsou never sees a credential. Once the bank's own
//! `security/user` probe answers, the balances are read with same-origin `fetch` calls inside that
//! window, cached for the immediate backend sync, the cookies are kept (encrypted by the backend)
//! for later syncs, and the window closes.
//!
//! Unverified on the real site: how long a stored session lives and whether the bank accepts it
//! outside the window. A refused replay reports `SESSION_EXPIRED` and asks for a new sign-in.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{
    AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use uuid::Uuid;

use super::bnp::{ApiError, StoredCookie, random_hex, sha256_hex};
use super::ca_parsers::{self, NormalizedAccount, Parsed, UnsupportedProduct};
use super::{
    PENDING_SENTINEL, ReadBodyError, check_navigation_scheme, document_ready_complete,
    enforce_main_frame_url, is_allowed_main_frame_url, is_domain_or_subdomain, poll_webview_slot,
    read_capped_text,
};

const DOMAIN: &str = "credit-agricole.fr";
const SITE_HOST: &str = "espace-client.credit-agricole.fr";
const ENTRY_URL: &str = "https://espace-client.credit-agricole.fr/ca-paris/particulier";
/// Where the signed-in pages live; the sign-in itself happens on `client.ca-connect.…`.
const SITE_PATH: &str = "/ca-paris/particulier";
const EP_PROBE: &str = "/bff/api/security/user";
const EP_CONTRACTS: &str = "/bff/api/synthesis/contract/data?code_grande_famille=";
const FAMILIES: [&str; 2] = ["COMPTES", "PLACEMENTS"];

const LOGIN_TTL: Duration = Duration::from_secs(300);
const POLL_INTERVAL: Duration = Duration::from_millis(600);
const FETCH_POLL_INTERVAL: Duration = Duration::from_millis(50);
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const FETCH_TIMEOUT: Duration = Duration::from_secs(25);
const SNAPSHOT_CACHE_TTL: Duration = Duration::from_secs(180);
const MAX_PROCESSES: usize = 4;
const MAX_COOKIES: usize = 200;
const MAX_RESPONSE_BYTES: usize = 2_000_000;
const REPLAY_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebviewStartResponse {
    pub process_id: String,
    pub status: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebviewStatusResponse {
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountsResponse {
    pub accounts: Vec<NormalizedAccount>,
    pub unsupported: Vec<UnsupportedProduct>,
    pub session_state: String,
}

enum ProcessStatus {
    WaitingLogin,
    Fetching,
    Done {
        session_state: String,
        completed_at: Instant,
    },
    Cancelled,
    Failed {
        error_code: &'static str,
    },
}

impl ProcessStatus {
    fn is_active(&self) -> bool {
        matches!(self, Self::WaitingLogin | Self::Fetching)
    }
}

struct ProcessEntry {
    status: ProcessStatus,
    window_label: String,
    created_at: Instant,
}

struct CachedSnapshot {
    expires_at: Instant,
    parsed: Parsed,
}

#[derive(Debug, Serialize, Deserialize)]
struct SessionEnvelope {
    v: u8,
    cookies: Vec<StoredCookie>,
}

pub struct CaWebviewManager {
    processes: Mutex<HashMap<String, ProcessEntry>>,
    cache: Mutex<HashMap<String, CachedSnapshot>>,
    http: reqwest::Client,
}

impl CaWebviewManager {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .user_agent(REPLAY_USER_AGENT)
            .build()
            .expect("reqwest client");
        Self {
            processes: Mutex::new(HashMap::new()),
            cache: Mutex::new(HashMap::new()),
            http,
        }
    }

    fn processes(&self) -> MutexGuard<'_, HashMap<String, ProcessEntry>> {
        self.processes.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub async fn start_login(
        self: &Arc<Self>,
        app: AppHandle,
    ) -> Result<WebviewStartResponse, ApiError> {
        let internal = || ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR");
        // One sign-in window at a time: an older one still open is closed first.
        let stale_labels: Vec<String> = {
            let mut procs = self.processes();
            let now = Instant::now();
            procs.retain(|_, p| {
                now.duration_since(p.created_at) < LOGIN_TTL + Duration::from_secs(60)
            });
            let mut labels = Vec::new();
            for entry in procs.values_mut().filter(|e| e.status.is_active()) {
                entry.status = ProcessStatus::Cancelled;
                labels.push(entry.window_label.clone());
            }
            while procs.len() >= MAX_PROCESSES {
                let Some(oldest) = procs
                    .iter()
                    .min_by_key(|(_, p)| p.created_at)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                procs.remove(&oldest);
            }
            labels
        };
        for label in stale_labels {
            if let Some(win) = app.get_webview_window(&label) {
                let _ = win.destroy();
            }
        }

        let process_id = Uuid::new_v4().simple().to_string();
        let window_label = format!("picsou-ca-{process_id}");
        let entry_url = Url::parse(ENTRY_URL).map_err(|_| internal())?;
        self.processes().insert(
            process_id.clone(),
            ProcessEntry {
                status: ProcessStatus::WaitingLogin,
                window_label: window_label.clone(),
                created_at: Instant::now(),
            },
        );

        let manager_for_load = Arc::clone(self);
        let pid_for_load = process_id.clone();
        let manager_for_close = Arc::clone(self);
        let pid_for_close = process_id.clone();
        let login_url = entry_url.clone();
        let window = tokio::task::spawn_blocking(move || {
            let win =
                WebviewWindowBuilder::new(&app, &window_label, WebviewUrl::External(entry_url))
                    .title("Connexion — Crédit Agricole")
                    .inner_size(1040.0, 780.0)
                    .min_inner_size(720.0, 560.0)
                    .center()
                    .incognito(true)
                    .visible(true)
                    .focused(true)
                    .on_navigation(|url| check_navigation_scheme("CreditAgricole", url))
                    .on_page_load(move |window, payload| {
                        enforce_main_frame_url(
                            "CreditAgricole",
                            &window,
                            payload.url(),
                            &login_url,
                            is_allowed_main_frame,
                            || manager_for_load.mark_failed(&pid_for_load, "UPSTREAM_UNAVAILABLE"),
                        );
                    })
                    .build()?;
            win.on_window_event(move |event| {
                if matches!(
                    event,
                    WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
                ) {
                    manager_for_close.mark_cancelled_if_active(&pid_for_close);
                }
            });
            Ok::<WebviewWindow, tauri::Error>(win)
        })
        .await
        .map_err(|_| internal())?
        .map_err(|_| {
            self.mark_failed(&process_id, "UPSTREAM_UNAVAILABLE");
            ApiError::new(StatusCode::BAD_GATEWAY, "UPSTREAM_UNAVAILABLE")
        })?;

        tracing::info!("Crédit Agricole WebView login opened");
        let manager = Arc::clone(self);
        let pid = process_id.clone();
        tokio::spawn(async move { manager.watch_login(pid, window).await });
        Ok(WebviewStartResponse {
            process_id,
            status: "WAITING_LOGIN",
        })
    }

    pub fn get_status(&self, process_id: &str) -> Result<WebviewStatusResponse, ApiError> {
        let mut procs = self.processes();
        procs.retain(|_, p| {
            !matches!(&p.status, ProcessStatus::Done { completed_at, .. }
                if completed_at.elapsed() >= SNAPSHOT_CACHE_TTL)
        });
        let gone = || ApiError::new(StatusCode::GONE, "AUTH_ATTEMPT_EXPIRED");
        let entry = procs.get_mut(process_id).ok_or_else(gone)?;
        if matches!(entry.status, ProcessStatus::WaitingLogin)
            && entry.created_at.elapsed() >= LOGIN_TTL
        {
            entry.status = ProcessStatus::Failed {
                error_code: "AUTH_ATTEMPT_EXPIRED",
            };
        }
        let plain = |status| WebviewStatusResponse {
            status,
            session_state: None,
            error_code: None,
        };
        let reply = match &entry.status {
            ProcessStatus::WaitingLogin => plain("WAITING_LOGIN"),
            ProcessStatus::Fetching => plain("FETCHING"),
            ProcessStatus::Cancelled => plain("CANCELLED"),
            ProcessStatus::Failed { error_code } => WebviewStatusResponse {
                error_code: Some((*error_code).to_owned()),
                ..plain("FAILED")
            },
            // The session state leaves the shell once: the backend stores it, the shell forgets it.
            ProcessStatus::Done { session_state, .. } => WebviewStatusResponse {
                session_state: Some(session_state.clone()),
                ..plain("DONE")
            },
        };
        if matches!(entry.status, ProcessStatus::Done { .. }) {
            procs.remove(process_id);
        }
        Ok(reply)
    }

    pub fn cancel(&self, app: &AppHandle, process_id: &str) -> bool {
        let label = {
            let mut procs = self.processes();
            let Some(entry) = procs.get_mut(process_id) else {
                return false;
            };
            if entry.status.is_active() {
                entry.status = ProcessStatus::Cancelled;
            }
            entry.window_label.clone()
        };
        if let Some(win) = app.get_webview_window(&label) {
            let _ = win.destroy();
        }
        true
    }

    pub fn close_all(&self, app: &AppHandle) {
        let labels: Vec<String> = self
            .processes()
            .drain()
            .map(|(_, entry)| entry.window_label)
            .collect();
        for label in labels {
            if let Some(win) = app.get_webview_window(&label) {
                let _ = win.destroy();
            }
        }
    }

    fn mark_cancelled_if_active(&self, process_id: &str) {
        if let Some(entry) = self.processes().get_mut(process_id) {
            if entry.status.is_active() {
                entry.status = ProcessStatus::Cancelled;
                tracing::info!("Crédit Agricole WebView login cancelled by user");
            }
        }
    }

    fn mark_failed(&self, process_id: &str, error_code: &'static str) {
        if let Some(entry) = self.processes().get_mut(process_id) {
            if entry.status.is_active() {
                entry.status = ProcessStatus::Failed { error_code };
            }
        }
    }

    fn mark_fetching(&self, process_id: &str) -> bool {
        match self.processes().get_mut(process_id) {
            Some(entry) if matches!(entry.status, ProcessStatus::WaitingLogin) => {
                entry.status = ProcessStatus::Fetching;
                true
            }
            _ => false,
        }
    }

    /// Only an attempt still being read may complete: one that failed or was cancelled meanwhile
    /// stays so, whatever the snapshot it had started returns.
    fn mark_done(&self, process_id: &str, session_state: String) -> bool {
        match self.processes().get_mut(process_id) {
            Some(entry) if matches!(entry.status, ProcessStatus::Fetching) => {
                entry.status = ProcessStatus::Done {
                    session_state,
                    completed_at: Instant::now(),
                };
                true
            }
            _ => false,
        }
    }

    fn is_waiting(&self, process_id: &str) -> bool {
        self.processes()
            .get(process_id)
            .is_some_and(|e| matches!(e.status, ProcessStatus::WaitingLogin))
    }

    async fn watch_login(self: Arc<Self>, process_id: String, window: WebviewWindow) {
        let deadline = Instant::now() + LOGIN_TTL;
        loop {
            if !self.is_waiting(&process_id) {
                let _ = window.destroy();
                return;
            }
            if Instant::now() >= deadline {
                tracing::warn!("Crédit Agricole WebView login timed out");
                self.mark_failed(&process_id, "AUTH_ATTEMPT_EXPIRED");
                let _ = window.destroy();
                return;
            }
            let Ok(current_url) = window.url() else {
                self.mark_cancelled_if_active(&process_id);
                return;
            };
            if on_signed_in_page(&current_url)
                && document_ready_complete(&window).await
                && webview_fetch_json(&window, EP_PROBE, PROBE_TIMEOUT)
                    .await
                    .is_ok()
            {
                if !self.mark_fetching(&process_id) {
                    let _ = window.destroy();
                    return;
                }
                tracing::info!("Crédit Agricole WebView authenticated, reading balances");
                match self.finish_snapshot(&window).await {
                    Ok((session_state, parsed)) => {
                        self.remember_snapshot(&session_state, parsed);
                        self.mark_done(&process_id, session_state);
                    }
                    Err(err) => {
                        tracing::warn!(
                            "Crédit Agricole WebView snapshot failed (code={})",
                            err.detail
                        );
                        self.mark_failed(&process_id, err.detail);
                    }
                }
                let _ = window.destroy();
                return;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    async fn finish_snapshot(&self, window: &WebviewWindow) -> Result<(String, Parsed), ApiError> {
        let parsed =
            read_families(
                |path| async move { webview_fetch_json(window, &path, FETCH_TIMEOUT).await },
            )
            .await?;
        let win = window.clone();
        let raw_cookies = tokio::task::spawn_blocking(move || win.cookies())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let cookies = raw_cookies
            .into_iter()
            .map(|c| StoredCookie {
                name: c.name().to_owned(),
                value: c.value().to_owned(),
                domain: c.domain().map(str::to_owned),
                path: c.path().map(str::to_owned),
                expires: c.expires_datetime().map(|dt| dt.unix_timestamp()),
                http_only: c.http_only(),
                secure: c.secure(),
                same_site: c.same_site().map(|s| format!("{s:?}")),
            })
            .filter(cookie_in_scope)
            .collect();
        Ok((encode_session(cookies)?, parsed))
    }

    fn remember_snapshot(&self, session_state: &str, parsed: Parsed) {
        let now = Instant::now();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|_, v| v.expires_at > now);
        cache.insert(
            sha256_hex(session_state),
            CachedSnapshot {
                expires_at: now + SNAPSHOT_CACHE_TTL,
                parsed,
            },
        );
    }

    fn take_cached_snapshot(&self, session_state: &str) -> Option<Parsed> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let entry = cache.remove(&sha256_hex(session_state))?;
        (entry.expires_at > Instant::now()).then_some(entry.parsed)
    }

    /// Serves `POST /accounts`: the snapshot the window just read, else a replay of the stored
    /// cookies against the bank.
    pub async fn accounts(&self, session_state: &str) -> Result<AccountsResponse, ApiError> {
        let respond = |parsed: Parsed| AccountsResponse {
            accounts: parsed.accounts,
            unsupported: parsed.unsupported,
            session_state: session_state.to_owned(),
        };
        if let Some(parsed) = self.take_cached_snapshot(session_state) {
            return Ok(respond(parsed));
        }
        let cookies = decode_session(session_state)?;
        let header = cookie_header(&cookies, SITE_HOST);
        if header.is_empty() {
            return Err(ApiError::new(StatusCode::UNAUTHORIZED, "SESSION_EXPIRED"));
        }
        self.replay_json(&header, EP_PROBE).await?;
        let header = &header;
        let parsed =
            read_families(|path| async move { self.replay_json(header, &path).await }).await?;
        Ok(respond(parsed))
    }

    async fn replay_json(&self, cookie_header: &str, path: &str) -> Result<Value, ApiError> {
        let unavailable = || ApiError::new(StatusCode::BAD_GATEWAY, "UPSTREAM_UNAVAILABLE");
        let response = self
            .http
            .get(format!("https://{SITE_HOST}{path}"))
            .header("Accept", "application/json")
            .header(
                "Referer",
                format!("https://{SITE_HOST}{SITE_PATH}/synthese"),
            )
            .header("Cookie", cookie_header)
            .send()
            .await
            .map_err(|_| unavailable())?;
        let status = response.status();
        if status.is_redirection()
            || status == StatusCode::UNAUTHORIZED
            || status == StatusCode::FORBIDDEN
        {
            return Err(ApiError::new(StatusCode::UNAUTHORIZED, "SESSION_EXPIRED"));
        }
        if status != StatusCode::OK {
            return Err(unavailable());
        }
        let text = read_capped_text(response, MAX_RESPONSE_BYTES)
            .await
            .map_err(|err| match err {
                ReadBodyError::Transport => unavailable(),
                ReadBodyError::TooLarge => {
                    ApiError::new(StatusCode::BAD_GATEWAY, "UPSTREAM_FORMAT_CHANGED")
                }
            })?;
        ca_parsers::loads(&text).map_err(|code| ApiError::new(StatusCode::BAD_GATEWAY, code))
    }
}

/// Reads every family with `fetch` and merges them: balances come from the bank's own answers only.
async fn read_families<F, Fut>(fetch: F) -> Result<Parsed, ApiError>
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<Output = Result<Value, ApiError>>,
{
    let mut merged = Parsed::default();
    for family in FAMILIES {
        let root = fetch(format!("{EP_CONTRACTS}{family}")).await?;
        let parsed = ca_parsers::parse_family(&root, family)
            .map_err(|code| ApiError::new(StatusCode::BAD_GATEWAY, code))?;
        merged.accounts.extend(parsed.accounts);
        merged.unsupported.extend(parsed.unsupported);
    }
    Ok(merged)
}

/// Runs a same-origin `fetch(...)` inside the signed-in window and returns its JSON through an
/// ephemeral random `window` slot, so no cross-origin rule ever applies.
async fn webview_fetch_json(
    window: &WebviewWindow,
    path: &str,
    timeout: Duration,
) -> Result<Value, ApiError> {
    let unavailable = || ApiError::new(StatusCode::BAD_GATEWAY, "UPSTREAM_UNAVAILABLE");
    let slot = format!("__picsou_{}", random_hex(12));
    let path_js = serde_json::to_string(path).map_err(|_| unavailable())?;
    let start_js = format!(
        r#"(function(){{
  var k = "{slot}";
  window[k] = "{PENDING_SENTINEL}";
  fetch({path_js}, {{ method: "GET", credentials: "same-origin", redirect: "error", headers: {{ "Accept": "application/json" }} }})
    .then(function(r) {{
      return r.text().then(function(t) {{
        if (window[k] === "{PENDING_SENTINEL}") {{ window[k] = JSON.stringify({{ ok: true, status: r.status, text: t }}); }}
      }});
    }})
    .catch(function() {{
      if (window[k] === "{PENDING_SENTINEL}") {{ window[k] = JSON.stringify({{ ok: false, status: 0, text: "" }}); }}
    }});
}})();"#
    );
    window.eval(&start_js).map_err(|_| unavailable())?;
    let raw = poll_webview_slot(window, &slot, timeout, FETCH_POLL_INTERVAL)
        .await
        .map_err(|err| {
            tracing::debug!(
                reason = err.as_reason(),
                "Crédit Agricole WebView fetch failed"
            );
            unavailable()
        })?;

    #[derive(Deserialize)]
    struct Reply {
        ok: bool,
        status: u16,
        text: String,
    }
    let reply: Reply = serde_json::from_str(&raw)
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "UPSTREAM_FORMAT_CHANGED"))?;
    if !reply.ok || reply.text.len() > MAX_RESPONSE_BYTES {
        return Err(unavailable());
    }
    tracing::info!(
        path,
        status = reply.status,
        bytes = reply.text.len(),
        "Crédit Agricole WebView fetch answered"
    );
    match reply.status {
        200 => ca_parsers::loads(&reply.text)
            .map_err(|code| ApiError::new(StatusCode::BAD_GATEWAY, code)),
        401 | 403 => Err(ApiError::new(StatusCode::UNAUTHORIZED, "SESSION_EXPIRED")),
        _ => Err(unavailable()),
    }
}

// ─── hosts, cookies, session ─────────────────────────────────────────────────

/// The main frame may only ever be on the bank's own domain. The fraud-profiling frame the login
/// page embeds (a third-party CloudFront host) is a sub-frame: it passes the scheme check and is
/// never allowed as the main document.
pub fn is_allowed_main_frame(url: &Url) -> bool {
    is_allowed_main_frame_url(url, &[DOMAIN])
}

/// True on the signed-in pages of the bank's space, never on the sign-in service, nor on an OAuth
/// return still carrying its `code` and `state`.
pub fn on_signed_in_page(url: &Url) -> bool {
    if !is_allowed_main_frame(url) || url.host_str() != Some(SITE_HOST) {
        return false;
    }
    let path = url.path();
    if path != SITE_PATH && !path.starts_with(&format!("{SITE_PATH}/")) {
        return false;
    }
    let has = |name: &str| url.query_pairs().any(|(k, _)| k == name);
    !(has("code") && has("state")) && !has("error")
}

fn cookie_domain(cookie: &StoredCookie) -> String {
    cookie
        .domain
        .as_deref()
        .unwrap_or("")
        .trim_start_matches('.')
        .to_ascii_lowercase()
}

fn cookie_in_scope(cookie: &StoredCookie) -> bool {
    let domain = cookie_domain(cookie);
    !domain.is_empty() && is_domain_or_subdomain(&domain, DOMAIN)
}

/// The cookies the bank's space would receive: set on its own host or on a parent domain of it.
/// A cookie whose name or value could break out of the header is dropped.
fn cookie_header(cookies: &[StoredCookie], host: &str) -> String {
    let safe = |c: &&StoredCookie| {
        !c.name.is_empty()
            && !c.name.contains([';', '=', ' ', '\r', '\n'])
            && !c.value.contains([';', '\r', '\n'])
    };
    cookies
        .iter()
        .filter(|c| is_domain_or_subdomain(host, &cookie_domain(c)))
        .filter(safe)
        .map(|c| format!("{}={}", c.name, c.value))
        .collect::<Vec<_>>()
        .join("; ")
}

fn invalid_session() -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, "INVALID_SESSION_STATE")
}

fn encode_session(cookies: Vec<StoredCookie>) -> Result<String, ApiError> {
    if cookies.is_empty() || cookies.len() > MAX_COOKIES {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "UPSTREAM_FORMAT_CHANGED",
        ));
    }
    let raw =
        serde_json::to_vec(&SessionEnvelope { v: 1, cookies }).map_err(|_| invalid_session())?;
    Ok(BASE64.encode(raw))
}

fn decode_session(session_state: &str) -> Result<Vec<StoredCookie>, ApiError> {
    let raw = BASE64
        .decode(session_state)
        .map_err(|_| invalid_session())?;
    let envelope: SessionEnvelope = serde_json::from_slice(&raw).map_err(|_| invalid_session())?;
    let valid = envelope.v == 1
        && envelope.cookies.len() <= MAX_COOKIES
        && envelope.cookies.iter().all(cookie_in_scope);
    if valid {
        Ok(envelope.cookies)
    } else {
        Err(invalid_session())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn cookie(name: &str, domain: &str) -> StoredCookie {
        StoredCookie {
            name: name.to_owned(),
            value: "v".to_owned(),
            domain: Some(domain.to_owned()),
            path: None,
            expires: None,
            http_only: None,
            secure: None,
            same_site: None,
        }
    }

    fn entry(status: ProcessStatus) -> ProcessEntry {
        ProcessEntry {
            status,
            window_label: "w".to_owned(),
            created_at: Instant::now(),
        }
    }

    #[test]
    fn only_the_banks_own_domain_may_be_the_main_document() {
        let allowed = |s: &str| is_allowed_main_frame(&url(s));
        assert!(allowed(
            "https://espace-client.credit-agricole.fr/ca-paris/particulier"
        ));
        assert!(allowed("https://client.ca-connect.credit-agricole.fr/fe/"));
        assert!(!allowed("https://d2690szgt7mi0b.cloudfront.net/"));
        assert!(!allowed("https://credit-agricole.fr.evil.example/"));
        assert!(!allowed("https://evilcredit-agricole.fr/"));
        assert!(!allowed("http://espace-client.credit-agricole.fr/"));
        assert!(!allowed("https://u@espace-client.credit-agricole.fr/"));
    }

    #[test]
    fn signed_in_means_the_space_not_the_sign_in_service_or_an_oauth_return() {
        let signed_in = |s: &str| on_signed_in_page(&url(s));
        let space = "https://espace-client.credit-agricole.fr/ca-paris/particulier";
        assert!(signed_in(&format!("{space}/synthese")));
        assert!(signed_in(space));
        assert!(!signed_in(&format!("{space}?code=a&state=b")));
        assert!(!signed_in(&format!("{space}x")));
        assert!(!signed_in(
            "https://client.ca-connect.credit-agricole.fr/fe/"
        ));
        assert!(!signed_in(
            "https://www.credit-agricole.fr/ca-paris/particulier.html"
        ));
    }

    #[test]
    fn a_session_keeps_only_the_banks_cookies_and_sends_only_those_that_apply() {
        let jar = vec![
            cookie("a", ".credit-agricole.fr"),
            cookie("b", "espace-client.credit-agricole.fr"),
            cookie("c", "detail-dav.credit-agricole.fr"),
        ];
        assert_eq!(cookie_header(&jar, SITE_HOST), "a=v; b=v");
        assert!(cookie_in_scope(&jar[0]));
        assert!(!cookie_in_scope(&cookie(
            "t",
            "d2690szgt7mi0b.cloudfront.net"
        )));
        assert!(!cookie_in_scope(&cookie("t", "evilcredit-agricole.fr")));

        let state = encode_session(jar).unwrap();
        assert_eq!(decode_session(&state).unwrap().len(), 3);
        let outside =
            BASE64.encode(br#"{"v":1,"cookies":[{"name":"t","value":"v","domain":"x.example"}]}"#);
        assert_eq!(
            decode_session(&outside).unwrap_err().detail,
            "INVALID_SESSION_STATE"
        );
        assert_eq!(
            decode_session("###").unwrap_err().detail,
            "INVALID_SESSION_STATE"
        );
        assert!(encode_session(vec![]).is_err());
    }

    #[test]
    fn a_cookie_that_would_break_the_header_is_never_sent() {
        let mut bad = cookie("a", "credit-agricole.fr");
        bad.value = "x; injected=1".to_owned();
        assert_eq!(cookie_header(&[bad], SITE_HOST), "");
    }

    #[test]
    fn a_snapshot_arriving_after_the_attempt_failed_does_not_revive_it() {
        let manager = CaWebviewManager::new();
        manager
            .processes()
            .insert("p".to_owned(), entry(ProcessStatus::Fetching));
        manager.mark_failed("p", "AUTH_ATTEMPT_EXPIRED");
        assert!(!manager.mark_done("p", "state".to_owned()));
        assert_eq!(manager.get_status("p").unwrap().status, "FAILED");
    }

    #[test]
    fn the_session_state_leaves_the_shell_once() {
        let manager = CaWebviewManager::new();
        manager
            .processes()
            .insert("p".to_owned(), entry(ProcessStatus::Fetching));
        assert!(manager.mark_done("p", "state".to_owned()));
        let first = manager.get_status("p").unwrap();
        assert_eq!(first.status, "DONE");
        assert_eq!(first.session_state.as_deref(), Some("state"));
        assert_eq!(
            manager.get_status("p").unwrap_err().detail,
            "AUTH_ATTEMPT_EXPIRED"
        );
    }
}
