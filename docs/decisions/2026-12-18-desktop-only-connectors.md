# ADR: A connector may exist only in Picsou Desktop

> Date: 2026-12-18
> Status: ✅ Active

## Context

Every bank connector so far has a row in `backend-rs/src/sidecars.tsv`, and that row implies a Docker
image, a Compose service and a Helm entry: the workflow, Compose and chart tests read the same file.
Picsou Desktop does not run the Camoufox sidecars. The browser-protected banks (BNP Paribas, Amex,
Revolut) sign in through a native WebView window instead, and the shell answers on the sidecar's URL
(`desktop/src-tauri/src/webview_bank/`).

Crédit Agricole's login is a single-page app with a keypad, a Sécuripass approval and a fraud-profiling
frame, and its data is spread over several micro-frontends on other origins. The first version reads it
through the Desktop WebView only. A Docker image for it would be code nobody runs and nobody can verify.

## Decision

A connector can be **Desktop-only**. It is listed in `config::DESKTOP_ONLY_SIDECARS` (service name and URL
variable), not in `sidecars.tsv`:

- it has no default URL: `Config::sidecar_url` answers `None` unless the Desktop shell sets the variable;
- it has no Docker image, Compose service or Helm entry, so none of their checks apply;
- the connector reports itself as unavailable when `sidecar_url` is `None`, as for any other sidecar
  that is not configured.

A Docker or Helm sidecar can be added later for the same bank by moving its row into `sidecars.tsv`.

## Alternatives considered

### A fifth column in `sidecars.tsv` marking Desktop-only rows

- **Pros**: one inventory.
- **Cons**: every reader of the file (Compose, Helm sync script, three test suites) learns a new
  column; a rule change across CI for one bank.

### Ship a Docker sidecar with the WebView connector

- **Pros**: the bank is available everywhere on day one.
- **Cons**: a second implementation of the same reads that has no user in this fork and cannot be
  verified here.

## Reasoning

Desktop is the supported way to run this fork. A short list in `config.rs` expresses the exception
without touching the inventory that Docker and Helm rely on.

## Trade-offs accepted

- The Desktop-only list is a second place where a bank's service name is declared.
- Docker and Helm users do not get such a bank until someone adds a sidecar for it.

## Consequences

- `backend-rs/src/config.rs`: `DESKTOP_ONLY_SIDECARS`, merged into `Config::sidecars` when its variable is
  set; a unit test pins the behaviour.
- Details for the first such connector: [credit-agricole.md](../features/credit-agricole.md).

## Update 2026-12-20: upstream added a Crédit Agricole sidecar

The original project now ships `services/credit-agricole-auth` with its row in `sidecars.tsv`. It speaks another
protocol than the Desktop window, so `Config` still gives a Desktop-only name no default URL. The row, image and
Compose entry are kept as merged; the connector here does not call them.
