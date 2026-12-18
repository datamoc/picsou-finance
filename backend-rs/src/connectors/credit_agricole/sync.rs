//! CreditAgricoleSyncService: Crédit Agricole regional banks (Paris Île-de-France first). The member
//! signs in in a window of Picsou Desktop that shows the bank's own page, so no identifier, keypad
//! position or code ever reaches Picsou: only the resulting cookie jar is kept, encrypted, in
//! `sidecar_session`. Fail closed: an incomplete snapshot never replaces what a previous sync
//! imported, and products the connector does not read are reported by id and family only.
//!
//! First version: current accounts and the PER, balance only. Operations and PER positions live in
//! the bank's per-product pages and are not read yet.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::AppState;
use crate::connectors::sidecar::session::{SidecarSession, SidecarSyncStatus};
use crate::connectors::sidecar::{
    JobResult, SidecarClient, SidecarHttp, SyncError, SyncJob, SyncStrategy, SyncTemplate,
};
use crate::db::{AsDbHandle, DbHandle};
use crate::error::{AppError, AppResult};
use crate::ledger::accounts::{self, NewAccount};
use crate::ledger::model::{Account, AccountType};
use crate::ledger::prices::PriceNeeds;
use crate::ledger::providers::CREDIT_AGRICOLE as PROVIDER;
use crate::ledger::sidecar::{SidecarBank, SidecarErrorCode, SourceSyncResult};
use crate::ledger::sync_values::{clean, limit};
use crate::ledger::valuation::{self, SnapshotContext};
use crate::ledger::{holdings, members, snapshots};

const BANK: SidecarBank = SidecarBank::CreditAgricole;
const EXTERNAL_ID_PREFIX: &str = "ca_";
const MAX_EXTERNAL_ID_LENGTH: usize = 100;
const MAX_UNSUPPORTED: usize = 100;
const ACCOUNTS_TIMEOUT: Duration = Duration::from_secs(180);
const WEBVIEW_TIMEOUT: Duration = Duration::from_secs(30);
const WEBVIEW_ATTEMPT_SECONDS: i64 = 360;

/// Whether the Desktop shell, which owns the bank's sign-in window, answers on this deployment.
pub fn webview_supported(state: &AppState) -> bool {
    state.config.desktop.eq_ignore_ascii_case("true")
        && !state.connectors.base_url(BANK.service_name()).is_empty()
}

// --- pending logins ---------------------------------------------------------------

/// A sign-in window in flight: its owner and its deadline. Nothing the member typed is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingLogin {
    member_id: i64,
    deadline: DateTime<Utc>,
    generation: u64,
}

#[derive(Default)]
struct LoginMaps {
    pending: HashMap<String, PendingLogin>,
    /// Bumped by a disconnect: a login waiting on the bank meanwhile stores nothing.
    generations: HashMap<i64, u64>,
}

#[derive(Default)]
pub struct Logins {
    maps: Mutex<LoginMaps>,
    /// A session write and a disconnect never interleave.
    write: tokio::sync::Mutex<()>,
}

impl Logins {
    fn maps(&self) -> MutexGuard<'_, LoginMaps> {
        self.maps
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn generation(&self, member_id: i64) -> u64 {
        self.maps()
            .generations
            .get(&member_id)
            .copied()
            .unwrap_or(0)
    }

    fn evict_expired(&self, now: DateTime<Utc>) {
        self.maps().pending.retain(|_, p| p.deadline > now);
    }

    fn remove(&self, process_id: &str) {
        self.maps().pending.remove(process_id);
    }

    fn owned_attempt(
        &self,
        process_id: &str,
        member_id: i64,
        now: DateTime<Utc>,
    ) -> Result<PendingLogin, SyncError> {
        self.maps()
            .pending
            .get(process_id)
            .filter(|p| p.member_id == member_id && p.deadline > now)
            .cloned()
            .ok_or_else(|| {
                error(
                    SidecarErrorCode::AuthAttemptExpired,
                    "Crédit Agricole sign-in attempt expired",
                )
            })
    }

    fn require_generation(&self, member_id: i64, generation: u64) -> Result<(), SyncError> {
        if self.generation(member_id) != generation {
            return Err(error(
                SidecarErrorCode::AuthAttemptExpired,
                "The Crédit Agricole connection was removed during the login",
            ));
        }
        Ok(())
    }
}

fn logins(state: &AppState) -> Arc<Logins> {
    state
        .connectors
        .jobs
        .local::<Logins>("credit-agricole-logins")
}

/// Informational only; rebuilt by every successful sync, so a restart shows none until the next.
#[derive(Default)]
struct UnsupportedByMember(Mutex<HashMap<i64, Vec<UnsupportedProduct>>>);

impl UnsupportedByMember {
    fn map(&self) -> MutexGuard<'_, HashMap<i64, Vec<UnsupportedProduct>>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn unsupported_by_member(state: &AppState) -> Arc<UnsupportedByMember> {
    state
        .connectors
        .jobs
        .local::<UnsupportedByMember>("credit-agricole-unsupported")
}

/// The scheduled sweep of abandoned sign-in windows.
pub fn evict_expired_pending_logins(state: &AppState) {
    logins(state).evict_expired(state.clock.now());
}

// --- responses ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsupportedProduct {
    pub external_id: String,
    pub family_code: String,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatusResponse {
    pub is_active: bool,
    pub sync_status: SidecarSyncStatus,
    pub last_sync_started_at: Option<DateTime<Utc>>,
    pub last_sync_completed_at: Option<DateTime<Utc>>,
    pub last_successful_sync_at: Option<DateTime<Utc>>,
    pub last_sync_error: Option<SidecarErrorCode>,
    pub unsupported: Vec<UnsupportedProduct>,
    pub unsupported_count: usize,
    /// Present and `true` only on Picsou Desktop, where the sign-in window is available.
    pub webview_login_supported: Option<bool>,
}

impl SessionStatusResponse {
    fn inactive(webview_login_supported: Option<bool>) -> Self {
        Self {
            is_active: false,
            sync_status: SidecarSyncStatus::Idle,
            last_sync_started_at: None,
            last_sync_completed_at: None,
            last_successful_sync_at: None,
            last_sync_error: None,
            unsupported: Vec::new(),
            unsupported_count: 0,
            webview_login_supported,
        }
    }
}

fn to_status(state: &AppState, session: &SidecarSession) -> SessionStatusResponse {
    let unsupported = unsupported_by_member(state)
        .map()
        .get(&session.member_id)
        .cloned()
        .unwrap_or_default();
    SessionStatusResponse {
        is_active: session.active,
        sync_status: session.sync_status,
        last_sync_started_at: session.last_sync_started_at,
        last_sync_completed_at: session.last_sync_completed_at,
        last_successful_sync_at: session.last_successful_sync_at,
        last_sync_error: session.last_sync_error,
        unsupported_count: unsupported.len(),
        unsupported,
        webview_login_supported: webview_supported(state).then_some(true),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebviewStartResponse {
    pub process_id: String,
    pub status: String,
}

#[serde_with::skip_serializing_none]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebviewStatusResponse {
    pub status: String,
    pub error_code: Option<SidecarErrorCode>,
    pub session: Option<SessionStatusResponse>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebviewCancelResponse {
    pub cancelled: bool,
}

// --- what the Desktop shell answers --------------------------------------------------

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct BridgeWebviewStart {
    process_id: Option<String>,
    status: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct BridgeWebviewStatus {
    status: Option<String>,
    session_state: Option<String>,
    error_code: Option<String>,
}

/// One product, in the shell's own vocabulary. `balance` is what the bank shows.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountData {
    external_id: Option<String>,
    kind: Option<String>,
    name: Option<String>,
    balance: Option<Decimal>,
    currency: Option<String>,
    snapshot_complete: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Unsupported {
    external_id: Option<String>,
    family_code: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountsSnapshot {
    accounts: Option<Vec<AccountData>>,
    unsupported: Option<Vec<Unsupported>>,
}

fn error(code: SidecarErrorCode, message: &str) -> SyncError {
    SyncError::new(code, message)
}

fn invalid(message: &str) -> SyncError {
    error(SidecarErrorCode::InvalidData, message)
}

fn template() -> SyncTemplate<Strategy> {
    SyncTemplate::new(BANK, Strategy, false)
}

// --- sign-in window ----------------------------------------------------------------

fn require_webview(state: &AppState) -> AppResult<()> {
    if webview_supported(state) {
        Ok(())
    } else {
        Err(AppError::NotFound(
            "Crédit Agricole sign-in is only available in Picsou Desktop".to_owned(),
        ))
    }
}

/// Opens the bank's own page in a window of the Desktop shell; the attempt is remembered for its
/// member until the window reports.
pub async fn start_webview(state: &AppState, member_id: i64) -> AppResult<WebviewStartResponse> {
    require_webview(state)?;
    let logins = logins(state);
    let generation = logins.generation(member_id);
    let message = "Could not start the Crédit Agricole sign-in window";
    let client = SidecarClient::new(state, BANK, SidecarErrorCode::AuthAttemptExpired);
    let response = client
        .post_raw("/webview/start", &json!({}), WEBVIEW_TIMEOUT)
        .await
        .map_err(|e| client.map_call_error(message, e))?;
    if !response.is_success() {
        return Err(client
            .map_status(
                message,
                &response,
                Some(SidecarErrorCode::UpstreamUnavailable),
            )
            .into());
    }
    let started: BridgeWebviewStart = client
        .decode(message, &response)?
        .ok_or_else(|| client.coded(SidecarErrorCode::UpstreamUnavailable, message))?;
    let Some(process_id) = started.process_id.filter(|s| clean(Some(s)).is_some()) else {
        return Err(error(
            SidecarErrorCode::UpstreamFormatChanged,
            "The Crédit Agricole sign-in window did not return a process identifier",
        )
        .into());
    };
    let status = started.status.unwrap_or_else(|| "WAITING_LOGIN".to_owned());
    let now = state.clock.now();
    let registered = {
        let _write = logins.write.lock().await;
        logins.require_generation(member_id, generation).map(|()| {
            logins.evict_expired(now);
            logins.maps().pending.insert(
                process_id.clone(),
                PendingLogin {
                    member_id,
                    deadline: now + chrono::Duration::seconds(WEBVIEW_ATTEMPT_SECONDS),
                    generation,
                },
            );
        })
    };
    if let Err(err) = registered {
        cancel_bridge_webview(state, &process_id).await;
        return Err(err.into());
    }
    Ok(WebviewStartResponse { process_id, status })
}

async fn cancel_bridge_webview(state: &AppState, process_id: &str) {
    if !webview_supported(state) {
        return;
    }
    let http = SidecarHttp::new(state, BANK.service_name(), BANK.label());
    let path = format!("/webview/cancel/{process_id}");
    let _ = http
        .send::<Value>(http::Method::POST, &path, Some(&json!({})), WEBVIEW_TIMEOUT)
        .await;
}

fn waiting(status: String) -> WebviewStatusResponse {
    WebviewStatusResponse {
        status,
        error_code: None,
        session: None,
    }
}

/// Asks the shell how the window is doing. When the member has signed in, the session the shell
/// hands over is stored (encrypted) and the first sync is queued.
pub async fn poll_webview_status(
    state: &AppState,
    process_id: &str,
    member_id: i64,
) -> AppResult<WebviewStatusResponse> {
    require_webview(state)?;
    let logins = logins(state);
    let current = logins.owned_attempt(process_id, member_id, state.clock.now())?;
    let message = "Could not read the Crédit Agricole sign-in status";
    let client = SidecarClient::new(state, BANK, SidecarErrorCode::AuthAttemptExpired);
    let http = SidecarHttp::new(state, BANK.service_name(), BANK.label());
    let path = format!("/webview/status/{process_id}");
    let raw = http
        .send::<()>(http::Method::GET, &path, None, WEBVIEW_TIMEOUT)
        .await
        .map_err(|e| client.map_call_error(message, e))?;
    if !raw.is_success() {
        let mapped = client.map_status(message, &raw, None);
        if raw.status == http::StatusCode::GONE || raw.status == http::StatusCode::NOT_FOUND {
            logins.remove(process_id);
        }
        return Err(mapped.into());
    }
    let bridge: BridgeWebviewStatus = client
        .decode(message, &raw)?
        .ok_or_else(|| client.coded(SidecarErrorCode::UpstreamUnavailable, message))?;
    let status = bridge.status.unwrap_or_else(|| "FAILED".to_owned());
    match status.as_str() {
        "WAITING_LOGIN" | "FETCHING" => Ok(waiting(status)),
        "CANCELLED" => {
            logins.remove(process_id);
            Ok(waiting(status))
        }
        "FAILED" => {
            logins.remove(process_id);
            Ok(WebviewStatusResponse {
                status,
                error_code: Some(
                    BANK.parse(bridge.error_code.as_deref())
                        .unwrap_or(SidecarErrorCode::UpstreamUnavailable),
                ),
                session: None,
            })
        }
        "DONE" => {
            let Some(plain_state) = bridge.session_state.filter(|s| clean(Some(s)).is_some())
            else {
                logins.remove(process_id);
                return Err(invalid("Crédit Agricole sign-in did not return a session").into());
            };
            let template = template();
            let job = {
                let _write = logins.write.lock().await;
                logins.require_generation(member_id, current.generation)?;
                // Only one concurrent poll stores the session and starts the sync.
                if logins.maps().pending.remove(process_id).is_none() {
                    let session = get_status(state, member_id).await?;
                    return Ok(WebviewStatusResponse {
                        status: "SYNCING".to_owned(),
                        error_code: None,
                        session: Some(session),
                    });
                }
                let mut tx = state.db.begin().await?;
                let job = template
                    .insert_queued(
                        state,
                        &mut tx.as_handle(),
                        member_id,
                        plain_state,
                        false,
                        |_| Ok(()),
                    )
                    .await?;
                tx.commit().await?;
                job
            };
            let session = get_status(state, member_id).await?;
            template.submit(state, job)?;
            Ok(WebviewStatusResponse {
                status: "SYNCING".to_owned(),
                error_code: None,
                session: Some(session),
            })
        }
        _ => {
            logins.remove(process_id);
            Err(error(
                SidecarErrorCode::UpstreamFormatChanged,
                "The Crédit Agricole sign-in window returned an unexpected status",
            )
            .into())
        }
    }
}

pub async fn cancel_webview(
    state: &AppState,
    process_id: &str,
    member_id: i64,
) -> AppResult<WebviewCancelResponse> {
    require_webview(state)?;
    let logins = logins(state);
    let owned = logins
        .maps()
        .pending
        .get(process_id)
        .is_some_and(|p| p.member_id == member_id);
    if !owned {
        return Ok(WebviewCancelResponse { cancelled: false });
    }
    logins.remove(process_id);
    cancel_bridge_webview(state, process_id).await;
    Ok(WebviewCancelResponse { cancelled: true })
}

// --- sync ------------------------------------------------------------------------------

pub async fn queue_sync(state: &AppState, member_id: i64) -> AppResult<SessionStatusResponse> {
    let session = template().queue(state, member_id, false).await?;
    Ok(to_status(state, &session))
}

pub struct Strategy;

pub struct Prepared {
    accounts: Vec<PreparedAccount>,
    unsupported: Vec<UnsupportedProduct>,
}

struct PreparedAccount {
    external_id: String,
    name: String,
    account_type: AccountType,
    balance_eur: Decimal,
}

#[async_trait]
impl SyncStrategy for Strategy {
    type Prepared = Prepared;

    async fn fetch(&self, state: &AppState, job: &SyncJob) -> JobResult<Prepared> {
        let message = "Could not fetch Crédit Agricole accounts";
        let snapshot: AccountsSnapshot = template()
            .read_rotating_snapshot(
                state,
                job,
                SidecarClient::new(state, BANK, SidecarErrorCode::SessionExpired),
                "/accounts",
                ACCOUNTS_TIMEOUT,
                message,
            )
            .await?
            .ok_or_else(|| error(SidecarErrorCode::UpstreamUnavailable, message))?;
        Ok(prepare(snapshot)?)
    }

    async fn commit(
        &self,
        state: &AppState,
        conn: &mut DbHandle<'_>,
        _session: &mut SidecarSession,
        job: &SyncJob,
        prepared: &Prepared,
        synced_at: DateTime<Utc>,
    ) -> JobResult<()> {
        if members::find_by_id(&mut *conn, job.member_id)
            .await?
            .is_none()
        {
            return Err(AppError::NotFound("Family member not found".to_owned()).into());
        }
        // Read before the upserts: only what a previous sync imported can be closed.
        let imported =
            accounts::find_all_by_member_and_provider(&mut *conn, job.member_id, PROVIDER).await?;
        for data in &prepared.accounts {
            upsert_account(state, conn, data, job.member_id, synced_at).await?;
        }
        close_unlisted_accounts(state, conn, prepared, imported, job.member_id, synced_at).await?;
        unsupported_by_member(state)
            .map()
            .insert(job.member_id, prepared.unsupported.clone());
        Ok(())
    }

    fn price_needs(&self, prepared: &Prepared) -> PriceNeeds {
        let mut needs = PriceNeeds::default();
        for account in &prepared.accounts {
            needs.account(account.account_type, "EUR", None, [""; 0]);
        }
        needs
    }

    fn describe(&self, prepared: &Prepared) -> String {
        format!(
            "accounts={}, unsupported={}",
            prepared.accounts.len(),
            prepared.unsupported.len()
        )
    }

    fn redacts_unexpected_failures(&self) -> bool {
        true
    }
}

fn prepare(snapshot: AccountsSnapshot) -> Result<Prepared, SyncError> {
    let raw_accounts = snapshot.accounts.unwrap_or_default();
    if raw_accounts.is_empty() {
        return Err(error(
            SidecarErrorCode::PortfolioIncomplete,
            "Crédit Agricole returned no account",
        ));
    }
    let mut external_ids = HashSet::new();
    let mut accounts = Vec::with_capacity(raw_accounts.len());
    for account in raw_accounts {
        if account.snapshot_complete != Some(true) {
            return Err(error(
                SidecarErrorCode::PortfolioIncomplete,
                "Crédit Agricole returned an incomplete snapshot",
            ));
        }
        let external_id = stable_external_id(account.external_id.as_deref())?;
        if !external_ids.insert(external_id.clone()) {
            return Err(invalid("Crédit Agricole returned duplicate accounts"));
        }
        accounts.push(prepare_account(account, external_id)?);
    }
    let mut unsupported = Vec::new();
    for item in snapshot.unsupported.unwrap_or_default() {
        let (Some(external_id), Some(family_code)) = (
            clean(item.external_id.as_deref()),
            clean(item.family_code.as_deref()),
        ) else {
            return Err(invalid(
                "Crédit Agricole returned an invalid unsupported product list",
            ));
        };
        if unsupported.len() >= MAX_UNSUPPORTED {
            tracing::warn!(
                "Crédit Agricole unsupported-product list truncated at {MAX_UNSUPPORTED}"
            );
            break;
        }
        unsupported.push(UnsupportedProduct {
            external_id,
            family_code,
        });
    }
    Ok(Prepared {
        accounts,
        unsupported,
    })
}

fn prepare_account(
    account: AccountData,
    external_id: String,
) -> Result<PreparedAccount, SyncError> {
    let account_type = type_of(account.kind.as_deref())?;
    let Some(balance) = account.balance else {
        return Err(invalid(
            "Crédit Agricole returned an account without a balance",
        ));
    };
    if !clean(account.currency.as_deref()).is_some_and(|c| c.eq_ignore_ascii_case("EUR")) {
        return Err(invalid("Crédit Agricole returned a non-euro account"));
    }
    // A current account may be overdrawn; a pension plan may not.
    if account_type != AccountType::Checking && balance < Decimal::ZERO {
        return Err(invalid(
            "Crédit Agricole returned a negative balance on a savings product",
        ));
    }
    Ok(PreparedAccount {
        external_id,
        name: limit(account.name.as_deref(), 100, "Crédit Agricole account"),
        account_type,
        balance_eur: balance,
    })
}

fn type_of(kind: Option<&str>) -> Result<AccountType, SyncError> {
    let kind = kind.ok_or_else(|| invalid("Crédit Agricole returned an account without a kind"))?;
    match kind {
        "CURRENT_ACCOUNT" => Ok(AccountType::Checking),
        "PER" => Ok(AccountType::Per),
        // Never guess: an unknown kind means the format moved under us.
        _ => Err(error(
            SidecarErrorCode::UpstreamFormatChanged,
            "Crédit Agricole returned an unknown account kind",
        )),
    }
}

fn snapshot_context(state: &AppState) -> SnapshotContext<'_> {
    SnapshotContext {
        prices: &*state.ledger.prices,
        today: state.clock.today(),
        now: state.clock.now(),
    }
}

async fn upsert_account(
    state: &AppState,
    conn: &mut DbHandle<'_>,
    data: &PreparedAccount,
    member_id: i64,
    synced_at: DateTime<Utc>,
) -> JobResult<()> {
    let existing =
        accounts::find_by_external_id_and_member(&mut *conn, &data.external_id, member_id).await?;
    let mut account = match existing {
        Some(account) => account,
        None => {
            if accounts::exists_soft_deleted_by_external_id(
                &mut *conn,
                &data.external_id,
                member_id,
            )
            .await?
            {
                tracing::info!(
                    "Crédit Agricole skipped a soft-deleted account (member={member_id})"
                );
                return Ok(());
            }
            let mut draft = NewAccount::new(member_id, data.name.clone(), data.account_type);
            draft.external_account_id = Some(data.external_id.clone());
            draft.provider = Some(PROVIDER.to_owned());
            draft.is_manual = false;
            draft.color = color_for(data.account_type).to_owned();
            accounts::insert(&mut *conn, &draft, state.clock.now()).await?
        }
    };
    account.name = data.name.clone();
    account.account_type = data.account_type;
    account.provider = Some(PROVIDER.to_owned());
    account.currency = "EUR".to_owned();
    account.is_manual = false;
    account.external_account_id = Some(data.external_id.clone());
    account.current_balance = data.balance_eur;
    account.cash_balance = None;
    account.last_synced_at = Some(synced_at);
    let saved = accounts::update(&mut *conn, &account, state.clock.now()).await?;
    let ctx = snapshot_context(state);
    valuation::upsert_snapshot(&mut *conn, &ctx, &saved, data.balance_eur, ctx.today).await?;
    Ok(())
}

/// Zeroes the imported accounts a complete snapshot no longer lists: the customer closed or
/// transferred them (closed at zero, not soft deleted, which would block an account that
/// reopens). Only ids this connector wrote are in scope. A product listed as unsupported is still
/// held and keeps its balance; a capped list may hide one, so nothing is closed then.
async fn close_unlisted_accounts(
    state: &AppState,
    conn: &mut DbHandle<'_>,
    prepared: &Prepared,
    imported: Vec<Account>,
    member_id: i64,
    synced_at: DateTime<Utc>,
) -> JobResult<()> {
    if prepared.unsupported.len() >= MAX_UNSUPPORTED {
        tracing::warn!(
            "Crédit Agricole unsupported-product list is capped, keeping every unlisted account (member={member_id})"
        );
        return Ok(());
    }
    let mut kept: HashSet<String> = prepared
        .accounts
        .iter()
        .map(|a| a.external_id.clone())
        .collect();
    kept.extend(
        prepared
            .unsupported
            .iter()
            .map(|p| prefixed(&p.external_id)),
    );
    for mut account in imported {
        let in_scope = account
            .external_account_id
            .as_deref()
            .is_some_and(|id| id.starts_with(EXTERNAL_ID_PREFIX) && !kept.contains(id));
        if !in_scope || account.is_manual || account.current_balance.is_zero() {
            continue;
        }
        tracing::info!(
            "Crédit Agricole no longer lists an imported account, closing it at zero (member={member_id}; account={})",
            account.id
        );
        account.current_balance = Decimal::ZERO;
        account.cash_balance = None;
        account.last_synced_at = Some(synced_at);
        let saved = accounts::update(&mut *conn, &account, state.clock.now()).await?;
        holdings::delete_by_account(&mut *conn, saved.id).await?;
        snapshots::upsert(
            &mut *conn,
            saved.id,
            Decimal::ZERO,
            Decimal::ZERO,
            state.clock.today(),
            state.clock.now(),
        )
        .await?;
    }
    Ok(())
}

fn color_for(account_type: AccountType) -> &'static str {
    match account_type {
        AccountType::Per => "#8b5cf6",
        _ => "#16a34a",
    }
}

fn stable_external_id(raw: Option<&str>) -> Result<String, SyncError> {
    clean(raw)
        .map(|cleaned| prefixed(&cleaned))
        .filter(|id| id.encode_utf16().count() <= MAX_EXTERNAL_ID_LENGTH)
        .ok_or_else(|| invalid("Crédit Agricole returned an invalid account identifier"))
}

/// The form an id is stored under, shared by accounts and unsupported products.
fn prefixed(cleaned: &str) -> String {
    if cleaned.starts_with(EXTERNAL_ID_PREFIX) {
        cleaned.to_owned()
    } else {
        format!("{EXTERNAL_ID_PREFIX}{cleaned}")
    }
}

// --- status ----------------------------------------------------------------------------

pub async fn get_status(state: &AppState, member_id: i64) -> AppResult<SessionStatusResponse> {
    let webview = webview_supported(state).then_some(true);
    Ok(template().find(state, member_id).await?.map_or_else(
        || SessionStatusResponse::inactive(webview),
        |s| to_status(state, &s),
    ))
}

/// Forgets the stored session in Picsou only and cancels any sign-in window in flight.
pub async fn clear_session(state: &AppState, member_id: i64) -> AppResult<bool> {
    let logins = logins(state);
    let cancelled_windows = {
        let _write = logins.write.lock().await;
        let mut maps = logins.maps();
        *maps.generations.entry(member_id).or_insert(0) += 1;
        let windows: Vec<String> = maps
            .pending
            .iter()
            .filter(|(_, p)| p.member_id == member_id)
            .map(|(id, _)| id.clone())
            .collect();
        maps.pending.retain(|_, p| p.member_id != member_id);
        windows
    };
    unsupported_by_member(state).map().remove(&member_id);
    let removed = template().clear(state, member_id).await?;
    for process_id in cancelled_windows {
        cancel_bridge_webview(state, &process_id).await;
    }
    Ok(removed)
}

pub async fn recover_interrupted_syncs(state: &AppState) -> sqlx::Result<u64> {
    template().recover_interrupted(state).await
}

/// The daily scheduler's entry.
pub async fn resync_reporting(state: &AppState, member_id: i64) -> SourceSyncResult {
    template().resync_reporting(state, member_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(kind: &str, balance: &str) -> AccountData {
        AccountData {
            external_id: Some("12345678901".to_owned()),
            kind: Some(kind.to_owned()),
            name: Some("Compte de Dépôt".to_owned()),
            balance: balance.parse().ok(),
            currency: Some("EUR".to_owned()),
            snapshot_complete: Some(true),
        }
    }

    fn snapshot(accounts: Vec<AccountData>) -> AccountsSnapshot {
        AccountsSnapshot {
            accounts: Some(accounts),
            unsupported: None,
        }
    }

    #[test]
    fn an_account_id_is_stored_with_the_connector_prefix_once() {
        assert_eq!(prefixed("12345678901"), "ca_12345678901");
        assert_eq!(prefixed("ca_12345678901"), "ca_12345678901");
    }

    #[test]
    fn a_current_account_may_be_overdrawn_but_a_pension_plan_may_not() {
        let prepared = prepare(snapshot(vec![account("CURRENT_ACCOUNT", "-12.50")])).unwrap();
        assert_eq!(prepared.accounts[0].balance_eur.to_string(), "-12.50");
        let refused = prepare(snapshot(vec![account("PER", "-1")])).err().unwrap();
        assert_eq!(refused.code(), Some(SidecarErrorCode::InvalidData.as_str()));
    }

    #[test]
    fn an_unknown_kind_means_the_format_moved() {
        let refused = prepare(snapshot(vec![account("LIVRET_A", "10")]))
            .err()
            .unwrap();
        assert_eq!(
            refused.code(),
            Some(SidecarErrorCode::UpstreamFormatChanged.as_str())
        );
    }

    #[test]
    fn an_incomplete_or_empty_snapshot_never_replaces_what_was_imported() {
        let mut partial = account("CURRENT_ACCOUNT", "10");
        partial.snapshot_complete = Some(false);
        for refused in [prepare(snapshot(vec![partial])), prepare(snapshot(vec![]))] {
            assert_eq!(
                refused.err().unwrap().code(),
                Some(SidecarErrorCode::PortfolioIncomplete.as_str())
            );
        }
    }

    #[test]
    fn a_duplicate_account_is_refused() {
        let refused = prepare(snapshot(vec![
            account("CURRENT_ACCOUNT", "1"),
            account("CURRENT_ACCOUNT", "2"),
        ]))
        .err()
        .unwrap();
        assert_eq!(refused.code(), Some(SidecarErrorCode::InvalidData.as_str()));
    }
}
