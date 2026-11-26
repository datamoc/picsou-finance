//! Asks the desktop shell for a passkey assertion.
//!
//! Natixis hands out a WebAuthn challenge and the desktop shell has the operating system sign it:
//! the person confirms in the system prompt. A server has no way to show that prompt, so a
//! [`PasskeyBridge`] only ever points at this machine.

// The sign-in that calls this is not there yet; `expect` fails the build until this line goes.
#![cfg_attr(not(test), expect(dead_code))]

use std::time::Duration;

use http::StatusCode;
use serde::{Deserialize, Serialize};
use url::Url;

use super::contract::NatixisError;
use super::{classify_transport, read_json};

/// The longest the shell keeps the system prompt open.
const MAX_PROMPT: Duration = Duration::from_secs(120);
/// The shell answers within [`MAX_PROMPT`]; the margin covers the prompt opening and closing.
const BRIDGE_TIMEOUT: Duration = Duration::from_secs(135);
const API_KEY_HEADER: &str = "X-Picsou-Sidecar-Key";

/// The desktop shell's loopback route that asks the operating system for an assertion.
#[derive(Clone)]
pub struct PasskeyBridge {
    url: String,
    key: String,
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
        (is_local_http(url) && !key.is_empty()).then(|| Self {
            url: format!("{}/assertion", url.trim_end_matches('/')),
            key: key.to_owned(),
        })
    }
}

/// Plain HTTP on this machine, with no credentials, query or fragment.
fn is_local_http(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let loopback = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        None => false,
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
    #[serde(default)]
    allow_credentials: Vec<AllowedCredential>,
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
        .timeout(BRIDGE_TIMEOUT)
        .build()
        .map_err(|_| NatixisError::unavailable("failed to build the passkey client"))?;
    let response = client
        .post(&bridge.url)
        .header(API_KEY_HEADER, &bridge.key)
        .json(options)
        .send()
        .await
        .map_err(|err| classify_transport("passkey prompt", &err))?;
    let status = response.status();
    // Closed, timed out, or one already open: the person can try again.
    if matches!(
        status,
        StatusCode::GONE | StatusCode::REQUEST_TIMEOUT | StatusCode::CONFLICT
    ) {
        return Err(NatixisError::new(
            StatusCode::GONE,
            "AUTH_ATTEMPT_EXPIRED",
            format!("passkey prompt answered {}", status.as_u16()),
        ));
    }
    if status != StatusCode::OK {
        return Err(NatixisError::unavailable(format!(
            "passkey prompt answered {}",
            status.as_u16()
        )));
    }
    let body = read_json(response, "passkey prompt").await?;
    serde_json::from_value(body)
        .map_err(|_| NatixisError::unavailable("the passkey answer has an unexpected shape"))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    const KEY: &str = "shared-key-value";

    /// What Natixis sends, with a credential that names no transport.
    fn options() -> Options {
        serde_json::from_value(json!({
            "rpId": "idp.example",
            "challenge": "Y2hhbGxlbmdl",
            "timeout": 60000,
            "allowCredentials": [{ "type": "public-key", "id": "Y3JlZA" }],
            "userVerification": "required"
        }))
        .expect("options")
    }

    /// Asks a fake shell that gives `reply`.
    async fn ask(reply: ResponseTemplate) -> (MockServer, Result<Assertion, NatixisError>) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/passkey/assertion"))
            .respond_with(reply)
            .mount(&server)
            .await;
        let bridge = PasskeyBridge::new(&format!("{}/passkey", server.uri()), KEY).expect("bridge");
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
        for url in [
            "http://127.0.0.1:5000/passkey",
            "http://localhost:5000/passkey",
            "http://[::1]:5000/passkey",
        ] {
            assert!(PasskeyBridge::new(url, "key").is_some(), "{url}");
        }
        for url in [
            "https://example.com/passkey",
            "http://192.168.1.10/passkey",
            "http://127.0.0.1.example.com/passkey",
            "http://user:pw@127.0.0.1/passkey",
            "http://127.0.0.1/passkey?x=1",
            "not a url",
        ] {
            assert!(PasskeyBridge::new(url, "key").is_none(), "{url}");
        }
        assert!(PasskeyBridge::new("http://127.0.0.1:5000/passkey", "").is_none());
    }

    #[test]
    fn the_bridge_never_prints_its_key() {
        let bridge =
            PasskeyBridge::new("http://127.0.0.1:5000/passkey", "very-secret-key").expect("bridge");

        assert!(!format!("{bridge:?}").contains("very-secret-key"));
    }

    #[test]
    fn the_bridge_waits_longer_than_the_prompt_stays_open() {
        assert!(BRIDGE_TIMEOUT > MAX_PROMPT);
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
                "allowCredentials": [{ "id": "Y3JlZA" }],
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

    #[tokio::test]
    async fn any_other_answer_is_unavailable() {
        for reply in [
            ResponseTemplate::new(401),
            ResponseTemplate::new(500),
            ResponseTemplate::new(501),
            ResponseTemplate::new(200).set_body_json(json!({ "signature": "Ag" })),
        ] {
            let (_server, answer) = ask(reply).await;

            assert_eq!(answer.err().expect("refused").code, "UPSTREAM_UNAVAILABLE");
        }
    }

    /// Following one would hand the key and the challenge to whatever it names.
    #[tokio::test]
    async fn a_redirect_is_never_followed() {
        let elsewhere = ResponseTemplate::new(307).insert_header("location", "/elsewhere");

        let (server, answer) = ask(elsewhere).await;

        assert_eq!(answer.err().expect("refused").code, "UPSTREAM_UNAVAILABLE");
        assert_eq!(server.received_requests().await.expect("requests").len(), 1);
    }
}
