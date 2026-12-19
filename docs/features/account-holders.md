# Feature: Account holders

> Last updated: 2026-12-19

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
the holders.

### Holder view

Once the accounts are not all in the same name, the home and Accounts pages show one button per
holder and one for everyone. The pick is shared by both pages, remembered in the profile store and
cleared at logout or on a profile switch. A holder's view counts their accounts and the joint ones
**in full**; everyone's view counts each account once.

`GET /api/dashboard?holderId=` narrows the totals, curve and lists (`holders::retain_held`). Goals
keep every account: they belong to the household. Analysis, budget and the other pages ignore the
pick. A loan follows its own holders, so name the same ones on a property and its loan. Ownership
shares still weigh by the profile's share, not the holder's.

## Technical choices

| Choice | Why | Rejected alternative |
|---|---|---|
| Own table | A label must weigh and grant nothing | `account_ownership` |
| Owner when no row | No backfill; only the other names need entering | Nameless accounts |
| Remembered pick, buttons always shown | One view across the home and Accounts pages; a pick nothing names any more is ignored | Component state per page |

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
- ADR: [The holder view is remembered](../decisions/2026-12-19-remembered-holder-view.md)
