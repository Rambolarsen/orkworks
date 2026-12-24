use crate::terminal_status::{Profile, Reader, Status};
use sha2::{Digest, Sha256};

pub const VERSION: &str = "1.5.25";
pub const SHA256: &str = "c6b97f2ed1745ebca73357ef7299e16f65f03dc36e60a7e1a6c26121e0d6e954";
pub const SHORT: &[u8] = b"Reply only OW_PASTE_OK. Do not use any tools.";
const TAIL: &[u8] = b" OW_TAIL_3168";

#[derive(Clone, Copy)]
pub struct Arm {
    pub name: &'static str,
    pub pasted: bool,
    long: bool,
}
pub const ARMS: [Arm; 4] = [
    Arm {
        name: "legacy-short",
        pasted: false,
        long: false,
    },
    Arm {
        name: "legacy-long",
        pasted: false,
        long: true,
    },
    Arm {
        name: "paste-short",
        pasted: true,
        long: false,
    },
    Arm {
        name: "paste-long",
        pasted: true,
        long: true,
    },
];

impl Arm {
    pub fn payload(self) -> Vec<u8> {
        let mut body = SHORT.to_vec();
        if self.long {
            // One LF limits the early-submit hazard to one possible unintended
            // submission. Never automatically follow it with another Enter.
            body.push(b'\n');
            body.resize(8192 - TAIL.len(), b'x');
            body.extend_from_slice(TAIL);
        }
        body
    }
    pub fn frame(self) -> Vec<u8> {
        let body = self.payload();
        if self.pasted {
            [b"\x1b[200~".as_slice(), &body, b"\x1b[201~".as_slice()].concat()
        } else {
            body
        }
    }
}

pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub fn describe() -> serde_json::Value {
    serde_json::json!({
        "version": VERSION, "executableSha256": SHA256, "platform": "windows-x64",
        "starts": 4, "intendedTurns": 4, "perArmSeconds": 90, "totalSeconds": 480,
        "startupArgs": [], "separateEnter": true, "retries": 0,
        "arms": ARMS.map(|arm| serde_json::json!({
            "name": arm.name, "payloadBytes": arm.payload().len(),
            "payloadSha256": digest(&arm.payload()), "frameBytes": arm.frame().len(),
            "frameSha256": digest(&arm.frame()),
        }))
    })
}

// Observation is a refusal aid only; a status or paste-mode marker never
// substitutes for the human's editor/draft confirmation.
pub struct Observation {
    reader: Reader,
    marker: [u8; 8],
    pub mode: Option<bool>,
    pub mode_generation: u64,
    pub blocked: bool,
    pub failed: bool,
    pub closed: bool,
    pub working: u32,
    pub idle: u32,
    last: Option<Status>,
}

impl Default for Observation {
    fn default() -> Self {
        Self {
            reader: Reader::new(Profile::Antigravity),
            marker: [0; 8],
            mode: None,
            mode_generation: 0,
            blocked: false,
            failed: false,
            closed: false,
            working: 0,
            idle: 0,
            last: None,
        }
    }
}

impl Observation {
    pub fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.marker.rotate_left(1);
            self.marker[7] = byte;
            if &self.marker == b"\x1b[?2004h" {
                self.set_mode(true);
            } else if &self.marker == b"\x1b[?2004l" {
                self.set_mode(false);
            }
        }
        for status in self.reader.feed(bytes) {
            match status {
                Status::Working => self.working = self.working.saturating_add(1),
                Status::Idle => self.idle = self.idle.saturating_add(1),
                Status::Blocked(_) => self.blocked = true,
                Status::Failed | Status::Unknown | Status::CodexDone => self.failed = true,
            }
            self.last = Some(status);
        }
    }
    fn set_mode(&mut self, enabled: bool) {
        if self.mode != Some(enabled) {
            self.mode_generation = self.mode_generation.saturating_add(1);
            self.mode = Some(enabled);
        }
    }
    pub fn live(&self) -> bool {
        !self.blocked && !self.failed && !self.closed
    }
    pub fn draft_allowed(&self, arm: Arm) -> bool {
        self.live() && self.working == 0 && (!arm.pasted || self.mode == Some(true))
    }
    pub fn submit_allowed(&self, arm: Arm, initial_mode: Option<bool>) -> bool {
        self.draft_allowed(arm) && self.mode == initial_mode
    }
    pub fn finish_allowed(&self) -> bool {
        self.live() && self.working > 0 && self.last == Some(Status::Idle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_arms_and_payloads_have_no_cr_and_only_one_long_lf() {
        assert_eq!(ARMS.len(), 4);
        let short = ARMS[0].payload();
        let long = ARMS[1].payload();
        assert_eq!(short, ARMS[2].payload());
        assert_eq!(long, ARMS[3].payload());
        assert_eq!(long.len(), 8192);
        assert_eq!(long.iter().filter(|&&b| b == b'\n').count(), 1);
        for arm in ARMS {
            let payload = arm.payload();
            assert!(!payload.contains(&b'\r'));
            assert!(!payload.contains(&0x1b));
            let framed = arm.frame();
            if arm.pasted {
                assert!(framed.starts_with(b"\x1b[200~"));
                assert!(framed.ends_with(b"\x1b[201~"));
                assert_eq!(&framed[6..framed.len() - 6], payload);
            } else {
                assert_eq!(framed, payload);
            }
        }
    }

    #[test]
    fn observed_work_or_modal_is_never_draft_or_submit_authority() {
        let mut o = Observation::default();
        o.feed(b"\x1b[?20");
        assert!(!o.draft_allowed(ARMS[2]));
        o.feed(b"04h");
        assert!(o.draft_allowed(ARMS[2]));
        assert!(o.submit_allowed(ARMS[2], Some(true)));
        o.feed(b"\x1b]7501;state=working:app=antigravity\x07");
        assert!(!o.draft_allowed(ARMS[0]));
        assert!(!o.submit_allowed(ARMS[2], Some(true)));
    }

    #[test]
    fn disable_and_blocked_state_stop_separate_enter() {
        let mut o = Observation::default();
        o.feed(b"\x1b[?2004h\x1b[?2004l");
        assert!(!o.submit_allowed(ARMS[2], Some(true)));
        o.feed(b"\x1b[?2004h");
        o.feed(b"\x1b]7501;state=blocked:app=antigravity:kind=permission:msg=PRIVATE\x1b\\");
        assert!(!o.submit_allowed(ARMS[2], Some(true)));
        assert!(!o.finish_allowed());
    }

    #[test]
    fn mode_disable_and_reenable_changes_generation() {
        let mut o = Observation::default();
        o.feed(b"\x1b[?2004h");
        let generation = o.mode_generation;
        o.feed(b"\x1b[?2004l\x1b[?2004h");
        assert_eq!(o.mode, Some(true));
        assert_ne!(o.mode_generation, generation);
    }

    #[test]
    fn completion_needs_a_working_then_idle_observation_without_blocker() {
        let mut o = Observation::default();
        o.feed(b"\x1b]7501;state=done:app=antigravity\x07");
        assert!(!o.finish_allowed());
        o.feed(b"\x1b]7501;state=working:app=antigravity\x07");
        assert!(!o.finish_allowed());
        o.feed(b"\x1b]7501;state=done:app=antigravity\x07");
        assert!(o.finish_allowed());
    }
}
