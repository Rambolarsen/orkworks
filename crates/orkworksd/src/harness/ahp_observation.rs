//! Synthetic-only model of the pinned AHP 1.1.0 root catalogue. The parent module
//! includes this file only in test builds; it has no network transport or path opener.

use serde::Deserialize;
use serde_json::{json, value::RawValue, Value};
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

const ROOT: &str = "ahp-root://";
const VERSION: &str = "1.1.0";
const MAX_FRAME: usize = 1024 * 1024;
const MAX_ROWS: usize = 256;
const MAX_RESOURCE: usize = 1024;
const MAX_DIRECTORY: usize = 4096;
const DEADLINE_MS: u64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attention {
    Working,
    NeedsYou,
    None,
}

impl Attention {
    fn from_status(status: u32) -> Option<Self> {
        match status & 24 {
            0 => Some(Self::None),
            8 => Some(Self::Working),
            24 => Some(Self::NeedsYou),
            _ => None,
        }
    }
}

struct Scope {
    host: String,
    workspace: String,
    verified_uris: BTreeSet<String>,
}

impl Scope {
    // Only the trusted synthetic mapping is accepted here. A future native
    // directory verifier must be qualified separately.
    fn new(host: &str, workspace: &str, verified_uris: &[&str]) -> Option<Self> {
        if host.is_empty()
            || workspace.is_empty()
            || verified_uris.is_empty()
            || verified_uris.len() > MAX_ROWS
            || !verified_uris.iter().all(|uri| local_file_uri(uri))
        {
            return None;
        }
        Some(Self {
            host: host.to_owned(),
            workspace: workspace.to_owned(),
            verified_uris: verified_uris.iter().map(|uri| (*uri).to_owned()).collect(),
        })
    }
}

fn valid_uri_text(uri: &str) -> bool {
    if uri
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return false;
    }
    let mut bytes = uri.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%'
            && !(bytes.next().is_some_and(|b| b.is_ascii_hexdigit())
                && bytes.next().is_some_and(|b| b.is_ascii_hexdigit()))
        {
            return false;
        }
    }
    true
}

fn local_file_uri(uri: &str) -> bool {
    // The pinned scope is a Windows local drive, not a UNC or remote path.
    let Some(path) = uri.strip_prefix("file://") else {
        return false;
    };
    let bytes = path.as_bytes();
    uri.len() <= MAX_DIRECTORY
        && bytes.len() >= 4
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2..4] == *b":/"
        && valid_uri_text(uri)
        && Url::parse(uri).is_ok_and(|u| {
            u.scheme() == "file"
                && !u.has_host()
                && u.path() == path
                && u.query().is_none()
                && u.fragment().is_none()
        })
}

fn valid_resource(resource: &str) -> bool {
    let Some(path) = resource.strip_prefix("ahp-session:") else {
        return false;
    };
    resource.len() <= MAX_RESOURCE
        && path.starts_with('/')
        && !path.starts_with("//")
        && path.len() > 1
        && valid_uri_text(resource)
        && Url::parse(resource).is_ok_and(|u| {
            u.scheme() == "ahp-session"
                && !u.has_host()
                && u.path() == path
                && u.query().is_none()
                && u.fragment().is_none()
        })
}

// Serde-derived structs also accept sequences. Protocol records are objects,
// not positional arrays; the shape guard retains serde's duplicate-field checks.
fn decode_object<'a, T: Deserialize<'a>>(raw: &'a str) -> Option<T> {
    if !raw.trim_start().starts_with('{') {
        return None;
    }
    serde_json::from_str(raw).ok()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply<'a> {
    jsonrpc: &'a str,
    id: u64,
    #[serde(borrow)]
    result: &'a RawValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Notification<'a> {
    jsonrpc: &'a str,
    method: &'a str,
    #[serde(borrow)]
    params: &'a RawValue,
}

#[derive(Deserialize)]
struct RootParams<'a> {
    channel: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Initialization<'a> {
    protocol_version: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalogue<'a> {
    #[serde(borrow)]
    items: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    resource: String,
    provider: String,
    status: u32,
    working_directories: Option<Vec<String>>,
}

type View = BTreeMap<String, Attention>;

fn project(scope: &Scope, raw: &RawValue) -> Option<View> {
    let catalogue: Catalogue<'_> = decode_object(raw.get())?;
    if catalogue.items.len() > MAX_ROWS {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut view = BTreeMap::new();
    for item in catalogue.items {
        let row: Summary = decode_object(item.get())?;
        if !valid_resource(&row.resource) || !seen.insert(row.resource.clone()) {
            return None;
        }
        let attention = Attention::from_status(row.status)?;
        let Some(dirs) = &row.working_directories else {
            continue;
        };
        if dirs.iter().any(|uri| uri.len() > MAX_DIRECTORY) {
            return None;
        }
        if row.provider == "copilot" && dirs.len() == 1 && scope.verified_uris.contains(&dirs[0]) {
            view.insert(row.resource, attention);
        }
    }
    Some(view)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Disconnected,
    Initializing,
    Ready,
}

struct Pending {
    id: u64,
    start_ms: u64,
}

struct Observer {
    scope: Scope,
    generation: u64,
    next_id: u64,
    phase: Phase,
    pending: Option<Pending>,
    view: Option<View>,
}

impl Observer {
    fn new(scope: Scope) -> Self {
        Self {
            scope,
            generation: 0,
            next_id: 0,
            phase: Phase::Disconnected,
            pending: None,
            view: None,
        }
    }

    fn select(&mut self, scope: Scope) {
        self.disconnect();
        self.scope = scope;
    }

    fn connect(&mut self, now_ms: u64) -> Option<(u64, Value)> {
        self.disconnect();
        self.generation = self.generation.checked_add(1)?;
        let id = self.begin_request(now_ms)?;
        self.phase = Phase::Initializing;
        Some((
            self.generation,
            json!({"jsonrpc":"2.0","id":id,"method":"initialize",
                "params":{"channel":ROOT,"protocolVersions":[VERSION],
                "clientId":"synthetic-read-only-observer","initialSubscriptions":[ROOT]}}),
        ))
    }

    fn list(&mut self, now_ms: u64) -> Option<Value> {
        self.expire(now_ms);
        if self.phase != Phase::Ready {
            return None;
        }
        let id = self.begin_request(now_ms)?;
        self.view = None;
        Some(json!({"jsonrpc":"2.0","id":id,"method":"listSessions","params":{"channel":ROOT}}))
    }

    fn begin_request(&mut self, now_ms: u64) -> Option<u64> {
        if self.pending.is_some() {
            return None;
        }
        self.next_id = self.next_id.checked_add(1)?;
        self.pending = Some(Pending {
            id: self.next_id,
            start_ms: now_ms,
        });
        Some(self.next_id)
    }

    fn receive(&mut self, generation: u64, now_ms: u64, frame: &[u8]) {
        if generation != self.generation || self.phase == Phase::Disconnected {
            return;
        }
        self.expire(now_ms);
        if self.phase == Phase::Disconnected {
            return;
        }
        if frame.len() > MAX_FRAME {
            self.invalidate();
            return;
        }
        let Ok(frame) = std::str::from_utf8(frame) else {
            self.invalidate();
            return;
        };
        if let Some(reply) = decode_object::<Reply<'_>>(frame) {
            self.accept_reply(reply);
        } else if let Some(notification) = decode_object::<Notification<'_>>(frame) {
            let root_change = notification.jsonrpc == "2.0"
                && decode_object::<RootParams<'_>>(notification.params.get())
                    .is_some_and(|params| params.channel == ROOT)
                && matches!(
                    notification.method,
                    "root/sessionAdded" | "root/sessionRemoved" | "root/sessionSummaryChanged"
                );
            if self.phase == Phase::Ready || !root_change {
                // No partial row merge or retained notification queue. Retire
                // the in-flight request so even its otherwise valid reply
                // cannot restore a view.
                self.invalidate();
            }
        } else {
            // Includes reverse requests, error responses and malformed frames.
            // No response is generated for any inbound request.
            self.invalidate();
        }
    }

    fn accept_reply(&mut self, reply: Reply<'_>) {
        if reply.jsonrpc != "2.0" {
            self.invalidate();
            return;
        }
        if !self.pending.as_ref().is_some_and(|p| p.id == reply.id) {
            return;
        }
        self.pending = None;
        if self.phase == Phase::Initializing {
            let accepted = decode_object::<Initialization<'_>>(reply.result.get())
                .is_some_and(|init| init.protocol_version == VERSION);
            self.phase = if accepted {
                Phase::Ready
            } else {
                Phase::Disconnected
            };
        } else {
            self.view = project(&self.scope, reply.result);
        }
    }

    fn expire(&mut self, now_ms: u64) {
        if self.pending.as_ref().is_some_and(|p| {
            !now_ms
                .checked_sub(p.start_ms)
                .is_some_and(|elapsed| elapsed < DEADLINE_MS)
        }) {
            self.invalidate();
        }
    }

    fn invalidate(&mut self) {
        self.pending = None;
        self.view = None;
        if self.phase == Phase::Initializing {
            self.phase = Phase::Disconnected;
        }
    }

    fn disconnect(&mut self) {
        self.phase = Phase::Disconnected;
        self.invalidate();
    }

    fn close(&mut self) -> Option<Value> {
        let message = (self.phase == Phase::Ready)
            .then(|| json!({"jsonrpc":"2.0","method":"unsubscribe","params":{"channel":ROOT}}));
        self.disconnect();
        message
    }

    fn view(&self) -> Option<(&str, &str, &View)> {
        Some((&self.scope.host, &self.scope.workspace, self.view.as_ref()?))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod transport;
