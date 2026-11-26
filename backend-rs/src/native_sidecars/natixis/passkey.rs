//! Asks the desktop shell for a passkey assertion.
//!
//! Natixis hands out a WebAuthn challenge and the desktop shell has the operating system sign it:
//! the person confirms in the system prompt. A server has no way to show that prompt, so a
//! [`PasskeyBridge`] only ever points at this machine.

// Nothing calls this yet. Once something does, `expect` fails the lint until this line goes.
#![cfg_attr(not(test), expect(dead_code))]

use std::time::Duration;

use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use super::contract::NatixisError;
use super::{classify_transport, format_status_message, read_json};
use crate::native_sidecars::common::{MAX_RESPONSE_BYTES, ReadBodyError, read_capped_bytes};

/// The shell keeps the prompt open two minutes at most; the margin covers it opening and closing.
const BRIDGE_TIMEOUT: Duration = Duration::from_secs(135);
const API_KEY_HEADER: &str = "X-Picsou-Sidecar-Key";
const WHAT: &str = "passkey prompt";
/// The members every assertion carries.
const ASSERTION_MEMBERS: [&str; 4] = [
    "credentialId",
    "authenticatorData",
    "clientDataJson",
    "signature",
];

/// The desktop shell's loopback route that asks the operating system for an assertion.
#[derive(Clone)]
pub struct PasskeyBridge {
    url: String,
    key: String,
    timeout: Duration,
}

impl std::fmt::Debug for PasskeyBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasskeyBridge")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

impl PasskeyBridge {
    /// None unless `url` is plain HTTP on this machine and the shared key is set: the prompt it
    /// opens signs a bank login, so no other host may ever be asked.
    pub fn new(url: &str, key: &str) -> Option<Self> {
        let url = url.trim();
        (is_local_http(url) && !key.is_empty()).then(|| Self {
            url: format!("{}/assertion", url.trim_end_matches('/')),
            key: key.to_owned(),
            timeout: BRIDGE_TIMEOUT,
        })
    }
}

/// Plain HTTP to a loopback address, with no credentials, query or fragment. A name, even
/// `localhost`, would let the system's resolver choose where the key goes.
fn is_local_http(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let loopback = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(_)) | None => false,
    };
    loopback
        && parsed.scheme() == "http"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.query().is_none()
        && parsed.fragment().is_none()
}

/// Natixis' answer to `GET /auth/v1/webauthn/authentication/options`, forwarded to the shell.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Options {
    rp_id: String,
    challenge: String,
    /// Left out, like `transports`, when Natixis sends none or `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    allow_credentials: Option<Vec<AllowedCredential>>,
    user_verification: Option<String>,
    /// Natixis calls it `timeout`, in milliseconds.
    #[serde(rename(deserialize = "timeout"))]
    timeout_ms: Option<u64>,
}

/// Only the two members the shell reads; Natixis also sends `type`.
#[derive(Debug, Deserialize, Serialize)]
struct AllowedCredential {
    id: String,
    /// Left out when Natixis names none: the shell takes a list or nothing, never `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    transports: Option<Vec<String>>,
}

/// The shell's assertion, binary fields as unpadded base64url.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assertion {
    credential_id: String,
    authenticator_data: String,
    client_data_json: String,
    signature: String,
    user_handle: Option<String>,
}

async fn ask_the_shell(
    bridge: &PasskeyBridge,
    options: &Options,
) -> Result<Assertion, NatixisError> {
    let client = reqwest::Client::builder()
        // Loopback only: a system proxy must never see the request or its key.
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(bridge.timeout)
        .build()
        .map_err(|err| local_failure(format!("failed to build the passkey client: {err}")))?;
    let response = client
        .post(&bridge.url)
        .header(API_KEY_HEADER, &bridge.key)
        .json(options)
        .send()
        .await
        .map_err(|err| transport_failure(&err))?;
    if response.status() != StatusCode::OK {
        return Err(refusal(response).await);
    }
    let bytes = read_capped_bytes(response, MAX_RESPONSE_BYTES)
        .await
        .map_err(|err| match err {
            ReadBodyError::Transport(err) => transport_failure(&err),
            ReadBodyError::TooLarge { limit } => {
                local_failure(format!("the passkey answer exceeded {limit} bytes"))
            }
        })?;
    let body: Value = serde_json::from_slice(&bytes)
        .map_err(|_| local_failure("the passkey answer is not JSON".to_owned()))?;
    // Names only: a parser message could quote the assertion.
    let mut wrong: Vec<&str> = ASSERTION_MEMBERS
        .into_iter()
        .filter(|member| !body[*member].is_string())
        .collect();
    if !matches!(body["userHandle"], Value::Null | Value::String(_)) {
        wrong.push("userHandle");
    }
    serde_json::from_value(body).map_err(|_| {
        local_failure(format!(
            "the passkey answer has missing or mistyped members: {wrong:?}"
        ))
    })
}

fn transport_failure(err: &reqwest::Error) -> NatixisError {
    let reason = classify_transport(WHAT, err).reason;
    // The shell closes the prompt first: a timeout here is a prompt nobody answered.
    if err.is_timeout() {
        attempt_expired(reason)
    } else {
        local_failure(reason)
    }
}

/// What the shell's refusal means for the person signing in.
async fn refusal(response: reqwest::Response) -> NatixisError {
    let status = response.status();
    let detail = read_json(response, WHAT)
        .await
        .ok()
        .and_then(|body| body["detail"].as_str().map(str::to_owned));
    let reason = format_status_message(WHAT, status, detail.as_slice());
    match status {
        // Closed, timed out, or one already open: the person can try again.
        StatusCode::GONE | StatusCode::REQUEST_TIMEOUT | StatusCode::CONFLICT => {
            attempt_expired(reason)
        }
        // This computer cannot show the prompt: trying again would not help.
        StatusCode::NOT_IMPLEMENTED => NatixisError::new(status, "MFA_TYPE_UNSUPPORTED", reason),
        // The shell refuses to sign what Natixis asks for.
        StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN => NatixisError::format_changed(reason),
        _ => local_failure(reason),
    }
}

fn attempt_expired(reason: String) -> NatixisError {
    NatixisError::new(StatusCode::GONE, "AUTH_ATTEMPT_EXPIRED", reason)
}

/// A failure between Picsou and its own shell: the bank has no part in it.
fn local_failure(reason: String) -> NatixisError {
    NatixisError::new(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR", reason)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    const KEY: &str = "shared-key-value";

    /// What Natixis sends, with and without a named transport.
    fn options() -> Options {
        serde_json::from_value(json!({
            "rpId": "idp.example",
            "challenge": "Y2hhbGxlbmdl",
            "timeout": 60000,
            "allowCredentials": [
                { "type": "public-key", "id": "Y3JlZA" },
                { "type": "public-key", "id": "a2V5", "transports": ["usb"] },
            ],
            "userVerification": "required"
        }))
        .expect("options")
    }

    /// A fake shell that gives `reply`.
    async fn shell(reply: ResponseTemplate) -> (MockServer, PasskeyBridge) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/passkey/assertion"))
            .respond_with(reply)
            .mount(&server)
            .await;
        let bridge = PasskeyBridge::new(&format!("{}/passkey", server.uri()), KEY).expect("bridge");
        (server, bridge)
    }

    async fn ask(reply: ResponseTemplate) -> (MockServer, Result<Assertion, NatixisError>) {
        let (server, bridge) = shell(reply).await;
        let answer = ask_the_shell(&bridge, &options()).await;
        (server, answer)
    }

    fn assertion() -> Value {
        json!({
            "credentialId": "Y3JlZA",
            "authenticatorData": "AQ",
            "clientDataJson": "e30",
            "signature": "Ag",
            "userHandle": "Aw",
        })
    }

    #[test]
    fn the_bridge_is_only_ever_on_this_machine() {
        for url in ["http://127.0.0.1:5000/passkey", "http://[::1]:5000/passkey"] {
            assert!(PasskeyBridge::new(url, "key").is_some(), "{url}");
        }
        for url in [
            "https://example.com/passkey",
            "https://127.0.0.1/passkey",
            "http://localhost:5000/passkey",
            "http://127.0.0.1/passkey#x",
            "http://192.168.1.10/passkey",
            "http://127.0.0.1.example.com/passkey",
            "http://user:pw@127.0.0.1/passkey",
            "http://127.0.0.1/passkey?x=1",
            "not a url",
        ] {
            assert!(PasskeyBridge::new(url, "key").is_none(), "{url}");
        }
        assert!(PasskeyBridge::new("http://127.0.0.1:5000/passkey", "").is_none());
        let padded = PasskeyBridge::new(" http://127.0.0.1:5000/passkey/ ", "key").expect("bridge");
        assert_eq!(padded.url, "http://127.0.0.1:5000/passkey/assertion");
    }

    #[test]
    fn the_bridge_never_prints_its_key() {
        let bridge =
            PasskeyBridge::new("http://127.0.0.1:5000/passkey", "very-secret-key").expect("bridge");

        assert!(!format!("{bridge:?}").contains("very-secret-key"));
    }

    #[tokio::test]
    async fn the_shell_gets_the_options_with_the_key_and_answers_the_assertion() {
        let (server, answer) = ask(ResponseTemplate::new(200).set_body_json(assertion())).await;

        let requests = server.received_requests().await.expect("requests");
        assert_eq!(requests[0].headers[API_KEY_HEADER], KEY);
        let sent: Value = serde_json::from_slice(&requests[0].body).expect("JSON");
        assert_eq!(
            sent,
            json!({
                "rpId": "idp.example",
                "challenge": "Y2hhbGxlbmdl",
                "allowCredentials": [
                    { "id": "Y3JlZA" },
                    { "id": "a2V5", "transports": ["usb"] },
                ],
                "userVerification": "required",
                "timeoutMs": 60000,
            })
        );
        let answer = answer.expect("assertion");
        assert_eq!(answer.credential_id, "Y3JlZA");
        assert_eq!(answer.authenticator_data, "AQ");
        assert_eq!(answer.client_data_json, "e30");
        assert_eq!(answer.signature, "Ag");
        assert_eq!(answer.user_handle.as_deref(), Some("Aw"));
    }

    #[tokio::test]
    async fn a_prompt_that_was_not_confirmed_can_be_tried_again() {
        for status in [410, 408, 409] {
            let (_server, answer) = ask(ResponseTemplate::new(status)).await;

            let refused = answer.err().expect("refused");
            assert_eq!(refused.code, "AUTH_ATTEMPT_EXPIRED", "{status}");
            assert_eq!(refused.status, StatusCode::GONE, "{status}");
        }
    }

    #[test]
    fn a_missing_or_null_credential_list_is_not_forwarded() {
        for options in [
            json!({ "rpId": "idp.example", "challenge": "AA" }),
            json!({ "rpId": "idp.example", "challenge": "AA", "allowCredentials": null }),
        ] {
            let options: Options = serde_json::from_value(options).expect("options");

            let sent = serde_json::to_value(options).expect("JSON");

            assert!(sent.get("allowCredentials").is_none(), "{sent}");
        }
    }

    #[tokio::test]
    async fn each_other_answer_says_where_the_fault_is() {
        for (reply, code) in [
            (ResponseTemplate::new(501), "MFA_TYPE_UNSUPPORTED"),
            (ResponseTemplate::new(400), "UPSTREAM_FORMAT_CHANGED"),
            (ResponseTemplate::new(403), "UPSTREAM_FORMAT_CHANGED"),
            (ResponseTemplate::new(401), "INTERNAL_ERROR"),
            (ResponseTemplate::new(500), "INTERNAL_ERROR"),
            (
                ResponseTemplate::new(200).set_body_string("<html>"),
                "INTERNAL_ERROR",
            ),
        ] {
            let (_server, answer) = ask(reply).await;

            let refused = answer.err().expect("refused");
            assert_eq!(refused.code, code, "{}", refused.reason);
        }
    }

    #[tokio::test]
    async fn the_log_reason_names_the_cause_but_no_assertion_value() {
        let refusal = json!({ "detail": "PASSKEY_UNAVAILABLE" });
        let (_server, answer) = ask(ResponseTemplate::new(501).set_body_json(refusal)).await;
        let reason = answer.err().expect("refused").reason;
        assert!(reason.contains("PASSKEY_UNAVAILABLE"), "{reason}");

        let partial = json!({ "signature": "secret-signature" });
        let (_server, answer) = ask(ResponseTemplate::new(200).set_body_json(partial)).await;
        let reason = answer.err().expect("refused").reason;
        assert!(reason.contains("credentialId"), "{reason}");
        assert!(!reason.contains("secret-signature"), "{reason}");

        let mut mistyped = assertion();
        mistyped["userHandle"] = json!(5);
        let (_server, answer) = ask(ResponseTemplate::new(200).set_body_json(mistyped)).await;
        let reason = answer.err().expect("refused").reason;
        assert!(reason.contains("userHandle"), "{reason}");
    }

    #[tokio::test]
    async fn a_prompt_nobody_answers_expires() {
        let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(5));
        let (_server, mut bridge) = shell(slow).await;
        bridge.timeout = Duration::from_millis(50);

        let answer = ask_the_shell(&bridge, &options()).await;

        assert_eq!(answer.err().expect("refused").code, "AUTH_ATTEMPT_EXPIRED");
    }

    #[tokio::test]
    async fn an_answer_that_stalls_halfway_expires_too() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let url = format!("http://{}/passkey", listener.local_addr().expect("address"));
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("connection");
            let _ = socket.read(&mut [0; 4096]).await.expect("request");
            let headers = b"HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\n";
            socket.write_all(headers).await.expect("headers");
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let mut bridge = PasskeyBridge::new(&url, KEY).expect("bridge");
        bridge.timeout = Duration::from_millis(500);

        let answer = ask_the_shell(&bridge, &options()).await;

        assert_eq!(answer.err().expect("refused").code, "AUTH_ATTEMPT_EXPIRED");
    }

    #[tokio::test]
    async fn a_shell_that_cannot_be_reached_is_not_the_banks_fault() {
        let bridge = PasskeyBridge::new("http://127.0.0.1:1/passkey", KEY).expect("bridge");

        let answer = ask_the_shell(&bridge, &options()).await;

        assert_eq!(answer.err().expect("refused").code, "INTERNAL_ERROR");
    }

    /// Following one would hand the key and the challenge to whatever it names.
    #[tokio::test]
    async fn a_redirect_is_never_followed() {
        let elsewhere = ResponseTemplate::new(307).insert_header("location", "/elsewhere");

        let (server, answer) = ask(elsewhere).await;

        assert_eq!(answer.err().expect("refused").code, "INTERNAL_ERROR");
        assert_eq!(server.received_requests().await.expect("requests").len(), 1);
    }
}
