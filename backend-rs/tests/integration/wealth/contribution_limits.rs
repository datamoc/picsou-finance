//! Contribution limits and performance: the endpoints that sum recorded deposits.

use picsou::ledger::model::AccountType;
use serde_json::{Value, json};

use super::goals::Fixture;

async fn record(f: &Fixture, account: i64, date: &str, amount: &str, kind: &str) {
    let response = f
        .admin
        .post(&format!("/api/accounts/{account}/transactions"))
        .json(&json!({"date": date, "description": "Virement", "amount": amount, "txType": kind}))
        .send()
        .await;
    assert!(response.status.is_success(), "{}", response.text());
}

async fn contributed(f: &Fixture, period: &str, account: i64) -> Value {
    let created = f
        .admin
        .post("/api/contribution-limits")
        .json(
            &json!({"name": period, "limitAmount": 1000, "periodKind": period,
                      "periodYear": 2026, "accountIds": [account]}),
        )
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let listed = f.admin.get("/api/contribution-limits").send().await;
    assert_eq!(listed.status, 200, "{}", listed.text());
    listed
        .json()
        .as_array()
        .expect("limits")
        .iter()
        .find(|limit| limit["name"] == period)
        .expect("the created limit")["contributedAmount"]
        .clone()
}

#[tokio::test]
async fn a_limit_adds_up_the_recorded_deposits() {
    let f = Fixture::new().await;
    let livret = f.account(f.member, AccountType::Lep, "0").await;
    record(&f, livret, "2025-12-01", "40.10", "DEPOSIT").await;
    record(&f, livret, "2026-01-12", "100.20", "DEPOSIT").await;
    record(&f, livret, "2026-01-14", "250.30", "DEPOSIT").await;

    assert_eq!(contributed(&f, "ANNUAL", livret).await, json!(350.5));
    assert_eq!(contributed(&f, "LIFETIME", livret).await, json!(390.6));
}

#[tokio::test]
async fn performance_counts_the_recorded_cash_flows() {
    let f = Fixture::new().await;
    let livret = f.account(f.member, AccountType::Lep, "0").await;
    record(&f, livret, "2026-01-12", "100.20", "DEPOSIT").await;
    record(&f, livret, "2026-01-14", "250.30", "DEPOSIT").await;
    record(&f, livret, "2026-01-15", "50.00", "WITHDRAWAL").await;

    let response = f
        .admin
        .get("/api/wealth/performance?range=ALL")
        .send()
        .await;
    assert_eq!(response.status, 200, "{}", response.text());
}
