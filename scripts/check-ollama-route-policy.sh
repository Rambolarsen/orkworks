#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
manifest="$repo_root/crates/orkworksd/Cargo.toml"
# The strict direct HTTP/1 owner uses existing pinned packages and TLS ring /
# WebPKI features. Requalify any selected version/feature change; do not silently
# enable another writer, retry/pooling implementation, crypto or proxy policy.
graph="$(cargo tree --locked --manifest-path "$manifest" --edges features --prefix none --color never)"
selected='^(hyper|hyper-util|http-body-util|hyper-rustls|reqwest|rustls|rustls-pki-types|rustls-webpki|ring|tokio-rustls|webpki-roots) (v|feature)'
actual="$(printf '%s\n' "$graph" | tr -d '\r' | sed 's/ (\*)$//' | grep -E "$selected" | LC_ALL=C sort -u || true)"
expected="$(LC_ALL=C sort -u <<'GRAPH'
http-body-util feature "default"
http-body-util v0.1.3
hyper feature "client"
hyper feature "default"
hyper feature "http1"
hyper feature "server"
hyper v1.10.1
hyper-util feature "client"
hyper-util feature "client-legacy"
hyper-util feature "client-proxy"
hyper-util feature "default"
hyper-util feature "http1"
hyper-util feature "server"
hyper-util feature "service"
hyper-util feature "tokio"
hyper-util v0.1.20
hyper-rustls feature "http1"
hyper-rustls feature "ring"
hyper-rustls feature "tls12"
hyper-rustls feature "webpki-roots"
hyper-rustls feature "webpki-tokio"
hyper-rustls v0.27.9
reqwest feature "__rustls"
reqwest feature "__rustls-ring"
reqwest feature "__tls"
reqwest feature "json"
reqwest feature "rustls-tls"
reqwest feature "rustls-tls-webpki-roots"
reqwest feature "rustls-tls-webpki-roots-no-provider"
reqwest v0.12.28
ring feature "alloc"
ring feature "default"
ring feature "dev_urandom_fallback"
ring v0.17.14
rustls feature "ring"
rustls feature "std"
rustls feature "tls12"
rustls v0.23.46
rustls-pki-types feature "alloc"
rustls-pki-types feature "default"
rustls-pki-types feature "std"
rustls-pki-types v1.14.1
rustls-webpki feature "alloc"
rustls-webpki feature "ring"
rustls-webpki feature "std"
rustls-webpki v0.103.17
tokio-rustls feature "ring"
tokio-rustls feature "tls12"
tokio-rustls v0.26.4
webpki-roots feature "default"
webpki-roots v1.0.12
GRAPH
)"
if [[ "$actual" != "$expected" ]] || grep -Eq 'feature "(client-proxy-system|system-proxy)"' <<<"$graph"; then
  echo 'Ollama direct-route dependency policy changed; requalification required before activation.' >&2
  exit 1
fi
printf '%s\n' 'Ollama route policy: reviewed locked direct HTTP/1 and TLS graph verified'
