//! Process-local startup handoff. Only the disposable test peer can create a
//! destination. Nothing here observes a native harness or grants report access.
use super::{OriginalSession, RuntimeIdentity};
use crate::taskmaster::coordinator::sha256_hex;
use tokio::{
    sync::oneshot,
    time::{timeout_at, Instant},
};

pub(in crate::session_application) struct Delivery {
    child: String,
    runtime: RuntimeIdentity,
    deadline: Instant,
    sender: oneshot::Sender<Startup>,
}

pub(super) struct Startup {
    pub(super) bytes: Vec<u8>,
    observation: oneshot::Sender<String>,
}

impl Delivery {
    pub(super) async fn confirm(self, original: &OriginalSession, bytes: Vec<u8>) -> Option<()> {
        if self.child != original.id || self.runtime != original.runtime {
            return None;
        }
        let expected = sha256_hex(&bytes);
        // The return channel belongs only to this binding attempt. The peer
        // never receives the expected digest, assignment or generation.
        let (observation, receive) = oneshot::channel();
        if Instant::now() >= self.deadline {
            return None;
        }
        self.sender.send(Startup { bytes, observation }).ok()?;
        let actual = timeout_at(self.deadline, receive).await.ok()?.ok()?;
        (Instant::now() < self.deadline && actual == expected).then_some(())
    }

    #[cfg(test)]
    pub(super) fn channel(
        child: String,
        runtime: RuntimeIdentity,
        deadline: Instant,
    ) -> (Self, oneshot::Receiver<Startup>) {
        let (sender, receiver) = oneshot::channel();
        (
            Self {
                child,
                runtime,
                deadline,
                sender,
            },
            receiver,
        )
    }
}

impl Startup {
    // Measure the receiving peer's own buffer. A dropped or late observation
    // cannot satisfy a new launch, even when the startup bytes are identical.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn observe(self) -> Option<()> {
        self.observation.send(sha256_hex(&self.bytes)).ok()
    }
}
