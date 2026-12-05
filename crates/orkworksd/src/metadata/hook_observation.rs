//! Workspace-owned external observation file. SQL never treats this as session metadata.
use super::CodexHookObservation;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
struct State {
    epoch: Arc<()>,
    busy: bool,
    integration_busy: bool,
}
pub(crate) struct Store {
    root: PathBuf,
    state: Mutex<State>,
    available: Condvar,
}
#[derive(Clone)]
pub(crate) struct Stamp {
    owner: Arc<Store>,
    epoch: Arc<()>,
}
pub(crate) enum Admission {
    Claimed(Claim),
    Busy,
    Obsolete,
}
/// Owned logical exclusion, so application guards can be dropped before file I/O.
pub(crate) struct Claim {
    owner: Arc<Store>,
    clear: bool,
}
/// One Settings action per owner; never an unbounded queue behind a file stall.
pub(crate) struct IntegrationClaim {
    owner: Arc<Store>,
}
impl Drop for IntegrationClaim {
    fn drop(&mut self) {
        self.owner.state.lock().unwrap().integration_busy = false;
    }
}
impl Store {
    pub(crate) fn new(root: &Path) -> Arc<Self> {
        Arc::new(Self {
            root: root.to_owned(),
            state: Mutex::new(State {
                epoch: Arc::new(()),
                busy: false,
                integration_busy: false,
            }),
            available: Condvar::new(),
        })
    }
    pub(crate) fn read(&self) -> Option<CodexHookObservation> {
        let data = std::fs::read_to_string(self.root.join("codex-hook-observation.json")).ok()?;
        serde_json::from_str(&data).ok()
    }

    /// Strict, nonmutating read of `codex-hook-observation.json` pinned to `lease`.
    /// Rejects busy/integration-busy owners, directory swaps, symlinks, FIFOs/non-regular
    /// files, oversize payloads (> 64 KiB), non-strict JSON, non-lowercase/malformed
    /// 64-hex fingerprints, and invalid RFC 3339 `observed_at` timestamps.
    #[allow(dead_code)]
    pub(crate) fn read_strict(
        &self,
        lease: &crate::workspace_runtime::WorkspaceLease,
    ) -> Result<CodexHookObservation, super::StrictMetadataReadError> {
        {
            let state = self.state.lock().unwrap();
            if state.busy || state.integration_busy {
                return Err(super::StrictMetadataReadError::Busy);
            }
        }
        let bytes = super::read_strict_pinned_metadata_bytes(
            &self.root,
            lease,
            "codex-hook-observation.json",
            super::STRICT_METADATA_MAX_BYTES,
        )?;
        let observation = crate::harness::definition::parse_strict_json::<CodexHookObservation>(
            &bytes,
            super::STRICT_METADATA_MAX_BYTES,
        )
        .map_err(|_| super::StrictMetadataReadError::InvalidJson)?;
        let fp_bytes = observation.fingerprint.as_bytes();
        if fp_bytes.len() != 64
            || !fp_bytes
                .iter()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(super::StrictMetadataReadError::InvalidSemantics);
        }
        if crate::workspace_runtime::parse_hook_observed_at(&observation.observed_at).is_err() {
            return Err(super::StrictMetadataReadError::InvalidSemantics);
        }
        Ok(observation)
    }
    pub(crate) fn try_integration(self: &Arc<Self>) -> Option<IntegrationClaim> {
        let mut state = self.state.lock().unwrap();
        if state.integration_busy {
            return None;
        }
        state.integration_busy = true;
        Some(IntegrationClaim {
            owner: self.clone(),
        })
    }
    pub(crate) fn stamp(self: &Arc<Self>) -> Stamp {
        Stamp {
            owner: self.clone(),
            epoch: self.state.lock().unwrap().epoch.clone(),
        }
    }
    fn claim_legacy(self: &Arc<Self>, clear: bool) -> Claim {
        let mut state = self.state.lock().unwrap();
        if clear {
            state.epoch = Arc::new(());
        }
        while state.busy {
            state = self.available.wait(state).unwrap();
        }
        // Also revoke captures made while an earlier claimed writer was draining.
        if clear {
            state.epoch = Arc::new(());
        }
        state.busy = true;
        Claim {
            owner: self.clone(),
            clear,
        }
    }
    #[cfg(test)]
    pub(crate) fn write(
        self: &Arc<Self>,
        observation: &CodexHookObservation,
    ) -> std::io::Result<()> {
        self.claim_legacy(false).write(observation)
    }
    pub(crate) fn clear(self: &Arc<Self>) -> std::io::Result<()> {
        let _claim = self.claim_legacy(true);
        #[cfg(test)]
        let _finished = testing::before_clear(&self.root);
        match std::fs::remove_file(self.root.join("codex-hook-observation.json")) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}
impl std::fmt::Debug for Stamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HookObservationStamp")
    }
}
impl Stamp {
    pub(crate) fn belongs_to(&self, owner: &Arc<Store>) -> bool {
        Arc::ptr_eq(&self.owner, owner)
    }

    /// Returns `true` iff this stamp still matches the live owner epoch and no
    /// observation write or Codex integration action is currently in flight.
    #[allow(dead_code)]
    pub(crate) fn matches_current(&self) -> bool {
        let state = self.owner.state.lock().unwrap();
        Arc::ptr_eq(&state.epoch, &self.epoch) && !state.busy && !state.integration_busy
    }

    /// Fail fast while another external effect owns this workspace file.
    pub(crate) fn try_claim(self) -> Admission {
        let mut state = self.owner.state.lock().unwrap();
        if !Arc::ptr_eq(&state.epoch, &self.epoch) {
            return Admission::Obsolete;
        }
        if state.busy {
            return Admission::Busy;
        }
        state.busy = true;
        drop(state);
        Admission::Claimed(Claim {
            owner: self.owner,
            clear: false,
        })
    }
}
impl Claim {
    pub(crate) fn write(&self, observation: &CodexHookObservation) -> std::io::Result<()> {
        if !super::valid_hook_fingerprint(&observation.fingerprint) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid hook fingerprint",
            ));
        }
        #[cfg(test)]
        let _finished = testing::before_write(&self.owner.root);
        std::fs::create_dir_all(&self.owner.root)?;
        let json = serde_json::to_string_pretty(observation)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        super::write_atomic(&self.owner.root.join("codex-hook-observation.json"), &json)
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        let mut state = self.owner.state.lock().unwrap();
        if self.clear {
            // Revoke stamps captured while clear() was still removing the file.
            state.epoch = Arc::new(());
        }
        state.busy = false;
        drop(state);
        self.owner.available.notify_all();
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::collections::HashMap;
    use std::sync::LazyLock;
    use tokio::sync::oneshot;
    type Gate = (
        oneshot::Sender<()>,
        std::sync::mpsc::Receiver<()>,
        oneshot::Sender<()>,
    );
    static GATES: LazyLock<Mutex<HashMap<PathBuf, Gate>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    static CLEAR_GATES: LazyLock<Mutex<HashMap<PathBuf, Gate>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    pub(crate) struct Pause {
        entered: Option<oneshot::Receiver<()>>,
        finished: Option<oneshot::Receiver<()>>,
        release: Option<std::sync::mpsc::Sender<()>>,
    }
    impl Pause {
        pub(crate) async fn entered(&mut self) {
            self.entered.take().unwrap().await.unwrap();
        }
        pub(crate) async fn finish(mut self) {
            let _ = self.release.take().unwrap().send(());
            self.finished.take().unwrap().await.unwrap();
        }
    }
    impl Drop for Pause {
        fn drop(&mut self) {
            if let Some(release) = self.release.take() {
                let _ = release.send(());
            }
        }
    }
    pub(crate) struct Finished(Option<oneshot::Sender<()>>);
    impl Drop for Finished {
        fn drop(&mut self) {
            if let Some(sent) = self.0.take() {
                let _ = sent.send(());
            }
        }
    }
    pub(crate) fn hold_next_write(root: PathBuf) -> Pause {
        hold_gate(&GATES, root)
    }
    pub(crate) fn hold_next_clear(root: PathBuf) -> Pause {
        hold_gate(&CLEAR_GATES, root)
    }
    fn hold_gate(gates: &LazyLock<Mutex<HashMap<PathBuf, Gate>>>, root: PathBuf) -> Pause {
        let (entered_tx, entered) = oneshot::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let (finished_tx, finished) = oneshot::channel();
        assert!(gates
            .lock()
            .unwrap()
            .insert(root, (entered_tx, release_rx, finished_tx))
            .is_none());
        Pause {
            entered: Some(entered),
            finished: Some(finished),
            release: Some(release),
        }
    }
    pub(super) fn before_write(root: &Path) -> Finished {
        enter_gate(&GATES, root)
    }
    pub(super) fn before_clear(root: &Path) -> Finished {
        enter_gate(&CLEAR_GATES, root)
    }
    fn enter_gate(gates: &LazyLock<Mutex<HashMap<PathBuf, Gate>>>, root: &Path) -> Finished {
        let gate = gates.lock().unwrap().remove(root);
        if let Some((entered, release, finished)) = gate {
            let _ = entered.send(());
            let _ = release.recv();
            Finished(Some(finished))
        } else {
            Finished(None)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sql_trust_clear_revokes_captured_work_and_follows_an_already_claimed_write() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Store::new(dir.path());
        let old = owner.stamp();
        let stamp = owner.stamp();
        let Admission::Claimed(claim) = stamp.try_claim() else {
            panic!("expected claim");
        };
        let clearing = owner.clone();
        let pending = std::thread::spawn(move || clearing.clear().unwrap());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while Arc::ptr_eq(&old.epoch, &owner.state.lock().unwrap().epoch) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(matches!(old.try_claim(), Admission::Obsolete));
        assert!(matches!(owner.stamp().try_claim(), Admission::Busy));
        claim
            .write(&CodexHookObservation {
                fingerprint: "a".repeat(64),
                observed_at: "2026-01-01T00:00:00Z".into(),
            })
            .unwrap();
        drop(claim);
        pending.join().unwrap();
        assert!(!dir.path().join("codex-hook-observation.json").exists());
        assert!(matches!(owner.stamp().try_claim(), Admission::Claimed(_)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn clear_revokes_stamps_captured_while_removal_is_in_flight() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Store::new(dir.path());
        owner
            .write(&CodexHookObservation {
                fingerprint: "a".repeat(64),
                observed_at: "2026-01-01T00:00:00Z".into(),
            })
            .unwrap();
        let mut pause = testing::hold_next_clear(dir.path().to_path_buf());
        let clearing = owner.clone();
        let pending = tokio::task::spawn_blocking(move || clearing.clear().unwrap());
        tokio::time::timeout(std::time::Duration::from_secs(5), pause.entered())
            .await
            .expect("clear did not reach removal phase");
        let during_clear = owner.stamp();
        assert!(matches!(during_clear.clone().try_claim(), Admission::Busy));
        pause.finish().await;
        pending.await.unwrap();
        assert!(
            matches!(during_clear.try_claim(), Admission::Obsolete),
            "stamp captured before clear completed must not claim after clear drops"
        );
        assert!(!dir.path().join("codex-hook-observation.json").exists());
        let Admission::Claimed(fresh) = owner.stamp().try_claim() else {
            panic!("fresh post-clear stamp must claim cleanly");
        };
        fresh
            .write(&CodexHookObservation {
                fingerprint: "b".repeat(64),
                observed_at: "2026-01-01T00:00:01Z".into(),
            })
            .unwrap();
        assert_eq!(owner.read().unwrap().fingerprint, "b".repeat(64));
    }
}
