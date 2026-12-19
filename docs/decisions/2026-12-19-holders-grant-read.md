# ADR: Holders and family sharing decide what a profile sees

> Date: 2026-12-19
> Status: ✅ Active

## Context

A couple names holders and turns family sharing on, then switches to the partner's profile and
finds it empty: names granted nothing, and sharing only fed the Family page.
Supersedes [Account holders are a label](2026-12-13-account-holders-label.md).

## Decision

A member reads, and counts in full, the accounts in their name and the accounts their owner shares
with the family. The owner's lists leave out an account that is only in other names and not shared.
Writing stays the owner's. Ownership rows, when present, still decide both access and weight.

## Alternatives considered

- **Keep names as labels and use the holder view from one profile**: rejected. The profile
  switcher is where a person's accounts are looked for.
- **Ownership shares for each partner**: rejected. They split a joint account instead of counting
  it in full, and are limited to some account types.

## Reasoning

One rule in `ledger/access.rs` carries lists, totals and analysis, so they cannot disagree.

## Trade-offs accepted

- Family sharing now opens accounts to any member on their own pages, including members with their
  own login, not only on the Family page.
- A joint account counts in full for each holder, so two profiles do not add up to the household.
- Per-account history, transactions and holdings remain the owner's.
