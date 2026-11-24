# Feature: Desktop app (Linux and Windows shell)

> Last updated: 2026-11-24 (Windows port, wizard without the Security step, no connector sidecar yet, smaller PostgreSQL)

## Context

Issue #235: Picsou for people who never open a terminal. This first slice of #587 is the Tauri
shell on Linux: it starts PostgreSQL and the backend locally and shows the app in a window.
The tray, launch at login and "close keeps running" come in the next slice. The choices are in
the [ADR](../decisions/2026-11-15-desktop-app-tauri.md).

## How it works

1. The window opens on `desktop/ui/index.html` ("Starting Picsou").
2. A thread runs `supervisor::start`:
   - creates the app-data folder (`~/.local/share/com.picsou.desktop`) and `secrets/`, both 0700;
   - generates `secrets/postgres_password` (0600) once;
   - first start only: `initdb` into `postgres.init/`, `CREATE DATABASE picsou` in single-user
     mode, then renames it to `postgres/`, so an interrupted first start is redone, never reused;
   - starts `postgres` on `127.0.0.1` and a free port, no Unix socket;
   - starts `java -jar app.jar` with `SERVER_ADDRESS=127.0.0.1`, the port of the last start when
     still free (`desktop-port`, so the window keeps its origin and local storage), plain-HTTP
     cookies, `PICSOU_SECRETS_DIR`, and the startup sync off (#585 catches up instead);
   - waits for PostgreSQL's "ready to accept connections" (an open port is not enough during
     crash recovery), then for `/actuator/health/readiness`, then the window navigates to the backend.
3. Quitting stops the backend (SIGTERM), then PostgreSQL with a fast shutdown (SIGINT). On Linux,
   both children also die with the app if it crashes or is killed (`PR_SET_PDEATHSIG`).

### Key files

- `desktop/src-tauri/src/supervisor.rs` — processes, ports, secrets, first start
- `desktop/src-tauri/src/main.rs` — the window and the startup thread
- `desktop/scripts/fetch_runtime.py` — builds `desktop/runtime` from the Docker release pins
- `desktop/ui/index.html` — the waiting and error page

## Windows

The same shell runs on Windows 11 (x86_64). What differs, all behind `cfg(windows)`:

- **Orphans.** Each long-running child joins a job object with `KILL_ON_JOB_CLOSE`
  (`supervisor::job`), the counterpart of `PR_SET_PDEATHSIG`: killing the app from Task Manager
  ends PostgreSQL and the backend. Children start with `CREATE_NO_WINDOW`, so no console appears.
- **Stopping.** PostgreSQL has no signals on Windows: quitting runs `pg_ctl stop -m fast`, so the
  next start needs no crash recovery. The backend is stateless and is simply ended.
- **Locale.** `initdb --encoding=UTF8 --locale=C`: `C.UTF-8` does not exist on Windows, and
  without it `initdb` would take the ANSI code page (WIN1252 on a French Windows).
- **Data folder.** `app_local_data_dir` (`%LOCALAPPDATA%\com.picsou.desktop`), never the roaming
  profile: a PostgreSQL cluster must not sync to a network share. The unix 0700/0600 modes are
  skipped; the folder inherits the user profile's ACL.
- **Runtime.** `fetch_runtime.py` picks the platform it runs on: Temurin JRE (zip) and the zonky
  `windows-amd64` PostgreSQL, and checks that `postgres`, `initdb` and `pg_ctl` are present.
- **Packaging.** `tauri.windows.conf.json` builds a per-user NSIS installer (no admin rights);
  `desktop/scripts/build-windows.ps1` is the counterpart of `make desktop`. `postgres.exe` refuses
  an elevated token, so the app must not be run as administrator.

## PostgreSQL sizing

The cluster runs with `supervisor::postgres_settings()` instead of the server defaults:
`max_connections=20`, `shared_buffers=32MB`, `work_mem=4MB`, `wal_level=minimal` (no replication),
no parallel workers, one autovacuum worker, `jit=off`. `fsync` and `synchronous_commit` are left on:
a crash must still lose nothing. The backend pool follows (`SPRING_DATASOURCE_HIKARI_*`: 5 at most,
1 kept idle), because every open pool connection is a PostgreSQL process. The Docker install keeps
the defaults.

Measured on Windows (idle, after the first sync-free start): 16 `postgres.exe` processes and
270 MB of working set (67 MB private) before, 9 processes and 140 MB (36 MB private) after. The
backend JVM (about 550 MB, `-Xmx768m`) is now the largest part.

## Setup wizard and connectors

The shell sets `PICSOU_DESKTOP=true`; `GET /api/setup/status` then returns `desktop: true`.

- **No Security step.** The step only edits CORS origins and secure cookies. Window and API share
  one loopback origin (never subject to CORS), cookies are plain HTTP by design, and the port can
  change between launches, so a stored origin could go stale. The wizard shows 4 steps and
  `/setup/security` redirects to the integrations.
- **Connectors needing a sidecar are hidden** (BNP Paribas, BoursoBank, Fortuneo, La Banque
  Postale, Revolut, Bourse Direct, Trade Republic), with a note. The shell starts no sidecar yet
  (#586); without this the user hit "Sidecar at http://bourso-auth:8001 did not respond". Enable
  Banking, Finary and crypto exchanges remain. Settings → Integrations is not filtered yet.

## Technical choices

| Choice | Why | Rejected alternative |
|--------|-----|----------------------|
| Window loads the Spring URL | The SPA is not forked: same build as Docker | Bundling `dist` in Tauri, which would need a second API origin |
| zonky PostgreSQL binaries | Relocatable, per-OS, checksummed on Maven Central | Distribution packages (not relocatable) |
| Database created in single-user mode | The bundle has no client tools | Shipping `psql`/`createdb` |
| Versions from `sidecars.py --desktop` | The desktop follows the Docker release with no copy | Pins in the desktop build |

## Gotchas / Pitfalls

- **`PR_SET_PDEATHSIG` is per thread.** It fires when the thread that spawned the child ends.
  The startup thread parks forever after `start`; a thread that returns kills PostgreSQL and the
  backend half a second later (seen in the first real run).
- `initdb` refuses to run as root, so the app cannot either.
- macOS: no parent-death guard and a hard stop yet (#591).
- A startup error can come before `ui/index.html` finished loading: it is kept and shown again
  from `on_page_load`.
- Logs grow without rotation; two launches at once fail on the cluster lock (slice 2 adds
  single-instance).

## Tests

- `cargo test` in `desktop/src-tauri` (CI job `desktop`; also passes on Windows, minus the unix-only quit test): backend environment (loopback, data
  paths), secret generated once and 0600, port reuse, quitting during startup.
- Manual run: `make desktop`, or `PICSOU_DESKTOP_RUNTIME=../runtime cargo run` from `desktop/src-tauri`.
