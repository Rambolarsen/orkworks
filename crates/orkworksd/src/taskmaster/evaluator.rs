//! Deterministic workflow-improvement evaluation and background Brain refresh.
//!
//! The deterministic Peon observation evaluator lives beside the canonical
//! contract in `mod.rs` so the evaluator and serialized model cannot drift.

use crate::{session_application::SessionApplication, AppState};
use std::sync::Arc;

pub(crate) fn refresh_now(state: &Arc<AppState>) {
    SessionApplication::new(state.clone()).refresh_workflow_recommendations();
}

pub(crate) fn schedule_evaluation(state: Arc<AppState>) {
    // Workspace opening is also exposed through a synchronous application seam
    // used by tests and non-HTTP callers. There is no async scheduler to use
    // in that context; runtime-backed callers still take the normal path.
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    let (generation, workspace_id) = {
        let workspace = state.workspace.lock().unwrap();
        let Some(workspace) = workspace.as_ref() else {
            return;
        };
        (
            workspace.workflow_observations.next_evaluation_generation(),
            workspace.path.display().to_string(),
        )
    };
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        let still_current = {
            let current = state.workspace.lock().unwrap();
            current.as_ref().is_some_and(|workspace| {
                workspace.path.display().to_string() == workspace_id
                    && workspace.workflow_observations.evaluation_generation() == generation
            })
        };
        if still_current {
            let _ = tokio::task::spawn_blocking(move || {
                refresh_now(&state);
            })
            .await;
        }
    });
}

fn periodic_evaluation_interval() -> tokio::time::Interval {
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(5 * 60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    interval
}

/// A bounded background poll refreshes deterministic Peon observation
/// recommendations and triggers optional background Brain analysis when git
/// HEAD advances.
pub(crate) async fn periodic_evaluation(state: Arc<AppState>) {
    let mut interval = periodic_evaluation_interval();
    interval.tick().await;
    loop {
        interval.tick().await;
        let tick_state = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            refresh_now(&tick_state);
            crate::taskmaster::brain_analysis::spawn_background_on_git_head_change(tick_state);
        })
        .await;
    }
}

/// New captured file receipts cannot schedule against a replacement store/lease.
pub(crate) fn schedule_captured_evaluation(
    state: Arc<AppState>,
    instance: u64,
    lease: &Arc<crate::workspace_runtime::WorkspaceLease>,
) -> bool {
    let generation = {
        let workspace = state.workspace.lock().unwrap();
        let Some(ws) = workspace.as_ref() else {
            return false;
        };
        if ws.workflow_observations.instance_id() != instance
            || !ws.lease.as_ref().is_some_and(|l| Arc::ptr_eq(l, lease))
        {
            return false;
        }
        ws.workflow_observations.next_evaluation_generation()
    };
    let lease = Arc::downgrade(lease);
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        if let Some(lease) = lease.upgrade() {
            let _ = tokio::task::spawn_blocking(move || {
                SessionApplication::new(state)
                    .refresh_captured_workflow_recommendations(instance, generation, lease);
            })
            .await;
        }
    });
    true
}

#[cfg(test)]
mod interval_tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn periodic_evaluation_interval_does_not_burst_after_long_idle() {
        let mut interval = periodic_evaluation_interval();
        interval.tick().await;

        // Simulate a 1-hour idle/stall gap where 12 five-minute ticks were missed.
        tokio::time::advance(std::time::Duration::from_secs(60 * 60)).await;
        // One catch-up tick fires immediately.
        interval.tick().await;
        // The very next tick must wait for the next period, not fire immediately in a burst.
        let second_immediate =
            tokio::time::timeout(std::time::Duration::from_secs(1), interval.tick()).await;
        assert!(
            second_immediate.is_err(),
            "periodic_evaluation must not burst missed ticks after long idle"
        );
    }
}
