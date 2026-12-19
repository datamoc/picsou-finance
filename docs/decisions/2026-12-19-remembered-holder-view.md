# ADR: The holder view is remembered across pages and restarts

> Date: 2026-12-19
> Status: ✅ Active

## Context

A couple tracks their accounts in one profile and reads them as one person, the other, or both.
[UI filters live in component state](2026-04-05-component-local-state-for-ui-filters.md), so the
holder filter was lost on leaving the Accounts page and never reached the home page.

## Decision

The picked holder lives in the persisted profile store. This is an exception for this pick only:
the other filters stay in component state.

## Alternatives considered

- **Component state per page**: rejected. The pick would differ from page to page.
- **State lifted to a shared layout**: rejected. It is lost on restart.

## Reasoning

Whose accounts one is reading is a view of the whole app, not of one chart.

## Trade-offs accepted

- A remembered pick hides accounts. The buttons show on every page it narrows; the other pages
  ignore it.
- A pick no account names any more is ignored.

## Consequences

The pick is cleared at logout and on a profile switch. A page that starts honouring it must show
`HolderViewSelector`.
