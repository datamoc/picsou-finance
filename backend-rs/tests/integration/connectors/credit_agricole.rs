//! CreditAgricoleController and CreditAgricoleSyncService over HTTP, the Desktop shell stubbed:
//! the sign-in window (start, poll, cancel), the encrypted session, balances of the current account
//! and the PER, closing unlisted accounts, and a format change that must keep what was imported.

use picsou::ledger::sidecar::SidecarBank;
use serde_json::{Value, json};
use wiremock::MockServer;

use super::support::{
    admin, answer, balances, d, member, n, seed_account, session_of, settle, store_session,
};

const URL: &str = "CREDIT_AGRICOLE_AUTH_URL";
const BANK: SidecarBank = SidecarBank::CreditAgricole;

fn acct(id: &str, kind: &str, name: &str, balance: &str) -> Value {
    json!({
        "externalId": id, "kind": kind, "name": name, "balance": n(balance),
        "currency": "EUR", "snapshotComplete": true
    })
}

async fn desktop(sidecar: &MockServer) -> picsou::testing::TestApp {
    picsou::testing::TestApp::builder()
        .with_admin()
        .env(URL, sidecar.uri())
        .env("PICSOU_DESKTOP", "true")
        .spawn()
        .await
}

async fn status(client: &picsou::testing::Client) -> Value {
    client
        .get("/api/credit-agricole/status")
        .send()
        .await
        .json()
}

async fn sync(app: &picsou::testing::TestApp, client: &picsou::testing::Client) -> Value {
    let queued = client.post("/api/credit-agricole/sync").send().await;
    assert_eq!(queued.status, 202, "{}", queued.text());
    settle(app).await;
    status(client).await
}

#[tokio::test]
async fn without_the_desktop_shell_the_connector_is_unavailable() {
    // Docker or web mode: no URL, no desktop flag. Nothing is advertised and the window cannot open.
    let app = picsou::testing::TestApp::builder()
        .with_admin()
        .spawn()
        .await;
    let (client, _) = admin(&app).await;
    assert!(status(&client).await.get("webviewLoginSupported").is_none());
    assert_eq!(
        client
            .post("/api/credit-agricole/webview/start")
            .send()
            .await
            .status,
        404
    );

    // Desktop flag but no shell URL (the shell sets it): still unavailable.
    let no_shell = picsou::testing::TestApp::builder()
        .with_admin()
        .env("PICSOU_DESKTOP", "true")
        .spawn()
        .await;
    let (client, _) = admin(&no_shell).await;
    assert!(status(&client).await.get("webviewLoginSupported").is_none());
}

#[tokio::test]
async fn the_sign_in_window_drives_a_full_sync_and_keeps_only_the_encrypted_session() {
    let sidecar = MockServer::start().await;
    let app = desktop(&sidecar).await;
    let (client, member_id) = admin(&app).await;
    let (other, _) = member(&app, "other-member").await;
    assert_eq!(status(&client).await["webviewLoginSupported"], true);

    answer(
        &sidecar,
        "/webview/start",
        json!({ "processId": "ca-1", "status": "WAITING_LOGIN" }),
    )
    .await;
    let started = client
        .post("/api/credit-agricole/webview/start")
        .send()
        .await;
    assert_eq!(started.status, 200, "{}", started.text());
    assert_eq!(started.header("cache-control"), Some("no-store"));
    assert_eq!(started.json()["processId"], "ca-1");

    // Another member can neither poll nor cancel the attempt.
    assert_eq!(
        other
            .get("/api/credit-agricole/webview/status/ca-1")
            .send()
            .await
            .json()["code"],
        "AUTH_ATTEMPT_EXPIRED"
    );
    assert_eq!(
        other
            .post("/api/credit-agricole/webview/cancel/ca-1")
            .send()
            .await
            .json()["cancelled"],
        false
    );
    // A process id that is not the shell's kind of token is refused before the shell is asked.
    assert_eq!(
        client
            .get("/api/credit-agricole/webview/status/a%20b")
            .send()
            .await
            .status,
        400
    );

    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/webview/status/ca-1"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "status": "DONE",
            "sessionState": "desktop-jar-1"
        })))
        .mount(&sidecar)
        .await;
    answer(
        &sidecar,
        "/accounts",
        json!({
            "accounts": [
                acct("00001-12345678901", "CURRENT_ACCOUNT", "Compte de Dépôt", "-12.50"),
                acct("03037-12345678902", "PER", "PERI CTO Gestion Libre", "1000.00"),
            ],
            "unsupported": [{ "externalId": "03039-12345678903", "familyCode": "PLACEMENTS" }],
            "sessionState": "desktop-jar-1"
        }),
    )
    .await;

    let done = client
        .get("/api/credit-agricole/webview/status/ca-1")
        .send()
        .await;
    assert_eq!(done.status, 200, "{}", done.text());
    assert_eq!(done.json()["status"], "SYNCING");
    assert!(done.json().get("sessionState").is_none());

    settle(&app).await;
    let after = status(&client).await;
    assert_eq!(after["isActive"], true);
    assert_eq!(after["syncStatus"], "SUCCESS");
    assert_eq!(after["unsupportedCount"], 1);
    assert_eq!(
        balances(&app).await,
        vec![
            ("ca_00001-12345678901".into(), d("-12.50")),
            ("ca_03037-12345678902".into(), d("1000")),
        ]
    );
    let row = session_of(&app, BANK, member_id).await.unwrap();
    assert_eq!(
        app.state.crypto.decrypt(&row.session_state).unwrap(),
        "desktop-jar-1"
    );
}

#[tokio::test]
async fn cancelling_the_window_forgets_the_attempt() {
    let sidecar = MockServer::start().await;
    let app = desktop(&sidecar).await;
    let (client, _) = admin(&app).await;
    answer(
        &sidecar,
        "/webview/start",
        json!({ "processId": "ca-2", "status": "WAITING_LOGIN" }),
    )
    .await;
    answer(
        &sidecar,
        "/webview/cancel/ca-2",
        json!({ "cancelled": true }),
    )
    .await;
    assert_eq!(
        client
            .post("/api/credit-agricole/webview/start")
            .send()
            .await
            .status,
        200
    );

    let cancelled = client
        .post("/api/credit-agricole/webview/cancel/ca-2")
        .send()
        .await;
    assert_eq!(cancelled.json()["cancelled"], true);
    assert_eq!(
        client
            .get("/api/credit-agricole/webview/status/ca-2")
            .send()
            .await
            .json()["code"],
        "AUTH_ATTEMPT_EXPIRED"
    );
}

#[tokio::test]
async fn an_account_the_bank_no_longer_lists_is_closed_at_zero_but_a_manual_one_is_kept() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/accounts",
        json!({ "accounts": [acct("c1", "CURRENT_ACCOUNT", "Compte", "10.00")], "unsupported": [] }),
    )
    .await;
    let app = desktop(&sidecar).await;
    let (client, member_id) = admin(&app).await;
    store_session(&app, BANK, member_id, "plain-state").await;
    seed_account(
        &app,
        member_id,
        "ca_gone",
        "Ancien",
        "CHECKING",
        "Crédit Agricole",
        false,
    )
    .await;
    seed_account(
        &app,
        member_id,
        "ca_by_hand",
        "Prêt",
        "PEER_LOAN",
        "Crédit Agricole",
        true,
    )
    .await;

    assert_eq!(sync(&app, &client).await["syncStatus"], "SUCCESS");

    assert_eq!(
        balances(&app).await,
        vec![
            ("ca_by_hand".into(), d("50")),
            ("ca_c1".into(), d("10")),
            ("ca_gone".into(), d("0")),
        ]
    );
}

#[tokio::test]
async fn an_unknown_account_kind_fails_the_sync_and_keeps_what_was_imported() {
    let sidecar = MockServer::start().await;
    answer(
        &sidecar,
        "/accounts",
        json!({ "accounts": [acct("c1", "LIVRET_A", "Livret", "99.00")], "unsupported": [] }),
    )
    .await;
    let app = desktop(&sidecar).await;
    let (client, member_id) = admin(&app).await;
    store_session(&app, BANK, member_id, "plain-state").await;
    seed_account(
        &app,
        member_id,
        "ca_c0",
        "Compte",
        "CHECKING",
        "Crédit Agricole",
        false,
    )
    .await;

    let failed = sync(&app, &client).await;

    assert_eq!(failed["syncStatus"], "FAILED");
    assert_eq!(failed["lastSyncError"], "UPSTREAM_FORMAT_CHANGED");
    assert_eq!(balances(&app).await, vec![("ca_c0".into(), d("50"))]);
}

#[tokio::test]
async fn disconnecting_deletes_the_stored_session() {
    let sidecar = MockServer::start().await;
    let app = desktop(&sidecar).await;
    let (client, member_id) = admin(&app).await;
    store_session(&app, BANK, member_id, "plain-state").await;

    let removed = client.delete("/api/credit-agricole/session").send().await;

    assert_eq!(removed.status, 200, "{}", removed.text());
    assert!(session_of(&app, BANK, member_id).await.is_none());
}
