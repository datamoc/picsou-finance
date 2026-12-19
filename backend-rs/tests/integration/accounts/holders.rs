//! Account holders: whose name an account is in. A holder reads the account and, without
//! ownership rows, counts it in full; only the owner writes it.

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

async fn savings(f: &Fixture, owner: i64, name: &str, balance: &str) -> i64 {
    let mut draft = NewAccount::new(owner, name, AccountType::Savings);
    draft.is_manual = true;
    draft.current_balance = balance.parse().unwrap();
    accounts::insert(&f.app.state.db, &draft, chrono::DateTime::UNIX_EPOCH)
        .await
        .expect("account")
        .id
}

async fn share(client: &Client, body: Value) {
    let response = client.put("/api/family/sharing").json(&body).send().await;
    assert_eq!(response.status, 200, "{}", response.text());
}

/// The names listed and the dashboard total, as the member sees them.
async fn seen(client: &Client) -> (Vec<String>, Option<f64>) {
    let list = get(client, "/api/accounts").await;
    let mut names: Vec<String> = list
        .as_array()
        .expect("accounts")
        .iter()
        .map(|a| a["name"].as_str().expect("name").to_owned())
        .collect();
    names.sort();
    let net = get(client, "/api/dashboard").await["totalNetWorth"].as_f64();
    (names, net)
}

#[tokio::test]
async fn a_holder_reads_the_account_in_full_and_cannot_change_it() {
    let f = fixture().await;
    let spouse = f.app.login("spouse", "password-1234").await;
    let path = format!("/api/accounts/{}", f.account);
    assert_eq!(spouse.get(&path).send().await.status, 404);

    assert_eq!(
        put(&f.admin, f.account, &[f.me, f.spouse]).await.status,
        200
    );

    assert_eq!(
        seen(&spouse).await,
        (vec!["Livret".to_owned()], Some(1000.0))
    );
    let one = get(&spouse, &path).await;
    assert_eq!(one["isOwner"], false);
    let curve = format!("/api/history?accountIds={}", f.account);
    let history = spouse.get(&curve).send().await;
    assert_eq!(history.status, 200, "{}", history.text());
    assert_eq!(put(&spouse, f.account, &[f.spouse]).await.status, 403);
}

#[tokio::test]
async fn without_sharing_each_member_sees_their_own_and_the_joint_accounts() {
    let f = fixture().await;
    let spouse = f.app.login("spouse", "password-1234").await;
    savings(&f, f.me, "Joint", "500").await;
    let theirs = savings(&f, f.me, "Theirs", "200").await;
    let joint = get(&f.admin, "/api/accounts").await[1]["id"]
        .as_i64()
        .unwrap();
    assert_eq!(put(&f.admin, joint, &[f.me, f.spouse]).await.status, 200);
    assert_eq!(put(&f.admin, theirs, &[f.spouse]).await.status, 200);

    let names = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        seen(&f.admin).await,
        (names(&["Joint", "Livret"]), Some(1500.0))
    );
    assert_eq!(
        seen(&spouse).await,
        (names(&["Joint", "Theirs"]), Some(700.0))
    );
    // Off the owner's lists, still theirs to open and to give back.
    let path = format!("/api/accounts/{theirs}");
    assert_eq!(f.admin.get(&path).send().await.status, 200);
    assert_eq!(
        spouse
            .get(&format!("/api/accounts/{}", f.account))
            .send()
            .await
            .status,
        404
    );

    share(
        &f.admin,
        json!({ "resourceType": "ACCOUNT", "sharingLevel": "ALL" }),
    )
    .await;

    let all = names(&["Joint", "Livret", "Theirs"]);
    assert_eq!(seen(&f.admin).await, (all.clone(), Some(1700.0)));
    assert_eq!(seen(&spouse).await, (all, Some(1700.0)));
    assert_eq!(put(&spouse, f.account, &[f.spouse]).await.status, 403);
}

#[tokio::test]
async fn manual_sharing_opens_only_the_chosen_accounts() {
    let f = fixture().await;
    let spouse = f.app.login("spouse", "password-1234").await;
    let private = savings(&f, f.me, "Private", "200").await;

    share(
        &f.admin,
        json!({ "resourceType": "ACCOUNT", "sharingLevel": "MANUAL", "sharedResourceIds": [f.account] }),
    )
    .await;

    assert_eq!(
        seen(&spouse).await,
        (vec!["Livret".to_owned()], Some(1000.0))
    );
    let path = format!("/api/accounts/{private}");
    assert_eq!(spouse.get(&path).send().await.status, 404);
    let curve = format!("/api/history?accountIds={private}");
    assert_eq!(spouse.get(&curve).send().await.status, 404);
}

async fn connected(f: &Fixture, owner: i64, provider: &str, external_id: &str) -> i64 {
    let id = savings(f, owner, "Common", "300").await;
    picsou::db::query("UPDATE account SET provider = $1, external_account_id = $2 WHERE id = $3")
        .bind(provider)
        .bind(external_id)
        .bind(id)
        .execute(&f.app.state.db)
        .await
        .expect("connected");
    id
}

#[tokio::test]
async fn a_bank_account_two_members_connected_counts_once() {
    let f = fixture().await;
    let spouse = f.app.login("spouse", "password-1234").await;
    let mine = connected(&f, f.me, "BoursoBank", "bourso_abc").await;
    let theirs = connected(&f, f.spouse, "BoursoBank", "bourso_abc").await;
    assert_eq!(put(&f.admin, mine, &[f.me, f.spouse]).await.status, 200);

    let listed = get(&spouse, "/api/accounts").await;
    assert_eq!(listed.as_array().map(Vec::len), Some(1));
    assert_eq!(listed[0]["id"], mine);
    assert_eq!(
        get(&spouse, "/api/dashboard").await["totalNetWorth"].as_f64(),
        Some(300.0)
    );
    // Their own row is still theirs to open.
    let path = format!("/api/accounts/{theirs}");
    assert_eq!(spouse.get(&path).send().await.status, 200);

    share(
        &f.admin,
        json!({ "resourceType": "ACCOUNT", "sharingLevel": "ALL" }),
    )
    .await;
    share(
        &spouse,
        json!({ "resourceType": "ACCOUNT", "sharingLevel": "ALL" }),
    )
    .await;
    for client in [&f.admin, &spouse] {
        assert_eq!(seen(client).await.1, Some(1300.0));
    }
}

#[tokio::test]
async fn another_connectors_repeated_id_is_not_taken_for_the_same_account() {
    let f = fixture().await;
    connected(&f, f.me, "Trade Republic", "tr_cash").await;
    connected(&f, f.spouse, "Trade Republic", "tr_cash").await;
    let spouse = f.app.login("spouse", "password-1234").await;
    share(
        &spouse,
        json!({ "resourceType": "ACCOUNT", "sharingLevel": "ALL" }),
    )
    .await;
    assert_eq!(seen(&f.admin).await.1, Some(1600.0));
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

    // Naming another member as the holder shows nothing the viewer could not already read.
    let spouse = f.app.login("spouse", "password-1234").await;
    let peeked = get(&spouse, &format!("/api/dashboard?holderId={}", f.me)).await;
    assert_eq!(peeked["assets"].as_array().map(Vec::len), Some(1));
    assert_eq!(peeked["assets"][0]["accountId"], joint);

    let refused = f.admin.get("/api/dashboard?holderId=me").send().await;
    assert_eq!(refused.status, 400, "{}", refused.text());
}
