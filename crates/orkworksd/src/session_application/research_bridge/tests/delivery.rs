use super::super::{
    delivery::{Delivery, Startup},
    BoundLaunch,
};
use super::*;
use tokio::{
    sync::oneshot,
    time::{Duration, Instant},
};

fn peer(a: &AdmittedCreatedSession) -> (Delivery, oneshot::Receiver<Startup>) {
    let sessions = a.startup.state.sessions.lock().unwrap();
    let child = &sessions[&a.info.id];
    Delivery::channel(
        child.info.id.clone(),
        child.runtime.identity(),
        Instant::now() + Duration::from_secs(30),
    )
}

impl AdmittedCreatedSession {
    pub(super) async fn bind_with_peer(
        &mut self,
        proof: Option<ResearchPreparation>,
    ) -> Option<BoundLaunch> {
        let (delivery, child) = peer(self);
        let (launch, _) = tokio::join!(self.bind_research(proof, delivery), async {
            if let Ok(startup) = child.await {
                startup.observe().unwrap();
            }
        });
        launch
    }
}

#[tokio::test]
async fn startup_requires_a_receiving_peer() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let (mut admitted, proof) = prepared(&state).await;
    let (delivery, child) = peer(&admitted);
    drop(child);
    assert!(admitted
        .bind_research(Some(proof), delivery)
        .await
        .is_none());
    assert!(admitted.original.is_none());
}

fn golden() -> Vec<u8> {
    let prefix: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/research-prefix-components.json"
    )))
    .unwrap();
    prefix["chain"]["startup"]["declaredStartup"]
        .as_str()
        .unwrap()
        .as_bytes()
        .to_vec()
}

#[tokio::test]
async fn receiving_peer_observes_the_complete_independent_startup() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let (mut admitted, proof) = prepared(&state).await;
    let (delivery, child) = peer(&admitted);
    let (bound, ()) = tokio::join!(admitted.bind_research(Some(proof), delivery), async {
        let startup = child.await.unwrap();
        assert_eq!(startup.bytes, golden());
        startup.observe().unwrap();
    });
    assert!(bound.unwrap().current(&state).await.is_some());
}

#[tokio::test]
async fn missing_truncated_or_changed_observations_spend_the_admission() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    for change in 0..4 {
        let (mut admitted, proof) = prepared(&state).await;
        let (delivery, child) = peer(&admitted);
        let (bound, ()) = tokio::join!(admitted.bind_research(Some(proof), delivery), async {
            let mut startup = child.await.unwrap();
            match change {
                0 => return, // delivery without a reply
                1 => {
                    startup.bytes.pop();
                }
                2 => startup.bytes[0] ^= 1,
                _ => startup.bytes.push(b' '),
            }
            startup.observe().unwrap();
        });
        assert!(bound.is_none(), "change {change}");
        assert!(admitted.original.is_none());
    }
}

#[tokio::test]
async fn foreign_destinations_and_stale_owners_receive_no_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    for change in 0..3 {
        let (mut admitted, proof) = prepared(&state).await;
        let original = admitted.original.as_ref().unwrap();
        let mut id = original.id.clone();
        let mut runtime = original.runtime.clone();
        match change {
            0 => id.push('x'),
            1 => runtime.run_generation += 1,
            _ => change_codex(&state),
        }
        let (delivery, child) =
            Delivery::channel(id, runtime, Instant::now() + Duration::from_secs(30));
        assert!(admitted
            .bind_research(Some(proof), delivery)
            .await
            .is_none());
        assert!(child.await.is_err(), "leaked startup in case {change}");
        assert!(admitted.original.is_none());
    }
}

#[tokio::test]
async fn the_owner_must_survive_the_receivers_observation() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let (mut admitted, proof) = prepared(&state).await;
    let (delivery, child) = peer(&admitted);
    let id = admitted.info.id.clone();
    let (bound, ()) = tokio::join!(admitted.bind_research(Some(proof), delivery), async {
        let startup = child.await.unwrap();
        state
            .sessions
            .try_lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .resume_in_progress = true;
        startup.observe().unwrap();
    });
    assert!(bound.is_none());
    assert!(admitted.original.is_none());
}

#[tokio::test]
async fn a_cancelled_observation_cannot_confirm_an_identical_later_startup() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let (mut admitted, proof) = prepared(&state).await;
    let (delivery, child) = peer(&admitted);
    let stale = tokio::select! {
        _ = admitted.bind_research(Some(proof), delivery) => panic!("bound before observation"),
        startup = child => startup.unwrap(),
    };
    assert!(admitted.original.is_none());

    let (mut next, proof) = prepared(&state).await;
    let (delivery, child) = peer(&next);
    let (bound, ()) = tokio::join!(next.bind_research(Some(proof), delivery), async {
        let current = child.await.unwrap();
        assert_eq!(current.bytes, stale.bytes);
        assert!(stale.observe().is_none());
        drop(current);
    });
    assert!(bound.is_none());
    assert!(next.original.is_none());
}

#[tokio::test]
async fn a_silent_peer_times_out_and_cannot_reply_later() {
    let dir = tempfile::tempdir().unwrap();
    let state = adopted(dir.path());
    let (mut admitted, proof) = prepared(&state).await;
    let (delivery, child) = peer(&admitted);
    let (bound, late) = tokio::join!(admitted.bind_research(Some(proof), delivery), async {
        let startup = child.await.unwrap();
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(31)).await;
        startup
    });
    assert!(bound.is_none());
    assert!(admitted.original.is_none());
    assert!(late.observe().is_none());
}
