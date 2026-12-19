//! Lucya (app.lucya.com), life insurance and PER: one call signs in, reads the contracts and
//! writes one account per contract, with the allocation each contract page lists as its holding
//! lines — the euro fund read as monetary, a unit-account fund under its ISIN. Nothing about the
//! sign-in is stored, neither a session nor the password, so there is no scheduled sync: refreshing
//! means signing in again. When the account asks for the authenticator code, the sign-in waits in
//! memory only — the session cookies, never written down — until `/api/lucya/refresh/mfa` posts it
//! or the attempt expires.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use axum::Json as AxumJson;
use axum::extract::State;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::sidecar::SyncError;
use super::sidecar::portfolio::{self, PortfolioAccount};
use super::sidecar::web::consume;
use crate::AppState;
use crate::auth::Auth;
use crate::db::AsDbHandle;
use crate::error::{AppError, AppResult};
use crate::http::client_ip::ClientIp;
use crate::http::json::{Errors, Json, Validate};
use crate::http::rate_limit::policies;
use crate::ledger::accounts;
use crate::ledger::members;
use crate::ledger::model::{AccountType, HoldingDraft, WealthTier, normalize_isin};
use crate::native_sidecars::lucya::{self, CodeOutcome, Contract, MfaSession, SignIn, Support};
use crate::routes::Routes;

const PROVIDER: &str = "Lucya";
const EXTERNAL_ID_PREFIX: &str = "lucya_";
const ACCOUNT_COLOR: &str = "#0f766e";
/// The width of `account.name`.
const ACCOUNT_NAME_MAX: usize = 100;
/// The width of `account_holding.name`.
const HOLDING_NAME_MAX: usize = 255;
/// The ticker prefix for a line whose code is not an ISIN, so it never collides with a market
/// ticker.
const TICKER_PREFIX: &str = "LUCYA-";
const AUTH_RATE_LIMITED: &str = "Too many Lucya sign-in attempts. Please wait before trying again.";
/// A parked sign-in waits ten minutes for its code, as the Natixis attempts do.
const PENDING_ATTEMPT_SECONDS: i64 = 600;

pub fn register(routes: &mut Routes) {
    routes.post("/api/lucya/refresh", refresh);
    routes.post("/api/lucya/refresh/mfa", complete);
}

/// A sign-in parked on the second-factor page, held in memory only: the session cookies live in
/// the client, and the attempt belongs to one member until it expires.
#[derive(Clone)]
pub struct PendingMfa {
    session: MfaSession,
    member_id: i64,
    expires_at: DateTime<Utc>,
}

/// The parked sign-ins, keyed by the process id the first call handed out.
#[derive(Default)]
pub struct PendingMfaLogins {
    inner: Mutex<HashMap<String, PendingMfa>>,
}

impl PendingMfaLogins {
    fn inner(&self) -> std::sync::MutexGuard<'_, HashMap<String, PendingMfa>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn evict_expired(&self, now: DateTime<Utc>) -> usize {
        let mut inner = self.inner();
        let before = inner.len();
        inner.retain(|_, p| p.expires_at > now);
        before - inner.len()
    }

    pub fn put(&self, process_id: String, pending: PendingMfa) {
        self.inner().insert(process_id, pending);
    }

    pub fn get(&self, process_id: &str) -> Option<PendingMfa> {
        self.inner().get(process_id).cloned()
    }

    pub fn remove(&self, process_id: &str) {
        self.inner().remove(process_id);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RefreshRequest {
    #[serde(default)]
    identifier: String,
    #[serde(default)]
    password: String,
}

/// The reader itself refuses an empty or oversized identifier or password (INVALID_DATA).
impl Validate for RefreshRequest {
    fn validate(&self, _errors: &mut Errors) {}
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RefreshResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    contract_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    process_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mfa_required: Option<bool>,
}

impl RefreshResponse {
    fn contracts(count: usize) -> Self {
        Self {
            contract_count: Some(count),
            process_id: None,
            mfa_required: None,
        }
    }
}

fn refused(error: crate::native_sidecars::NativeSidecarError) -> AppError {
    AppError::from(SyncError::with_code(
        error.detail,
        "Could not read the Lucya contracts",
    ))
}

async fn refresh(
    State(state): State<AppState>,
    auth: Auth,
    ip: ClientIp,
    Json(req): Json<RefreshRequest>,
) -> AppResult<AxumJson<RefreshResponse>> {
    consume(&state, &policies::LUCYA_AUTH, &ip, AUTH_RATE_LIMITED)?;
    let base = lucya::base_url(state.config.native_sidecar_url("lucya"));
    match lucya::sign_in(base, &req.identifier, &req.password)
        .await
        .map_err(refused)?
    {
        SignIn::Contracts(contracts) => {
            import(&state, auth.member_id, &contracts).await?;
            Ok(AxumJson(RefreshResponse::contracts(contracts.len())))
        }
        SignIn::MfaRequired(session) => {
            let now = state.clock.now();
            let logins = &state.connectors.lucya_logins;
            logins.evict_expired(now);
            let process_id = uuid::Uuid::new_v4().to_string();
            logins.put(
                process_id.clone(),
                PendingMfa {
                    session,
                    member_id: auth.member_id,
                    expires_at: now + chrono::Duration::seconds(PENDING_ATTEMPT_SECONDS),
                },
            );
            Ok(AxumJson(RefreshResponse {
                contract_count: None,
                process_id: Some(process_id),
                mfa_required: Some(true),
            }))
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompleteRequest {
    #[serde(default)]
    process_id: String,
    #[serde(default)]
    code: String,
}

/// The reader itself refuses an unknown attempt or a malformed code (INVALID_DATA).
impl Validate for CompleteRequest {
    fn validate(&self, _errors: &mut Errors) {}
}

/// Posts the authenticator code to a parked sign-in. A refused code keeps the attempt alive with
/// the fresh token the page came back with; anything terminal drops it.
async fn complete(
    State(state): State<AppState>,
    auth: Auth,
    ip: ClientIp,
    Json(req): Json<CompleteRequest>,
) -> AppResult<AxumJson<RefreshResponse>> {
    consume(&state, &policies::LUCYA_COMPLETE, &ip, AUTH_RATE_LIMITED)?;
    let logins = &state.connectors.lucya_logins;
    let pending = logins
        .get(&req.process_id)
        .filter(|p| p.member_id == auth.member_id && p.expires_at > state.clock.now())
        .ok_or_else(|| {
            AppError::from(SyncError::with_code(
                "AUTH_ATTEMPT_EXPIRED",
                "This Lucya sign-in expired; start again from the identifier and password",
            ))
        })?;
    match lucya::submit_code(&pending.session, &req.code).await {
        Ok(CodeOutcome::Contracts(contracts)) => {
            logins.remove(&req.process_id);
            import(&state, auth.member_id, &contracts).await?;
            Ok(AxumJson(RefreshResponse::contracts(contracts.len())))
        }
        Ok(CodeOutcome::Refused(session)) => {
            // The page came back, maybe with a fresh token: the same attempt takes another try,
            // within its original expiry.
            logins.put(
                req.process_id.clone(),
                PendingMfa {
                    session,
                    member_id: auth.member_id,
                    expires_at: pending.expires_at,
                },
            );
            Err(AppError::from(SyncError::with_code(
                "INVALID_OTP",
                "Lucya refused that code; type the one your authenticator app shows now",
            )))
        }
        Err(error) => {
            logins.remove(&req.process_id);
            Err(refused(error))
        }
    }
}

/// A contract as it is about to be written.
struct Imported {
    external_id: String,
    name: String,
    account_type: AccountType,
    value_eur: Decimal,
    holdings: Vec<HoldingDraft>,
}

/// The envelope the page's wording names. An unknown one stops the whole import rather than being
/// filed under a guess.
fn account_type(kind: &str) -> Option<AccountType> {
    let kind = kind.to_lowercase();
    if kind.contains("assurance vie") || kind.contains("assurance-vie") {
        return Some(AccountType::AssuranceVie);
    }
    let retirement = kind.contains("épargne retraite")
        || kind
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word == "per" || word == "perin");
    retirement.then_some(AccountType::Per)
}

fn prepare(contract: &Contract, synced_at: DateTime<Utc>) -> AppResult<Imported> {
    let account_type = account_type(&contract.kind).ok_or_else(|| {
        tracing::warn!("Lucya listed a contract of an unknown type");
        SyncError::with_code("UPSTREAM_FORMAT_CHANGED", "Unknown Lucya contract type")
    })?;
    Ok(Imported {
        external_id: format!("{EXTERNAL_ID_PREFIX}{}", contract.id),
        name: contract.name.chars().take(ACCOUNT_NAME_MAX).collect(),
        account_type,
        value_eur: contract.value_eur,
        holdings: contract
            .supports
            .iter()
            .map(|support| to_holding(support, synced_at))
            .collect(),
    })
}

/// One support as a holding line. The euro fund reads as monetary and, the page printing no units
/// for it, as 1-EUR units of its value, as CORUM Life writes it; a unit-account fund keeps the
/// account's tier, takes its ISIN as ticker when the code is one, and keeps the page's own cost
/// basis per unit.
fn to_holding(support: &Support, synced_at: DateTime<Utc>) -> HoldingDraft {
    let isin = normalize_isin(support.code.as_deref());
    let ticker = isin.clone().unwrap_or_else(|| {
        let code = support.code.as_deref().unwrap_or(&support.name);
        format!("{TICKER_PREFIX}{}", code.trim().to_uppercase())
    });
    let (quantity, current_price) = if support.euro_fund {
        (support.amount_eur, Some(Decimal::ONE))
    } else {
        (support.units.unwrap_or_default(), support.nav_eur)
    };
    HoldingDraft {
        ticker,
        name: Some(support.name.chars().take(HOLDING_NAME_MAX).collect()),
        quantity,
        average_buy_in: support.average_buy_in_eur,
        current_price,
        quote_currency: Some("EUR".to_owned()),
        provider_value_eur: Some(support.amount_eur),
        provider_price_date: support.quoted_on,
        provider_pnl_eur: None,
        last_synced_at: Some(synced_at),
        provider_wealth_tier: support.euro_fund.then_some(WealthTier::Monetary),
        isin,
    }
}

/// Writes the contracts in one transaction. Signing in is a deliberate act, so a listed contract
/// the member had deleted comes back; an imported one the page no longer lists closes at zero.
async fn import(state: &AppState, member_id: i64, contracts: &[Contract]) -> AppResult<()> {
    let synced_at = state.clock.now();
    let contracts = contracts
        .iter()
        .map(|contract| prepare(contract, synced_at))
        .collect::<AppResult<Vec<_>>>()?;
    let listed: HashSet<&str> = contracts.iter().map(|c| c.external_id.as_str()).collect();

    let mut tx = state.db.begin().await?;
    // Two refreshes of one member never interleave, so a contract is created once.
    members::lock_or_throw(&mut tx, member_id).await?;
    accounts::restore_soft_deleted_by_provider_excluding(
        &mut tx.as_handle(),
        member_id,
        PROVIDER,
        |id| !id.is_some_and(|id| listed.contains(id)),
    )
    .await?;
    let imported = accounts::find_all_by_member_and_provider_for_update(
        &mut tx.as_handle(),
        member_id,
        PROVIDER,
    )
    .await?;
    for contract in &contracts {
        let data = PortfolioAccount {
            external_id: &contract.external_id,
            name: &contract.name,
            account_type: contract.account_type,
            provider: PROVIDER,
            color: ACCOUNT_COLOR,
            balance_eur: contract.value_eur,
            cash_balance: None,
            // The page reports no cost basis: the value stands in, so no gain is invented.
            invested_eur: contract.value_eur,
        };
        portfolio::write(
            state,
            &mut tx.as_handle(),
            member_id,
            &data,
            &contract.holdings,
            synced_at,
        )
        .await?;
    }
    for mut account in imported {
        let gone = account
            .external_account_id
            .as_deref()
            .is_some_and(|id| id.starts_with(EXTERNAL_ID_PREFIX) && !listed.contains(id));
        if !gone || account.current_balance.is_zero() {
            continue;
        }
        tracing::info!(
            "Lucya no longer lists an imported contract, closing it at zero (member={member_id}; account={})",
            account.id
        );
        account.current_balance = Decimal::ZERO;
        account.last_synced_at = Some(synced_at);
        let saved = accounts::update(&mut tx.as_handle(), &account, synced_at).await?;
        portfolio::replace_holdings(
            state,
            &mut tx.as_handle(),
            saved.id,
            &[],
            Decimal::ZERO,
            Decimal::ZERO,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn only_a_known_wording_names_an_envelope() {
        for (kind, expected) in [
            ("Assurance vie", Some(AccountType::AssuranceVie)),
            ("ASSURANCE-VIE", Some(AccountType::AssuranceVie)),
            ("PER", Some(AccountType::Per)),
            ("PER individuel", Some(AccountType::Per)),
            ("Plan d'Épargne Retraite", Some(AccountType::Per)),
            ("Contrat de capitalisation", None),
            ("Persistant", None),
        ] {
            assert_eq!(account_type(kind), expected, "{kind}");
        }
    }

    #[test]
    fn a_support_becomes_a_holding_line() {
        let synced_at = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        // The euro fund: monetary, in 1-EUR units of its value, its internal code as ticker.
        let euro = to_holding(
            &Support {
                name: "LUCYA CNP EUROS B MAR26".into(),
                code: Some("FG_CNP_350".into()),
                amount_eur: Decimal::new(5_923_397, 2),
                units: None,
                nav_eur: None,
                quoted_on: NaiveDate::from_ymd_opt(2026, 12, 18),
                average_buy_in_eur: None,
                euro_fund: true,
            },
            synced_at,
        );
        assert_eq!(euro.ticker, "LUCYA-FG_CNP_350");
        assert_eq!(euro.quantity, Decimal::new(5_923_397, 2));
        assert_eq!(euro.current_price, Some(Decimal::ONE));
        assert_eq!(euro.provider_value_eur, Some(Decimal::new(5_923_397, 2)));
        assert_eq!(euro.provider_wealth_tier, Some(WealthTier::Monetary));
        assert_eq!(euro.isin, None);

        // A unit-account fund: its ISIN as ticker and isin, the account's tier, the page's own
        // cost basis per unit.
        let fund = to_holding(
            &Support {
                name: "UBS Core MSCI World ETF USD acc".into(),
                code: Some("IE00BD4TXV59".into()),
                amount_eur: Decimal::new(9_504_160, 2),
                units: Some(Decimal::new(24_463_734, 4)),
                nav_eur: Some(Decimal::new(3_885, 2)),
                quoted_on: NaiveDate::from_ymd_opt(2026, 12, 16),
                average_buy_in_eur: Some(Decimal::new(3_796, 2)),
                euro_fund: false,
            },
            synced_at,
        );
        assert_eq!(fund.ticker, "IE00BD4TXV59");
        assert_eq!(fund.isin.as_deref(), Some("IE00BD4TXV59"));
        assert_eq!(fund.quantity, Decimal::new(24_463_734, 4));
        assert_eq!(fund.current_price, Some(Decimal::new(3_885, 2)));
        assert_eq!(fund.average_buy_in, Some(Decimal::new(3_796, 2)));
        assert_eq!(fund.provider_wealth_tier, None);
        assert_eq!(fund.provider_value_eur, Some(Decimal::new(9_504_160, 2)));
    }
}
