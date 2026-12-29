use super::super::tests::delivered;
use super::*;

#[tokio::test]
async fn every_report_observation_requires_the_original_live_runtime() {
    for first in [true, false] {
        let mut peer = simulate(|_| Some(())).await.unwrap();
        if !first {
            peer.observe_report(|_| Some(())).await.unwrap();
        }
        let id = peer.launch.0.original.id.clone();
        peer.state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .runtime
            .runtime_instance_id
            .push('x');
        assert!(peer
            .observe_report(|_| panic!("replaced runtime"))
            .await
            .is_none());
        peer.state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .runtime
            .runtime_instance_id
            .pop();
        assert!(peer
            .observe_report(|_| panic!("retired observation"))
            .await
            .is_none());
    }
}

#[tokio::test]
async fn a_start_before_intent_or_a_refused_intent_cannot_arm_confirmation() {
    let (_root, state, _admitted, launch) = delivered().await;
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&launch.original.id)
        .unwrap()
        .runtime
        .mark_startup_spawned();
    assert!(launch
        .record_intent(&state, |_| panic!("already spawned"))
        .await
        .is_none());

    let (_root, state, _admitted, launch) = delivered().await;
    let mut reviewed = false;
    assert!(launch
        .record_intent(&state, |_| {
            reviewed = true;
            None
        })
        .await
        .is_none());
    assert!(reviewed);
}

#[tokio::test]
async fn a_start_must_match_the_original_child_runtime_and_fresh_generation() {
    let changes: &[fn(&mut Spawned)] = &[
        |s| s.child.push('x'),
        |s| s.runtime.runtime_instance_id.push('x'),
        |s| s.runtime.run_generation += 1,
        |s| s.generation = "0".repeat(64),
    ];
    for change in changes {
        let (_root, state, _admitted, launch) = delivered().await;
        let pending = launch.record_intent(&state, |_| Some(())).await.unwrap();
        let mut spawned = pending.simulate_spawn(&state);
        change(&mut spawned);
        assert!(pending
            .confirm(&state, spawned, |_| panic!("wrong start"))
            .await
            .is_none());
    }
}

#[tokio::test]
async fn a_matching_start_cannot_replace_the_current_owner_or_spawn_check() {
    for lost in 0..4 {
        let (_root, state, _admitted, launch) = delivered().await;
        let pending = launch.record_intent(&state, |_| Some(())).await.unwrap();
        let original = &pending.0.original;
        let spawned = if lost == 0 {
            Spawned {
                child: original.id.clone(),
                runtime: original.runtime.clone(),
                generation: pending.0.generation.clone(),
            }
        } else {
            let spawned = pending.simulate_spawn(&state);
            match lost {
                1 => state
                    .sessions
                    .lock()
                    .unwrap()
                    .get_mut(&original.id)
                    .unwrap()
                    .runtime
                    .runtime_instance_id
                    .push('x'),
                2 => {
                    state
                        .sessions
                        .lock()
                        .unwrap()
                        .get_mut(&original.id)
                        .unwrap()
                        .resume_in_progress = true
                }
                _ => state.workspace.lock().unwrap().as_mut().unwrap().lease = None,
            }
            spawned
        };
        assert!(pending
            .confirm(&state, spawned, |_| panic!("stale start"))
            .await
            .is_none());
    }
}
