//! CreditAgricoleController: Crédit Agricole regional banks (Paris Île-de-France first). The
//! member signs in in a window of Picsou Desktop on the bank's own page; no identifier, keypad
//! position or code reaches Picsou. Three calls drive the window (`/webview/start`,
//! `/webview/status/{id}`, `/webview/cancel/{id}`), the sync is on demand and daily.

mod sync;

use axum::Json as AxumJson;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

pub use sync::{
    SessionStatusResponse, evict_expired_pending_logins, recover_interrupted_syncs,
    resync_reporting,
};

use super::sidecar::keypad::{DeleteResponse, no_store, spend_token};
use super::sidecar::web::consume;
use crate::AppState;
use crate::auth::Auth;
use crate::error::{AppError, AppResult};
use crate::http::client_ip::ClientIp;
use crate::http::rate_limit::policies;
use crate::routes::Routes;

pub fn register(routes: &mut Routes) {
    routes
        .post("/api/credit-agricole/webview/start", webview_start)
        .get(
            "/api/credit-agricole/webview/status/{processId}",
            webview_status,
        )
        .post(
            "/api/credit-agricole/webview/cancel/{processId}",
            webview_cancel,
        )
        .post("/api/credit-agricole/sync", sync_now)
        .get("/api/credit-agricole/status", status)
        .delete("/api/credit-agricole/session", clear);
}

const DELETE_MESSAGE: &str = "The stored session was deleted from Picsou. The Crédit Agricole session itself is not \
     revoked and may remain active until it expires.";
const INVALID_PROCESS: &str = "The Crédit Agricole request is not valid";

/// A process id is a short token the Desktop shell made; anything else is not one of its ids.
fn valid_process_id(process_id: &str) -> AppResult<()> {
    let valid = !process_id.is_empty()
        && process_id.len() <= 128
        && process_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if valid {
        Ok(())
    } else {
        Err(AppError::BadRequest(INVALID_PROCESS.to_owned()))
    }
}

/// Opens the bank's page in a Desktop window. Throttled per IP like the other sign-ins.
async fn webview_start(
    State(state): State<AppState>,
    auth: Auth,
    ip: ClientIp,
) -> AppResult<Response> {
    if let Some(refused) = spend_token(
        &state,
        &policies::CREDIT_AGRICOLE_WEBVIEW,
        &ip,
        "Too many Crédit Agricole sign-in attempts. Please wait before retrying.",
    ) {
        return Ok(refused);
    }
    Ok(no_store(sync::start_webview(&state, auth.member_id).await?))
}

async fn webview_status(
    State(state): State<AppState>,
    auth: Auth,
    Path(process_id): Path<String>,
) -> AppResult<Response> {
    valid_process_id(&process_id)?;
    Ok(no_store(
        sync::poll_webview_status(&state, &process_id, auth.member_id).await?,
    ))
}

async fn webview_cancel(
    State(state): State<AppState>,
    auth: Auth,
    Path(process_id): Path<String>,
) -> AppResult<Response> {
    valid_process_id(&process_id)?;
    Ok(no_store(
        sync::cancel_webview(&state, &process_id, auth.member_id).await?,
    ))
}

async fn sync_now(State(state): State<AppState>, auth: Auth, ip: ClientIp) -> AppResult<Response> {
    consume(
        &state,
        &policies::SYNC,
        &ip,
        "Too many Crédit Agricole synchronization requests. Please wait before retrying.",
    )?;
    let status = sync::queue_sync(&state, auth.member_id).await?;
    Ok((StatusCode::ACCEPTED, AxumJson(status)).into_response())
}

async fn status(
    State(state): State<AppState>,
    auth: Auth,
) -> AppResult<AxumJson<SessionStatusResponse>> {
    Ok(AxumJson(sync::get_status(&state, auth.member_id).await?))
}

/// Forgets the stored session in Picsou only; the answer never claims the bank session ended.
async fn clear(State(state): State<AppState>, auth: Auth) -> AppResult<AxumJson<DeleteResponse>> {
    let removed = sync::clear_session(&state, auth.member_id).await?;
    Ok(AxumJson(DeleteResponse::new(removed, DELETE_MESSAGE)))
}
