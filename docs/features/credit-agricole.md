# Crédit Agricole (Picsou Desktop)

> Status: **backend, Desktop shell and screen written**; nothing here has run against the real bank.
> Last updated: 2026-12-18. Design record: [ADR](../decisions/2026-12-18-desktop-only-connectors.md).

## Context

The member wants their Crédit Agricole accounts (the Paris Île-de-France regional bank first) in Picsou without
retyping anything. The bank has no public API, so Picsou reads the member's own signed-in session, as it does for
BNP Paribas on Desktop. The connector exists **only in Picsou Desktop**: there is no Docker image, Compose service
or Helm entry (see the ADR).

## How it works

1. The member clicks **Sign in** in Picsou. The Desktop shell opens a window on the bank's own page. The member
   types the identifier, clicks the keypad and approves in the Sécuripass app **in that window**; Picsou never
   sees any of it.
2. The shell reads the accounts with the window's own session and hands Picsou the cookie jar once. Picsou stores
   it encrypted in `sidecar_session` (bank `CREDIT_AGRICOLE`) and queues the first sync.
3. A sync (on demand and daily) asks the shell for `/accounts` with the stored session, as for BNP, and writes
   the balances. A sync that finds the session dead reports `SESSION_EXPIRED`: only a new sign-in renews it.

### What is imported

First version, balance only:

- the current account (product code `00001`, "Compte de Dépôt") as a current account, which may be overdrawn;
- the PER (`03037`, "PERI CTO Gestion Libre") as a PER, never negative.

- the PER's cash account (`03039`, "DAV dédié PER") as a current account. Whether its balance is already inside
  the PER's total is not known yet: compare the two on the real account before trusting the total.

Everything else the bank lists is returned as "not imported", by id and family code, and never guessed: savings,
life insurance, loans and cards. An unknown product kind fails the sync (`UPSTREAM_FORMAT_CHANGED`) and keeps
what was imported. Operations and the PER's positions are not read yet.

### Import rules

- An account is matched by its external id `ca_<product code>-<account number>`. A soft-deleted account is not
  recreated. IBAN adoption of an Enable Banking link is not done (the shell does not read the IBAN yet).
- An incomplete snapshot (`snapshotComplete: false`), an empty one, a duplicate id or a non-euro account fails the
  whole sync and changes nothing.
- On a complete snapshot, an imported account (`ca_` id) that the bank no longer lists is closed at zero, not
  soft-deleted; a manual account, an account already at zero and a product listed as unsupported are left alone,
  and so is everything when the unsupported list hit its 100-entry cap.

### The Desktop shell

`desktop/src-tauri/src/webview_bank/ca.rs` (window, probe, cookies, replay) and `ca_parsers.rs` (reading the
bank's answers) serve `/credit-agricole/*` on the loopback bridge and give the backend `CREDIT_AGRICOLE_AUTH_URL`.

- The window opens `espace-client.credit-agricole.fr/ca-paris/particulier`. Its main frame may only be on
  `credit-agricole.fr`; the fraud-profiling CloudFront frame of the login page is a sub-frame, allowed by the scheme
  check and never as the main document.
- Signed in = the space's own pages (not the sign-in service, not an OAuth return) and `bff/api/security/user`
  answers. The shell then reads `synthesis/contract/data?code_grande_famille=COMPTES|PLACEMENTS` with same-origin
  `fetch`, keeps the bank's cookies (the bank's domain only) and closes the window.
- Later syncs replay the stored cookies from Rust. A refusal (401, 403, redirect) is `SESSION_EXPIRED`.
- An amount is read only when its writing is unambiguous (`1234.56`, `1 234,56`, `-12,5`); `1.234` or
  `1,234.56` fail the read (`UPSTREAM_FORMAT_CHANGED`). The recon kept no values, so the real writing of `solde`
  is not known: the first real sync will show it.

### The screen

`frontend/src/components/sync/CreditAgricolePanel.tsx` is the generic session panel with the window actions
only: there is no identifier or code field, and outside Picsou Desktop (no `webviewLoginSupported`) it offers
nothing to sign in with. It appears in Add account, on the Connections page and in the sync-all dialog.

### Key files

- `backend-rs/src/connectors/credit_agricole/` — routes `/api/credit-agricole/{webview/start,webview/status/{id},webview/cancel/{id},sync,status,session}` and the sync.
- `backend-rs/src/config.rs` — `DESKTOP_ONLY_SIDECARS`: the URL exists only when the shell sets `CREDIT_AGRICOLE_AUTH_URL`.
- `backend-rs/migrations/V173…`, `backend-rs/src/db/sqlite/migrations/V20…` — the bank and its error codes in the session table's CHECKs.
- `backend-rs/tests/integration/connectors/credit_agricole.rs` — the flow over HTTP with the shell stubbed.

## Verification boundary

What the owner-assisted recon of 2026-12-18 saw on one real account (structure only, no values were kept):

- **Observed**: the login is a JSON service on `client.ca-connect.credit-agricole.fr` (identifier, ten-key shuffled
  keypad, login post carrying a browser fingerprint, then a Sécuripass approval polled every five seconds, then an
  OAuth redirect to `espace-client.credit-agricole.fr`). The bank asked for Sécuripass in both fresh browsers.
  Balances come from `espace-client…/bff/api/synthesis/contract/data?code_grande_famille=COMPTES|PLACEMENTS`, which
  answers with `solde` and a valuation date. The current account's operations and the PER's positions come from
  other origins (`detail-dav`, `titr`, `api.ca-titres.fr`) in iframes of the page.
- **Not verified**: that the shell works on the real site at all (unit-tested on synthetic data only), the
  `security/user` probe's answer when signed in, the number format of `solde`, whether the bank accepts the
  stored cookies outside the window, a session's lifetime (tested for four minutes only),
  whether a remembered device skips Sécuripass, amounts' and dates' formats of operations, savings, life insurance
  and loans (the account holds none), and any regional bank other than Paris Île-de-France.

Do not describe this connector as working until the shell reads real balances from the real bank.

## Technical choices

| Choice | Why | Rejected alternative |
|--------|-----|----------------------|
| Sign-in in the member's own window | The page runs a keypad, a fraud-profiling frame and Sécuripass; Picsou never handles a credential | A Camoufox sidecar that clicks the keypad: it would not run on Desktop |
| Balances first, operations later | Only the balances are read from the page's own origin; the rest lives in iframes of other origins | Reading everything at once on a design not yet tested |
