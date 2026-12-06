#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
manifest="$repo_root/crates/orkworksd/Cargo.toml"
listed="$(cargo test --locked --manifest-path "$manifest" --bin orkworksd privacy_authority::ollama_route -- --list | tr -d '\r')"
# Pin discovery AND execution on each native platform. The environment child
# probe is driven separately by its parent; never run it with ambient values.
for test_name in \
  privacy_authority::ollama_route::tests::fixed_route_rejects_noncanonical_origins_and_unknown_execution_is_explicit \
  privacy_authority::ollama_route::tests::transport_write_qualification_requires_new_binding \
  privacy_authority::ollama_route::tests::configured_proxy_is_not_qualified_as_direct \
  privacy_authority::ollama_route::tests::actual_environment_policy_does_not_ignore_configured_proxy \
  privacy_authority::ollama_route::tests::guarded_send_delivers_exact_request_when_admitted_and_preserves_lock_order \
  privacy_authority::ollama_route::tests::guarded_send_blocks_before_transmission_with_zero_receiver_hits \
  privacy_authority::ollama_route::tests::guarded_send_rechecks_outer_gate_proxy_and_grant_on_every_pending_poll \
  privacy_authority::ollama_route::tests::guarded_send_reports_maybe_transmitted_when_outer_gate_fails_after_poll \
  privacy_authority::ollama_route::tests::guarded_send_rejects_redirect_without_following_and_does_not_retry_server_errors \
  privacy_authority::ollama_route::tests::guarded_send_stops_and_discards_response_when_revoked_in_flight \
  privacy_authority::ollama_route::tests::guarded_send_enforces_output_cap_cancellation_and_timeout \
  privacy_authority::ollama_route::direct_tests::actual_http_and_tls_driver_flushes_are_admitted_on_success \
  privacy_authority::ollama_route::direct_tests::actual_http_driver_never_writes_outside_admission_or_after_denial \
  privacy_authority::ollama_route::direct_tests::actual_tls_driver_drops_buffered_ciphertext_on_revocation \
  privacy_authority::ollama_route::direct_tests::direct_tls_requires_trusted_certificate_and_exact_hostname \
  privacy_authority::ollama_route::direct_tests::direct_tls_loopback_sends_exactly_one_qualified_post \
  privacy_authority::ollama_route::direct_tests::direct_request_has_exact_origin_form_and_host_authority \
  privacy_authority::ollama_route::direct_tests::direct_connection_failure_after_request_does_not_retry; do
  printf '%s\n' "$listed" | grep -Fqx "$test_name: test"
  cargo test --locked --manifest-path "$manifest" --bin orkworksd -- --exact "$test_name" --include-ignored
done
