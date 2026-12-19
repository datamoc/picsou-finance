# ADR: Account holders are a label, apart from ownership shares and sharing

> Date: 2026-12-13
> Status: ❌ Superseded by [Holders and sharing decide what a profile sees](2026-12-19-holders-grant-read.md)

## Context

Members want to record whose name each account is in, while the money is common property.

## Decision

A separate `account_holder` table, read for display and filtering only. No row means the
administering member.

## Alternatives considered

- **Reuse `account_ownership`**: rejected. Shares weigh every total and are limited to property,
  SCPI and loans; a holder must change no figure, on any account type.
- **Let a holder see the account**: not chosen. It widens cross-member reads; family sharing
  already covers looking at someone else's account.

## Reasoning

Whose name is on an account and whose money it is are different facts. Keeping the first out of
every total and access check means recording it can never move a figure or expose a row.

## Trade-offs accepted

- A holder who is not the owner does not see the account from their own profile.
- A non-administrator can only keep names already listed, as the roster is admin-only.

## Consequences

A third account-to-member relation exists next to the owner and the shares. Anything that
decides access or totals must not read it.
