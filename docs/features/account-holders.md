# Feature: Account holders

> Last updated: 2026-12-13

## Context

A household can hold everything in common and still have accounts in one partner's name, the
other's, or both. Picsou only knew which member administers an account.

## How it works

`account_holder` maps an account to the members it is in the name of. It is a label:

- No row means the administering member, so nothing needs backfilling.
- It grants no access: `ledger/access.rs` never reads it.
- It weighs no total. Dividing wealth is [ownership shares](account-ownership-shares.md).

`PUT /api/accounts/{id}/holders` (`{"memberIds": []}`) replaces the list; only the owner may call
it, and only an administrator may add a new name. Every account response carries `holders`.

The account page has the picker (administrators, two members or more). The accounts list names
the holders and offers a filter once the accounts are not all in the same name. The filter is
local to the page and forgotten on leaving it.

## Technical choices

| Choice | Why | Rejected alternative |
|---|---|---|
| Own table | A label must weigh and grant nothing | `account_ownership` |
| Owner when no row | No backfill; only the other names need entering | Nameless accounts |
| Filter in component state | A remembered filter would hide accounts | A persisted store |

## Gotchas / Pitfalls

- The server answers `holders: [owner]` when the list is cleared, so the picker refuses to save
  an empty one.
- A filtered list cannot be reordered: saving it would drop the hidden accounts from the order.
- The member export carries the holders of the member's own accounts only.

## Key files

- `backend-rs/src/accounts/holders.rs`
- `frontend/src/components/shared/HoldersEditor.tsx`
- `frontend/src/pages/accounts/AccountsPage.tsx`

## Tests

- `backend-rs/tests/integration/accounts/holders.rs`
- `frontend/src/pages/accounts/AccountsPage.test.tsx`

## Links

- ADR: [Account holders are a label](../decisions/2026-12-13-account-holders-label.md)
