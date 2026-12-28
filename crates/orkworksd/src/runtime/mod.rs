pub(crate) mod agent_reporting;
mod claude_background;
#[cfg(test)]
mod claude_clear;
#[cfg(test)]
mod claude_comparison;
#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
pub(crate) mod claude_inventory;
#[cfg(test)]
mod claude_jobs;
mod claude_membership;
mod claude_process;
pub(crate) mod codex_approval;
pub(crate) mod codex_approval_application;
// No live hook diagnostics until owner controls and authenticated delivery qualify.
#[allow(dead_code)]
pub(crate) mod codex_diagnostics;
// Dormant until installed stream/configuration and #789 producer gates qualify.
#[allow(dead_code)]
pub(crate) mod codex_completion;
#[allow(dead_code)]
pub(crate) mod codex_completion_application;
pub(crate) mod codex_hook_report_relay;
pub(crate) mod codex_launch;
pub(crate) mod codex_native;
pub(crate) mod copilot_quota;
pub(crate) mod observed_status;
pub(crate) mod peon_runtime;
pub(crate) mod prompt_authority;
pub(crate) mod quota;
pub(crate) mod retention;
pub(crate) mod session_runtime;
pub(crate) mod terminal_color;
// The Shell fixture owns managed replies. Production qualification is empty.
#[cfg(test)]
mod terminal_color_queries;
#[cfg(all(test, unix))]
mod terminal_color_write;
#[cfg(all(test, windows))]
mod terminal_color_write_windows;
pub(crate) mod terminal_http;
mod terminal_replay_modes;
pub(crate) mod terminal_runtime;
pub(crate) mod workspace_gc;

pub(crate) mod terminal_status;
pub(crate) mod terminal_status_launch;

pub(crate) mod worktree_instructions;

// Submission accounting stays unwired; fixed fact enums are shared by the writer.
#[allow(dead_code)]
pub(crate) mod input_submission;
