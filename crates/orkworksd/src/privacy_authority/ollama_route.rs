//! Non-activating qualification of a fixed Ollama HTTP route (#2174).
//! No caller sends through this owner yet. Future admission must recheck the
//! current route policy and existing workspace/provider/grant fences on every
//! request-start decision (including pending HTTP polls).
use super::Execution;
use axum::http::Uri;
use hyper_util::client::proxy::matcher::Matcher;
use reqwest::{Client, Request, Url};
use sha2::{Digest, Sha256};

// The initial direct-only policy deliberately rejects even NO_PROXY-exempt
// configurations. A configured but malformed or ambiguous proxy must not
// silently qualify as direct. Do not retain or disclose proxy values.
const PROXY_VARS: [&str; 6] = [
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
];
const TRANSPORT_VERSION: &[u8] =
    b"orkworks:ollama:post:direct:no-redirect:reqwest-retry-never:v1\0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouteError {
    InvalidEndpoint,
    ProxyUnqualified,
    Unavailable,
}

/// The exact canonical origin, fixed request target, policy fingerprint, and
/// private client are derived together. Nothing is supplied by IPC. This is
/// transport identity, not proof of where the model ultimately executes.
pub(crate) struct QualifiedRoute {
    origin: String,
    endpoint: Url,
    uri: Uri,
    fingerprint: String,
    client: Client,
}

impl QualifiedRoute {
    pub(crate) fn prepare(origin: &str) -> Result<Self, RouteError> {
        if configured_proxy() {
            return Err(RouteError::ProxyUnqualified);
        }
        let route = Self::prepare_with(origin, false, &Matcher::from_system())?;
        route.check_current()?;
        Ok(route)
    }

    fn prepare_with(origin: &str, configured: bool, matcher: &Matcher) -> Result<Self, RouteError> {
        let canonical = crate::providers::normalize_ollama_base_url(origin)
            .map_err(|_| RouteError::InvalidEndpoint)?;
        if canonical != origin {
            return Err(RouteError::InvalidEndpoint);
        }
        let endpoint = Url::parse(&format!("{canonical}/api/generate"))
            .map_err(|_| RouteError::InvalidEndpoint)?;
        let uri = endpoint
            .as_str()
            .parse::<Uri>()
            .map_err(|_| RouteError::InvalidEndpoint)?;
        check_proxy(&uri, configured, matcher)?;
        // Pin the already qualified direct route. This isn't a fallback from
        // a proxy: any configured or matching proxy was rejected above.
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| RouteError::Unavailable)?;
        let mut hash = Sha256::new();
        hash.update(TRANSPORT_VERSION);
        hash.update(endpoint.as_str().as_bytes());
        Ok(Self {
            origin: canonical,
            endpoint,
            uri,
            fingerprint: hex::encode(hash.finalize()),
            client,
        })
    }

    pub(crate) fn origin(&self) -> &str {
        &self.origin
    }

    pub(crate) fn transport_fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub(crate) fn execution(&self) -> Execution {
        // A direct application-level hop (even loopback) cannot establish
        // that inference runs on this device.
        Execution::Unknown
    }

    pub(crate) fn check_current(&self) -> Result<(), RouteError> {
        if configured_proxy() {
            return Err(RouteError::ProxyUnqualified);
        }
        self.check_proxy_policy(false, &Matcher::from_system())
    }

    fn check_proxy_policy(&self, configured: bool, matcher: &Matcher) -> Result<(), RouteError> {
        check_proxy(&self.uri, configured, matcher)
    }

    /// Construct, but do not send, the only request qualified by this owner.
    /// Keep the request private: a detached Request could be sent by a client
    /// with a different policy. Future guarded execution belongs in this owner.
    /// Lower-level pre-transmission connection recovery remains an activation
    /// qualification concern; this check does not replace live admission.
    fn build_request(&self, model: &str, prompt: &str) -> Result<Request, RouteError> {
        self.check_current()?;
        self.make_request(model, prompt)
    }

    fn make_request(&self, model: &str, prompt: &str) -> Result<Request, RouteError> {
        self.client
            .post(self.endpoint.clone())
            .json(&serde_json::json!({"model": model, "prompt": prompt, "stream": false}))
            .build()
            .map_err(|_| RouteError::Unavailable)
    }
}

fn configured_proxy() -> bool {
    PROXY_VARS
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()))
}

fn check_proxy(uri: &Uri, configured: bool, matcher: &Matcher) -> Result<(), RouteError> {
    if configured || matcher.intercept(uri).is_some() {
        Err(RouteError::ProxyUnqualified)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::privacy_authority::Execution;

    #[test]
    fn fixed_route_rejects_noncanonical_origins_and_unknown_execution_is_explicit() {
        let direct = Matcher::builder().build();
        for invalid in [
            "http://localhost:11434/",
            "http://localhost:11434/api/generate",
            "https://user:secret@localhost",
            "ftp://localhost",
            "http://localhost/?token=value",
        ] {
            assert!(matches!(
                QualifiedRoute::prepare_with(invalid, false, &direct),
                Err(RouteError::InvalidEndpoint)
            ));
        }
        let route = QualifiedRoute::prepare_with("http://127.0.0.1:11434", false, &direct).unwrap();
        assert_eq!(route.origin(), "http://127.0.0.1:11434");
        assert_eq!(route.execution(), Execution::Unknown);
        let request = route
            .make_request("synthetic-model", "synthetic prompt")
            .unwrap();
        assert_eq!(
            request.url().as_str(),
            "http://127.0.0.1:11434/api/generate"
        );
        assert_eq!(request.method(), reqwest::Method::POST);
        let body: serde_json::Value =
            serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"model": "synthetic-model", "prompt": "synthetic prompt", "stream": false})
        );
        assert_eq!(route.transport_fingerprint().len(), 64);
        let same = QualifiedRoute::prepare_with("http://127.0.0.1:11434", false, &direct).unwrap();
        let changed =
            QualifiedRoute::prepare_with("http://127.0.0.1:11435", false, &direct).unwrap();
        assert_eq!(route.transport_fingerprint(), same.transport_fingerprint());
        assert_ne!(
            route.transport_fingerprint(),
            changed.transport_fingerprint()
        );
        let tls = QualifiedRoute::prepare_with("https://127.0.0.1:11434", false, &direct).unwrap();
        assert_ne!(route.transport_fingerprint(), tls.transport_fingerprint());
    }

    #[test]
    fn configured_or_matched_proxy_is_not_qualified_as_direct() {
        let direct = Matcher::builder().build();
        let matched = Matcher::builder().all("http://127.0.0.1:8").build();
        let exempt = Matcher::builder()
            .all("http://127.0.0.1:8")
            .no("127.0.0.1")
            .build();
        for (configured, matcher) in [(true, &direct), (false, &matched), (true, &exempt)] {
            assert!(matches!(
                QualifiedRoute::prepare_with("http://127.0.0.1:11434", configured, matcher),
                Err(RouteError::ProxyUnqualified)
            ));
        }
        let route = QualifiedRoute::prepare_with("http://127.0.0.1:11434", false, &direct).unwrap();
        assert_eq!(
            route.check_proxy_policy(true, &direct),
            Err(RouteError::ProxyUnqualified)
        );
        assert_eq!(
            route.check_proxy_policy(false, &matched),
            Err(RouteError::ProxyUnqualified)
        );
        assert_eq!(route.check_proxy_policy(false, &direct), Ok(()));
    }

    #[test]
    #[ignore = "child only: controlled proxy environment, no network sends"]
    fn current_policy_probe() {
        let expected = std::env::var("ORKWORKS_QUALIFIED_ROUTE_TEST").unwrap();
        match expected.as_str() {
            "direct" => {
                let route = QualifiedRoute::prepare("http://127.0.0.1:11434").unwrap();
                let request = route
                    .build_request("synthetic-model", "synthetic prompt")
                    .unwrap();
                assert_eq!(
                    request.url().as_str(),
                    "http://127.0.0.1:11434/api/generate"
                );
            }
            "blocked" => assert!(matches!(
                QualifiedRoute::prepare("http://127.0.0.1:11434"),
                Err(RouteError::ProxyUnqualified)
            )),
            _ => panic!("unknown fixture expectation"),
        }
    }

    #[test]
    fn actual_environment_policy_does_not_ignore_configured_proxy() {
        // Each child has a controlled synthetic environment. No request is sent
        // and the running test process's proxy configuration is untouched.
        let configured_values = PROXY_VARS
            .iter()
            .copied()
            .map(|key| Some((key, "http://127.0.0.1:8")));
        for configured in std::iter::once(None)
            .chain(configured_values)
            .chain([Some(("HTTP_PROXY", "invalid proxy setting"))])
        {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command.args([
                "--exact",
                "privacy_authority::ollama_route::tests::current_policy_probe",
                "--ignored",
            ]);
            for key in PROXY_VARS {
                command.env_remove(key);
            }
            command.env_remove("NO_PROXY").env_remove("no_proxy");
            if let Some((key, value)) = configured {
                command.env(key, value);
                command.env("NO_PROXY", "*");
            }
            let output = command
                .env(
                    "ORKWORKS_QUALIFIED_ROUTE_TEST",
                    if configured.is_some() {
                        "blocked"
                    } else {
                        "direct"
                    },
                )
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "qualified route child failed for {configured:?}"
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        }
    }
}
