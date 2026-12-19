//! Whose name an account is in. A holder reads the account and, without ownership rows, counts
//! it in full (`ledger::access`); only the owner writes it. Splitting a total is
//! `account_ownership`.

use std::collections::{HashMap, HashSet};

use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::dto::AccountResponse;
use super::service;
use super::validation::{Check, ValidJson, ValidateAt};
use crate::AppState;
use crate::auth::{Auth, Role};
use crate::db::{self, AsDbHandle, DbFromRow, DbHandle};
use crate::error::{AppError, AppResult};
use crate::http::json::Path;
use crate::ledger::model::Account;
use crate::ledger::{access, members};

#[derive(Debug, Clone, PartialEq, Serialize, DbFromRow)]
#[serde(rename_all = "camelCase")]
pub struct AccountHolder {
    #[serde(skip)]
    pub account_id: i64,
    pub member_id: i64,
    pub display_name: String,
    pub avatar_color: String,
}

/// The holders of each account, in one query; an account nobody was named on is its owner's.
pub async fn of_accounts(
    conn: &mut DbHandle<'_>,
    account_ids: &[i64],
) -> sqlx::Result<HashMap<i64, Vec<AccountHolder>>> {
    let rows: Vec<AccountHolder> = db::query_as(
        "SELECT a.id AS account_id, m.id AS member_id, m.display_name, m.avatar_color \
         FROM account a \
         LEFT JOIN account_holder h ON h.account_id = a.id \
         JOIN family_member m ON m.id = COALESCE(h.member_id, a.member_id) \
         WHERE a.id = ANY($1) ORDER BY h.id",
    )
    .bind(account_ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut out: HashMap<i64, Vec<AccountHolder>> = HashMap::new();
    for row in rows {
        out.entry(row.account_id).or_default().push(row);
    }
    Ok(out)
}

/// Narrows `accounts` to those in `holder`'s name. It only removes, so it grants nothing.
pub async fn retain_held(
    conn: &mut DbHandle<'_>,
    accounts: &mut Vec<Account>,
    holder: i64,
) -> sqlx::Result<()> {
    let ids: Vec<i64> = accounts.iter().map(|a| a.id).collect();
    let holders = of_accounts(conn, &ids).await?;
    accounts.retain(|a| {
        holders
            .get(&a.id)
            .is_some_and(|names| names.iter().any(|h| h.member_id == holder))
    });
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldersRequest {
    member_ids: Option<Vec<i64>>,
}

impl ValidateAt for HoldersRequest {
    fn validate_at(&self, check: &mut Check<'_>) {
        check.errors.not_null("memberIds", self.member_ids.as_ref());
    }
}

/// `PUT /api/accounts/{id}/holders`: replaces the list; an empty one gives it back to the owner.
pub async fn replace_holders(
    State(state): State<AppState>,
    auth: Auth,
    Path(id): Path<i64>,
    ValidJson(req): ValidJson<HoldersRequest>,
) -> AppResult<axum::Json<AccountResponse>> {
    let now = state.clock.now();
    let member_ids = req.member_ids.unwrap_or_default();
    let mut tx = state.db.begin().await?;
    let account = access::require_owner(&mut tx.as_handle(), id, auth.member_id).await?;
    let mut seen = HashSet::new();
    if !member_ids.iter().all(|member_id| seen.insert(*member_id)) {
        return Err(AppError::Status {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            detail: "A member appears twice among the holders".to_owned(),
        });
    }
    // As for ownership shares: the roster is the administrator's, so a member cannot probe it.
    if auth.role() != Some(Role::Admin) {
        let current = of_accounts(&mut tx.as_handle(), &[id]).await?;
        let known = current.get(&id);
        let allowed = |member_id: &i64| {
            *member_id == account.member_id
                || known.is_some_and(|holders| holders.iter().any(|h| h.member_id == *member_id))
        };
        if !member_ids.iter().all(allowed) {
            return Err(AppError::Forbidden(
                "Only an administrator can add a new holder".to_owned(),
            ));
        }
    }
    db::query("DELETE FROM account_holder WHERE account_id = $1")
        .bind(id)
        .execute(&mut tx)
        .await?;
    for member_id in member_ids {
        members::find_by_id(&mut tx.as_handle(), member_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Family member not found".to_owned()))?;
        db::query(
            "INSERT INTO account_holder (account_id, member_id, created_at) VALUES ($1, $2, $3)",
        )
        .bind(id)
        .bind(member_id)
        .bind(now)
        .execute(&mut tx)
        .await?;
    }
    tx.commit().await?;
    let mut conn = state.db.pool_handle();
    let account = super::scale::fixed(account);
    Ok(axum::Json(
        service::viewer_response(&state, &mut conn, &account, auth.member_id).await?,
    ))
}
