use std::collections::BTreeSet;

use regex::Regex;

const JAVA_ENDPOINTS: &str = include_str!("../../../scripts/java_endpoints.tsv");

/// Endpoints served by the framework, not by a controller: Spring Boot Actuator, the Spring
/// Authorization Server endpoints and the OAuth2 login filter chain of SSO.
const FRAMEWORK_ROUTES: &[(&str, &str)] = &[
    ("GET", "/actuator/health"),
    ("GET", "/actuator/health/liveness"),
    ("GET", "/actuator/health/readiness"),
    ("GET", "/actuator/info"),
    ("GET", "/.well-known/oauth-authorization-server"),
    ("GET", "/oauth2/authorize"),
    ("POST", "/oauth2/authorize"),
    ("POST", "/oauth2/token"),
    ("POST", "/oauth2/revoke"),
    ("POST", "/oauth2/introspect"),
    ("POST", "/oauth2/device_authorization"),
    ("GET", "/oauth2/device_verification"),
    ("GET", "/oauth2/jwks"),
    ("GET", "/oauth2/sso/{}"),
    ("POST", "/oauth2/sso/{}"),
    ("GET", "/mcp"),
    ("POST", "/mcp"),
    ("DELETE", "/mcp"),
    ("POST", "/mcp/message"),
    ("POST", "/mcp/hooks/transactions"),
    // Desktop-only local endpoints (return 404 unless APP_DESKTOP_MODE=true; loopback-only).
    ("POST", "/api/setup/desktop-quick-start"),
    ("GET", "/api/auth/desktop-bootstrap"),
    ("POST", "/api/auth/desktop-autologin"),
    ("POST", "/api/auth/desktop-hello-unlock"),
    ("GET", "/api/auth/desktop-hello-bootstrap"),
    ("GET", "/api/desktop/lock"),
    ("PUT", "/api/desktop/lock"),
    // Desktop-only interactive WebView bank connector endpoints (additive, not in Java).
    ("POST", "/api/bnp/webview/start"),
    ("GET", "/api/bnp/webview/status/{}"),
    ("POST", "/api/bnp/webview/cancel/{}"),
    ("POST", "/api/amex/webview/start"),
    ("GET", "/api/amex/webview/status/{}"),
    ("POST", "/api/amex/webview/cancel/{}"),
    ("GET", "/api/amex/webview/view/{}"),
    ("POST", "/api/revolut/webview/start"),
    ("GET", "/api/revolut/webview/status/{}"),
    ("POST", "/api/revolut/webview/cancel/{}"),
    // Crédit Agricole exists only in Picsou Desktop (docs/decisions/2026-12-18-desktop-only-connectors.md).
    ("POST", "/api/credit-agricole/webview/start"),
    ("GET", "/api/credit-agricole/webview/status/{}"),
    ("POST", "/api/credit-agricole/webview/cancel/{}"),
    ("POST", "/api/credit-agricole/sync"),
    ("GET", "/api/credit-agricole/status"),
    ("DELETE", "/api/credit-agricole/session"),
    // Additive Rust endpoints (not in Java).
    ("POST", "/api/admin/settings/ai/models"),
    ("GET", "/api/accounts/deleted"),
    ("GET", "/api/accounts/holdings"),
    ("POST", "/api/accounts/{}/restore"),
    ("PUT", "/api/admin/settings/sync-schedule"),
    ("PUT", "/api/accounts/{}/pinned"),
    ("PUT", "/api/accounts/{}/holders"),
    ("POST", "/api/setup/import-archive"),
    ("POST", "/api/admin/archive"),
    ("POST", "/api/yomoni/connect"),
    ("POST", "/api/yomoni/sync"),
    ("GET", "/api/yomoni/status"),
    ("DELETE", "/api/yomoni/connection"),
    // Routes of this fork's own screens (health, assistant, events, portfolios, profiles, ...).
    ("DELETE", "/api/ai/chat/sessions/{}"),
    ("DELETE", "/api/budget/events/{}"),
    ("DELETE", "/api/budget/events/{}/transactions/{}"),
    ("DELETE", "/api/budget/transactions/{}/splits"),
    ("DELETE", "/api/contribution-limits/{}"),
    ("DELETE", "/api/health-center/dismiss/{}"),
    ("DELETE", "/api/linxea/session"),
    ("DELETE", "/api/portfolios/{}"),
    ("DELETE", "/api/profiles/{}"),
    ("DELETE", "/api/stock-splits/{}"),
    ("DELETE", "/api/taxonomies/{}"),
    ("GET", "/api/ai/chat/sessions"),
    ("GET", "/api/ai/chat/sessions/{}"),
    ("GET", "/api/backup/storage-security"),
    ("GET", "/api/budget/events"),
    ("GET", "/api/budget/transactions/{}/splits"),
    ("GET", "/api/contribution-limits"),
    ("GET", "/api/contribution-limits/presets"),
    ("GET", "/api/health-center"),
    ("GET", "/api/linxea/status"),
    ("GET", "/api/linxea/webview/status/{}"),
    ("GET", "/api/market/search"),
    ("GET", "/api/portfolios"),
    ("GET", "/api/profiles"),
    ("GET", "/api/stock-splits"),
    ("GET", "/api/taxonomies"),
    ("GET", "/api/wealth/benchmarks"),
    ("GET", "/api/wealth/income"),
    ("GET", "/api/wealth/performance"),
    ("PATCH", "/api/accounts/{}/cost-basis-method"),
    ("PATCH", "/api/profiles/{}"),
    ("POST", "/api/ai/chat/sessions"),
    ("POST", "/api/ai/chat/sessions/{}/messages"),
    ("POST", "/api/ai/csv/suggest-mapping"),
    ("POST", "/api/analysis/rebalance-plan"),
    ("POST", "/api/backup/encrypted/export"),
    ("POST", "/api/backup/encrypted/restore"),
    ("POST", "/api/backup/encrypted/verify"),
    ("POST", "/api/budget/events"),
    ("POST", "/api/budget/events/{}/transactions/{}"),
    ("POST", "/api/contribution-limits"),
    ("POST", "/api/health-center/dismiss"),
    ("POST", "/api/linxea/auth/complete"),
    ("POST", "/api/linxea/auth/initiate"),
    ("POST", "/api/linxea/sync"),
    ("POST", "/api/linxea/webview/cancel/{}"),
    ("POST", "/api/linxea/webview/start"),
    ("POST", "/api/portfolios"),
    ("POST", "/api/profiles"),
    ("POST", "/api/profiles/{}/activate"),
    ("POST", "/api/stock-splits"),
    ("POST", "/api/taxonomies"),
    ("POST", "/api/taxonomies/{}/assignments"),
    ("POST", "/api/taxonomies/{}/categories"),
    ("POST", "/api/wealth/planning/retirement"),
    ("POST", "/api/wealth/planning/save-up"),
    ("PUT", "/api/budget/events/{}"),
    ("PUT", "/api/budget/transactions/{}/splits"),
    ("PUT", "/api/contribution-limits/{}"),
    ("PUT", "/api/portfolios/{}"),
    // Natixis passkey sign-in through the desktop shell.
    ("GET", "/api/natixis/auth/passkey"),
    ("POST", "/api/natixis/auth/passkey"),
    // BoursoBank passkey sign-in through the desktop shell.
    ("GET", "/api/bourso/auth/passkey"),
    ("POST", "/api/bourso/auth/passkey"),
    // Lucya refresh by signing in (nothing stored).
    ("POST", "/api/lucya/refresh"),
    ("POST", "/api/lucya/refresh/mfa"),
    // The Bricks.co connector (#902), written after the Java backend.
    ("POST", "/api/bricks/auth/initiate"),
    ("POST", "/api/bricks/auth/complete"),
    ("POST", "/api/bricks/sync"),
    ("GET", "/api/bricks/status"),
    ("DELETE", "/api/bricks/session"),
];

/// Spring and axum share the {name} syntax; a regex constraint ({id:\d+}) and the variable name
/// are not part of the route's identity.
fn normalize(path: &str) -> String {
    let var = Regex::new(r"\{[^}]*\}").unwrap();
    var.replace_all(path, "{}").into_owned()
}

fn java_routes() -> BTreeSet<(String, String, String)> {
    JAVA_ENDPOINTS
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let cols: Vec<&str> = l.split('\t').collect();
            (
                cols[0].to_owned(),
                normalize(cols[1]),
                cols.get(2).copied().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[test]
fn every_rust_route_is_a_java_endpoint() {
    let java = java_routes();
    let java_keys: BTreeSet<(String, String)> = java
        .iter()
        .map(|(m, p, _)| (m.clone(), p.clone()))
        .collect();
    let routes = picsou::routes::all();
    let rust: BTreeSet<(String, String)> = routes
        .list()
        .iter()
        .map(|(m, p)| (m.to_string(), normalize(p)))
        .collect();

    let unknown: Vec<_> = rust
        .iter()
        .filter(|r| {
            !java_keys.contains(*r) && !FRAMEWORK_ROUTES.contains(&(r.0.as_str(), r.1.as_str()))
        })
        .collect();
    assert!(
        unknown.is_empty(),
        "Rust routes with no Java endpoint: {unknown:?}"
    );

    let missing: Vec<_> = java_keys.iter().filter(|j| !rust.contains(*j)).collect();
    println!(
        "route coverage: {} of {} Java endpoints served",
        java_keys.len() - missing.len(),
        java_keys.len()
    );
    assert!(missing.is_empty(), "Java endpoints not served: {missing:?}");
}

#[test]
fn the_foundation_controllers_are_fully_covered() {
    let routes = picsou::routes::all();
    let rust: BTreeSet<(String, String)> = routes
        .list()
        .iter()
        .map(|(m, p)| (m.to_string(), normalize(p)))
        .collect();
    let foundation: Vec<_> = java_routes()
        .into_iter()
        .filter(|(_, _, c)| {
            [
                "SetupController",
                "AuthController",
                "MfaController",
                "SessionController",
            ]
            .contains(&c.as_str())
        })
        .collect();
    assert_eq!(foundation.len(), 26);
    for (method, path, controller) in foundation {
        assert!(
            rust.contains(&(method.clone(), path.clone())),
            "{controller}: {method} {path} not served"
        );
    }
}
