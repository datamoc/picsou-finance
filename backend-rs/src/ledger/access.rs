//! AccountAccessResolver and AccountOwnershipRepository: which accounts a member may see, and
//! for how much of them. Reading is broader than writing (co-owners, holders and the family the
//! owner shares with read, owners write), and shares weight reads only: stored balances and
//! snapshots are always at 100%.

use std::collections::{HashMap, HashSet};

use crate::db::DbHandle;
use rust_decimal::Decimal;

use super::accounts;
use super::decimal::{HALF_UP, divide};
use super::model::{Account, AccountOwnership};
use crate::db::DbExec;
use crate::error::{AppError, AppResult};
use crate::family::sharing::SHARED_ACCOUNT;

const FULL_SHARE: Decimal = Decimal::ONE_HUNDRED;

pub async fn ownerships_of_account<'e>(
    db: impl DbExec<'e>,
    account_id: i64,
) -> sqlx::Result<Vec<AccountOwnership>> {
    crate::db::query_as(
        "SELECT id, account_id, member_id, share_percent FROM account_ownership WHERE account_id = $1 ORDER BY id",
    )
    .bind(account_id)
    .fetch_all(db)
    .await
}

pub async fn ownerships_of_accounts<'e>(
    db: impl DbExec<'e>,
    account_ids: &[i64],
) -> sqlx::Result<Vec<AccountOwnership>> {
    crate::db::query_as(
        "SELECT id, account_id, member_id, share_percent FROM account_ownership WHERE account_id = ANY($1) \
         ORDER BY id",
    )
    .bind(account_ids)
    .fetch_all(db)
    .await
}

pub async fn ownerships_of_member<'e>(
    db: impl DbExec<'e>,
    member_id: i64,
) -> sqlx::Result<Vec<AccountOwnership>> {
    crate::db::query_as(
        "SELECT id, account_id, member_id, share_percent FROM account_ownership WHERE member_id = $1 ORDER BY id",
    )
    .bind(member_id)
    .fetch_all(db)
    .await
}

/// The accounts the member holds a share of through ownership rows (deleted ones included).
pub async fn co_owned_account_ids<'e>(
    db: impl DbExec<'e>,
    member_id: i64,
) -> sqlx::Result<Vec<i64>> {
    crate::db::query_scalar(
        "SELECT account_id FROM account_ownership WHERE member_id = $1 ORDER BY id",
    )
    .bind(member_id)
    .fetch_all(db)
    .await
}

pub async fn delete_ownerships_of_account<'e>(
    db: impl DbExec<'e>,
    account_id: i64,
) -> sqlx::Result<u64> {
    Ok(
        crate::db::query("DELETE FROM account_ownership WHERE account_id = $1")
            .bind(account_id)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// The other members' accounts the member reads without ownership rows: those in their name,
/// and those their owner shares with the family. An explicit split speaks for itself.
async fn granted_account_ids(
    conn: &mut DbHandle<'_>,
    member_id: i64,
) -> sqlx::Result<HashSet<i64>> {
    let ids: Vec<i64> = crate::db::query_scalar(&format!(
        "SELECT a.id FROM account a WHERE a.member_id <> $1 AND a.deleted_at IS NULL \
         AND NOT EXISTS (SELECT 1 FROM account_ownership o WHERE o.account_id = a.id) \
         AND (EXISTS (SELECT 1 FROM account_holder h WHERE h.account_id = a.id AND h.member_id = $1) \
           OR EXISTS (SELECT 1 FROM sharing_settings s WHERE s.member_id = a.member_id \
                      AND {SHARED_ACCOUNT}))"
    ))
    .bind(member_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(ids.into_iter().collect())
}

/// The member's own accounts to leave off their lists: in other names only, and not shared.
/// They stay theirs to open and change.
async fn set_aside_account_ids(
    conn: &mut DbHandle<'_>,
    member_id: i64,
) -> sqlx::Result<HashSet<i64>> {
    let ids: Vec<i64> = crate::db::query_scalar(&format!(
        "SELECT a.id FROM account a WHERE a.member_id = $1 \
         AND EXISTS (SELECT 1 FROM account_holder h WHERE h.account_id = a.id) \
         AND NOT EXISTS (SELECT 1 FROM account_holder h WHERE h.account_id = a.id AND h.member_id = $1) \
         AND NOT EXISTS (SELECT 1 FROM sharing_settings s WHERE s.member_id = a.member_id \
                         AND {SHARED_ACCOUNT})"
    ))
    .bind(member_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(ids.into_iter().collect())
}

/// What the member's lists and totals are made of: [`readable_rows`], with a bank account that
/// two members each connected counted once.
pub async fn readable_accounts(
    conn: &mut DbHandle<'_>,
    member_id: i64,
) -> sqlx::Result<Vec<Account>> {
    let mut accounts = readable_rows(conn, member_id).await?;
    drop_other_members_copies(&mut accounts);
    Ok(accounts)
}

/// Drops the later rows of a bank account another member's login also imported. Only an
/// identifier the bank issues tells: the IBAN, or BoursoBank's account id. Other connectors'
/// ids may repeat from one login to the next.
pub(crate) fn drop_other_members_copies(accounts: &mut Vec<Account>) {
    let mut first_owner: HashMap<String, i64> = HashMap::new();
    accounts.retain(|a| {
        let bourso_id = a
            .external_account_id
            .as_ref()
            .filter(|_| a.provider.as_deref() == Some("BoursoBank"))
            .map(|id| format!("bourso:{id}"));
        let iban = a
            .iban
            .as_ref()
            .filter(|iban| !iban.is_empty())
            .map(|iban| format!("iban:{iban}:{:?}:{}", a.account_type, a.currency));
        let keys: Vec<String> = bourso_id.into_iter().chain(iban).collect();
        let copy = keys.iter().any(|key| {
            first_owner
                .get(key)
                .is_some_and(|owner| *owner != a.member_id)
        });
        if !copy {
            for key in keys {
                first_owner.entry(key).or_insert(a.member_id);
            }
        }
        !copy
    });
}

/// The rows the member reads, in creation order: their own accounts that are in their name or
/// shared, and the others they hold a share of or are granted.
pub async fn readable_rows(conn: &mut DbHandle<'_>, member_id: i64) -> sqlx::Result<Vec<Account>> {
    let mut result = accounts::find_all_by_member(&mut *conn, member_id).await?;
    let co_owned = co_owned_account_ids(&mut *conn, member_id).await?;
    let set_aside = set_aside_account_ids(&mut *conn, member_id).await?;
    result.retain(|a| !set_aside.contains(&a.id) || co_owned.contains(&a.id));
    let owned_ids: HashSet<i64> = result.iter().map(|a| a.id).collect();
    let mut extra = granted_account_ids(&mut *conn, member_id).await?;
    extra.extend(co_owned);
    let extra: Vec<i64> = extra
        .into_iter()
        .filter(|id| !owned_ids.contains(id) && !set_aside.contains(id))
        .collect();
    if extra.is_empty() {
        return Ok(result);
    }
    result.extend(accounts::find_by_ids(&mut *conn, &extra).await?);
    result.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    Ok(result)
}

pub async fn readable_account_ids(
    conn: &mut DbHandle<'_>,
    member_id: i64,
) -> sqlx::Result<Vec<i64>> {
    Ok(readable_accounts(conn, member_id)
        .await?
        .into_iter()
        .map(|a| a.id)
        .collect())
}

/// The member's percentage of the account, in [0, 100]. Without ownership rows, the owner and
/// whoever is granted the account count all of it; an explicit split that omits the member
/// means none.
pub async fn share_for(
    conn: &mut DbHandle<'_>,
    account: &Account,
    member_id: i64,
) -> sqlx::Result<Decimal> {
    let shares = shares_for(conn, std::slice::from_ref(account), member_id).await?;
    Ok(shares.get(&account.id).copied().unwrap_or_default())
}

/// share_for over a set of accounts; keyed by account id.
pub async fn shares_for(
    conn: &mut DbHandle<'_>,
    accounts: &[Account],
    member_id: i64,
) -> sqlx::Result<HashMap<i64, Decimal>> {
    let granted = if accounts.iter().any(|a| a.member_id != member_id) {
        granted_account_ids(conn, member_id).await?
    } else {
        HashSet::new()
    };
    let rows = ownership_rows(&mut *conn, accounts).await?;
    Ok(accounts
        .iter()
        .map(|a| {
            let rows = rows.get(&a.id).map(Vec::as_slice).unwrap_or_default();
            let whole = a.member_id == member_id || granted.contains(&a.id);
            (a.id, share_from(rows, whole, member_id))
        })
        .collect())
}

/// A family view weights each account for its own owner, even across a mixed batch.
pub(crate) async fn owner_shares<'e>(
    db: impl DbExec<'e>,
    accounts: &[Account],
) -> sqlx::Result<HashMap<i64, Decimal>> {
    let rows = ownership_rows(db, accounts).await?;
    Ok(accounts
        .iter()
        .map(|a| {
            let rows = rows.get(&a.id).map(Vec::as_slice).unwrap_or_default();
            (a.id, share_from(rows, true, a.member_id))
        })
        .collect())
}

/// The ownership rows of a set of accounts, in one query; keyed by account id.
async fn ownership_rows<'e>(
    db: impl DbExec<'e>,
    accounts: &[Account],
) -> sqlx::Result<HashMap<i64, Vec<AccountOwnership>>> {
    let mut by_account: HashMap<i64, Vec<AccountOwnership>> = HashMap::new();
    if accounts.is_empty() {
        return Ok(by_account);
    }
    let ids: Vec<i64> = accounts.iter().map(|a| a.id).collect();
    for row in ownerships_of_accounts(db, &ids).await? {
        by_account.entry(row.account_id).or_default().push(row);
    }
    Ok(by_account)
}

/// `whole` is whether the member counts an account that has no ownership rows.
fn share_from(rows: &[AccountOwnership], whole: bool, member_id: i64) -> Decimal {
    if rows.is_empty() {
        return if whole { FULL_SHARE } else { Decimal::ZERO };
    }
    rows.iter()
        .find(|r| r.member_id == member_id)
        .map_or(Decimal::ZERO, |r| r.share_percent)
}

/// Applies a share to an amount, rounding as every aggregate must (8 places, half up).
pub fn weigh(amount: Decimal, share_percent: Decimal) -> Decimal {
    if amount.is_zero() || share_percent.is_zero() {
        return Decimal::ZERO;
    }
    if share_percent == FULL_SHARE {
        return amount;
    }
    divide(amount * share_percent, FULL_SHARE, 8, HALF_UP)
}

/// Read guard: owner, co-owner or granted reader, else the 404 (never a 403 that would reveal the id exists).
pub async fn require_readable(
    conn: &mut DbHandle<'_>,
    account_id: i64,
    member_id: i64,
) -> AppResult<Account> {
    let account = accounts::find_by_id(&mut *conn, account_id)
        .await?
        .ok_or_else(accounts::account_not_found)?;
    if account.member_id == member_id
        || share_for(&mut *conn, &account, member_id).await? > Decimal::ZERO
    {
        return Ok(account);
    }
    Err(accounts::account_not_found())
}

/// Write guard: the administrative owner only; any other reader gets the 403.
pub async fn require_owner(
    conn: &mut DbHandle<'_>,
    account_id: i64,
    member_id: i64,
) -> AppResult<Account> {
    let account = accounts::find_by_id(&mut *conn, account_id)
        .await?
        .ok_or_else(accounts::account_not_found)?;
    if account.member_id == member_id {
        return Ok(account);
    }
    if share_for(&mut *conn, &account, member_id).await? > Decimal::ZERO {
        return Err(AppError::Forbidden(
            "Only the owning member can modify this account".to_owned(),
        ));
    }
    Err(accounts::account_not_found())
}

pub async fn is_readable(
    conn: &mut DbHandle<'_>,
    account_id: i64,
    member_id: i64,
) -> sqlx::Result<bool> {
    let Some(account) = accounts::find_by_id(&mut *conn, account_id).await? else {
        return Ok(false);
    };
    Ok(account.member_id == member_id
        || share_for(&mut *conn, &account, member_id).await? > Decimal::ZERO)
}
