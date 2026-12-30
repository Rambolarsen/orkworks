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
async fn only_the_original_waiter_can_supply_a_report_observation() {
    let mut peer = simulate(|_| Some(())).await.unwrap();
    let mut other = simulate(|_| Some(())).await.unwrap();
    let _wait = peer.start_waiter();
    let _independent = other.start_waiter();
    let owner = peer.launch.1.clone().unwrap();
    let independent = other.launch.1.clone().unwrap();

    // Busy is not proof of replacement. A new observation can still qualify.
    let state = peer.state.clone();
    peer.observe_report(|mut observed| {
        let _busy = state.sessions.lock().unwrap();
        assert!(observed.parts(&owner).is_none());
        Some(())
    })
    .await
    .unwrap();
    peer.observe_report(|mut observed| {
        observed.parts(&owner)?;
        Some(())
    })
    .await
    .unwrap();

    // Keep every child, generation and runtime identifier unchanged.
    std::mem::swap(&mut peer.launch.1, &mut other.launch.1);
    peer.observe_report(|mut observed| {
        assert!(observed.parts(&owner).is_none());
        Some(())
    })
    .await
    .unwrap();
    std::mem::swap(&mut peer.launch.1, &mut other.launch.1);
    assert!(peer
        .observe_report(|_| panic!("rebound waiter"))
        .await
        .is_none());
    other
        .observe_report(|mut observed| {
            observed.parts(&independent)?;
            Some(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn replacement_or_lease_loss_during_a_report_retires_the_original_observation() {
    for at in [
        Checkpoint::Reserved,
        Checkpoint::Decided,
        Checkpoint::Installed,
    ] {
        for replace in [false, true] {
            let mut peer = simulate(|_| Some(())).await.unwrap();
            let _waiter = peer.start_waiter();
            let owner = peer.launch.1.clone().unwrap();
            let id = peer.launch.0.original.id.clone();
            let state = peer.state.clone();
            let lease = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .lease
                .clone();
            let mut installed = 0;
            let child = id.clone();
            peer.observe_report(|observed| {
                let mut observed = observed.interrupt(at, move || {
                    if replace {
                        let mut sessions = state.sessions.try_lock().unwrap();
                        sessions
                            .get_mut(&child)
                            .unwrap()
                            .runtime
                            .runtime_instance_id
                            .push('x');
                    } else {
                        state.workspace.try_lock().unwrap().as_mut().unwrap().lease = None;
                    }
                });
                assert!(observed.parts(&owner).is_some());
                let outcome = observed.install(1, &mut installed);
                if at == Checkpoint::Installed {
                    assert_eq!(outcome, Some(false));
                    assert_eq!(installed, 1);
                } else {
                    assert_eq!(outcome, None);
                    assert_eq!(installed, 0);
                }
                Some(())
            })
            .await
            .unwrap();

            if replace {
                let mut sessions = peer.state.sessions.lock().unwrap();
                sessions
                    .get_mut(&id)
                    .unwrap()
                    .runtime
                    .runtime_instance_id
                    .pop();
            } else {
                peer.state.workspace.lock().unwrap().as_mut().unwrap().lease = lease;
            }
            assert!(peer
                .observe_report(|_| panic!("retired report owner"))
                .await
                .is_none());
        }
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
