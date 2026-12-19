# Feature: Account holders

> Last updated: 2026-12-19

## Context

A household can hold everything in common and still have accounts in one partner's name, the
other's, or both. Picsou only knew which member administers an account.

## How it works

`account_holder` maps an account to the members it is in the name of. No row means the
administering member, so nothing needs backfilling.

### What a profile sees

`ledger/access.rs` is the only place that decides it. Without ownership rows, a member lists and
counts **in full**:

- the accounts in their name, whoever administers them;
- the accounts their owner shares with the family: all of them except hidden ones, or the ticked
  ones (the same predicate as the Family page, `sharing::SHARED_ACCOUNT`).

An account a member administers but that is only in other names leaves their lists and totals
unless they share it. They can still open and change it. Only the owner writes an account. With
[ownership shares](account-ownership-shares.md), the shares decide both access and weight.

A bank account that two members each connected exists as two rows, one per login. Lists and totals
keep the oldest one the profile reads, with its holders. Rows match on the IBAN with type and
currency, or on BoursoBank's account id; each row stays openable by id and keeps syncing.

Each member's sharing covers the accounts they administer: an account synced from another profile
follows that profile's setting.

The per-account history, transactions and holdings pages stay the owner's, as for a co-owner. The
budget and the sync paths read the owner's accounts only.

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
shares still weigh by the profile's share, not the holder's. The pick only narrows what the profile
already sees.

## Technical choices

| Choice | Why | Rejected alternative |
|---|---|---|
| Own table | A name counts in full; a share splits | `account_ownership` |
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

- ADR: [Holders and sharing decide what a profile sees](../decisions/2026-12-19-holders-grant-read.md)
- ADR (superseded): [Account holders are a label](../decisions/2026-12-13-account-holders-label.md)
- ADR: [The holder view is remembered](../decisions/2026-12-19-remembered-holder-view.md)
