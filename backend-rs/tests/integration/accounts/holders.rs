//! Account holders: whose name an account is in. A label only, never access or a share.

use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::AccountType;
use picsou::testing::{Client, TestApp};
use serde_json::{Value, json};

struct Fixture {
    app: TestApp,
    admin: Client,
    me: i64,
    spouse: i64,
    account: i64,
}

async fn fixture() -> Fixture {
    let app = TestApp::with_admin().await;
    let admin = app.login_admin().await;
    let me: i64 =
        picsou::db::query_scalar("SELECT member_id FROM app_user WHERE username = 'admin'")
            .fetch_one(&app.state.db)
            .await
            .unwrap();
    let (_, spouse) = app.create_member("spouse", "password-1234").await;
    let mut draft = NewAccount::new(me, "Livret", AccountType::Savings);
    draft.is_manual = true;
    draft.current_balance = "1000".parse().unwrap();
    let account = accounts::insert(&app.state.db, &draft, chrono::DateTime::UNIX_EPOCH)
        .await
        .expect("account")
        .id;
    Fixture {
        app,
        admin,
        me,
        spouse,
        account,
    }
}

fn holder_ids(account: &Value) -> Vec<i64> {
    account["holders"]
        .as_array()
        .map(|holders| {
            holders
                .iter()
                .map(|h| h["memberId"].as_i64().expect("memberId"))
                .collect()
        })
        .unwrap_or_default()
}

async fn put(client: &Client, account: i64, members: &[i64]) -> picsou::testing::Response {
    client
        .put(&format!("/api/accounts/{account}/holders"))
        .json(&json!({ "memberIds": members }))
        .send()
        .await
}

async fn get(client: &Client, path: &str) -> Value {
    client.get(path).send().await.json()
}

#[tokio::test]
async fn holders_show_on_the_account_and_in_the_list_and_can_be_cleared() {
    let f = fixture().await;
    let id = f.account;
    let before = get(&f.admin, "/api/dashboard").await["totalNetWorth"].clone();

    let response = put(&f.admin, id, &[f.me, f.spouse]).await;
    assert_eq!(response.status, 200, "{}", response.text());
    assert_eq!(holder_ids(&response.json()), vec![f.me, f.spouse]);
    assert_eq!(response.json()["holders"][1]["displayName"], "spouse");

    let one = get(&f.admin, &format!("/api/accounts/{id}")).await;
    assert_eq!(holder_ids(&one), vec![f.me, f.spouse]);
    let list = get(&f.admin, "/api/accounts").await;
    assert_eq!(holder_ids(&list[0]), vec![f.me, f.spouse]);
    let after = get(&f.admin, "/api/dashboard").await["totalNetWorth"].clone();
    assert_eq!(before, after, "a holder is a label, not a share");

    let cleared = put(&f.admin, id, &[]).await;
    assert_eq!(cleared.status, 200, "{}", cleared.text());
    assert_eq!(holder_ids(&cleared.json()), vec![f.me]);
}

#[tokio::test]
async fn being_a_holder_grants_no_access() {
    let f = fixture().await;
    assert_eq!(put(&f.admin, f.account, &[f.spouse]).await.status, 200);

    let spouse = f.app.login("spouse", "password-1234").await;
    let response = spouse
        .get(&format!("/api/accounts/{}", f.account))
        .send()
        .await;
    assert_eq!(response.status, 404, "{}", response.text());
    assert_eq!(get(&spouse, "/api/accounts").await, json!([]));
    assert_eq!(put(&spouse, f.account, &[f.spouse]).await.status, 404);
}

#[tokio::test]
async fn an_unknown_or_repeated_member_is_refused() {
    let f = fixture().await;
    assert_eq!(put(&f.admin, f.account, &[999_999]).await.status, 404);
    assert_eq!(put(&f.admin, f.account, &[f.me, f.me]).await.status, 422);
    let one = get(&f.admin, &format!("/api/accounts/{}", f.account)).await;
    assert_eq!(holder_ids(&one), vec![f.me]);
}

#[tokio::test]
async fn only_an_administrator_adds_a_new_holder() {
    let f = fixture().await;
    let spouse = f.app.login("spouse", "password-1234").await;
    let mut draft = NewAccount::new(f.spouse, "Compte", AccountType::Checking);
    draft.is_manual = true;
    let account = accounts::insert(&f.app.state.db, &draft, chrono::DateTime::UNIX_EPOCH)
        .await
        .expect("account")
        .id;

    let refused = put(&spouse, account, &[f.spouse, f.me]).await;
    assert_eq!(refused.status, 403, "{}", refused.text());
    let own = put(&spouse, account, &[f.spouse]).await;
    assert_eq!(own.status, 200, "{}", own.text());
}

#[tokio::test]
async fn the_dashboard_of_a_holder_counts_their_accounts_and_the_joint_one_in_full() {
    let f = fixture().await;
    let mut draft = NewAccount::new(f.me, "Joint", AccountType::Savings);
    draft.is_manual = true;
    draft.current_balance = "500".parse().unwrap();
    let joint = accounts::insert(&f.app.state.db, &draft, chrono::DateTime::UNIX_EPOCH)
        .await
        .expect("account")
        .id;
    assert_eq!(put(&f.admin, joint, &[f.me, f.spouse]).await.status, 200);

    let net = async |path: String| get(&f.admin, &path).await["totalNetWorth"].as_f64();
    assert_eq!(net("/api/dashboard".to_owned()).await, Some(1500.0));
    let mine = format!("/api/dashboard?holderId={}", f.me);
    assert_eq!(net(mine).await, Some(1500.0));
    let theirs = format!("/api/dashboard?holderId={}", f.spouse);
    assert_eq!(net(theirs.clone()).await, Some(500.0));
    let assets = get(&f.admin, &theirs).await["assets"].clone();
    assert_eq!(assets.as_array().map(Vec::len), Some(1));
    assert_eq!(assets[0]["accountId"], joint);

    // Naming another member as the holder shows nothing of their accounts.
    let spouse = f.app.login("spouse", "password-1234").await;
    let peeked = get(&spouse, &format!("/api/dashboard?holderId={}", f.me)).await;
    assert_eq!(peeked["assets"], json!([]));

    let refused = f.admin.get("/api/dashboard?holderId=me").send().await;
    assert_eq!(refused.status, 400, "{}", refused.text());
}
