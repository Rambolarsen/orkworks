//! ADR 0165: the development console receives only these fixed records.
use std::{ffi::OsString, io::Write, sync::mpsc::SyncSender};

pub(crate) enum Event {
    Working,
    Idle,
    NeedsYou,
    Unknown,
    Active,
    Conflict,
    Inactive,
}

impl Event {
    fn write(&self, out: &mut impl Write) -> std::io::Result<()> {
        let label = match self {
            Self::Working => "working",
            Self::Idle => "idle",
            Self::NeedsYou => "needs_you",
            Self::Unknown => "unknown",
            Self::Active => "jobs_active",
            Self::Conflict => "jobs_active_idle_conflict",
            Self::Inactive => "jobs_inactive",
        };
        writeln!(out, "ORKWORKSD_CLAUDE_V1={label}")
    }
}

pub(crate) fn jobs(active: bool, idle_conflict: bool) -> Event {
    match (active, idle_conflict) {
        (false, _) => Event::Inactive,
        (true, true) => Event::Conflict,
        (true, false) => Event::Active,
    }
}

fn requested(mut args: impl Iterator<Item = OsString>) -> bool {
    args.next().as_deref() == Some(std::ffi::OsStr::new("--dev-claude-status"))
        && args.next().is_none()
}

fn send(tx: &SyncSender<Event>, event: Event) {
    // A hook can hold the prompt transition lock. Never wait for console I/O.
    let _ = tx.try_send(event);
}

#[cfg(all(debug_assertions, target_os = "macos", target_arch = "aarch64"))]
static OUTPUT: std::sync::OnceLock<SyncSender<Event>> = std::sync::OnceLock::new();

#[cfg(all(debug_assertions, target_os = "macos", target_arch = "aarch64"))]
pub(crate) fn start() {
    if !requested(std::env::args_os().skip(1)) {
        return;
    }
    let (tx, rx) = std::sync::mpsc::sync_channel::<Event>(32);
    if std::thread::Builder::new()
        .name("claude-diagnostics".into())
        .spawn(move || {
            let mut out = std::io::stdout();
            for event in rx {
                if event.write(&mut out).is_err() {
                    break;
                }
            }
        })
        .is_ok()
    {
        let _ = OUTPUT.set(tx);
    }
}

#[cfg(all(debug_assertions, target_os = "macos", target_arch = "aarch64"))]
pub(crate) fn publish(event: Event) {
    if let Some(tx) = OUTPUT.get() {
        send(tx, event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_diagnostics_require_the_exact_development_argument() {
        let arg = "--dev-claude-status";
        assert!(requested([arg].into_iter().map(Into::into)));
        assert!(!requested(std::iter::empty()));
        assert!(!requested([arg, "extra"].into_iter().map(Into::into)));
        assert!(!requested(
            ["--dev-claude-status=content"].into_iter().map(Into::into)
        ));
    }

    #[test]
    fn claude_diagnostics_emit_only_closed_records() {
        use Event::*;
        for (event, label) in [
            (Working, "working"),
            (Idle, "idle"),
            (NeedsYou, "needs_you"),
            (Unknown, "unknown"),
            (jobs(false, false), "jobs_inactive"),
            (jobs(false, true), "jobs_inactive"),
            (jobs(true, false), "jobs_active"),
            (jobs(true, true), "jobs_active_idle_conflict"),
        ] {
            let mut bytes = vec![];
            event.write(&mut bytes).unwrap();
            assert_eq!(bytes, format!("ORKWORKSD_CLAUDE_V1={label}\n").as_bytes());
        }
    }

    #[test]
    fn claude_diagnostics_drop_on_full_or_disconnected_queue() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        send(&tx, Event::Working);
        send(&tx, Event::Idle);
        assert!(matches!(rx.try_recv(), Ok(Event::Working)));
        assert!(rx.try_recv().is_err());
        drop(rx);
        send(&tx, Event::Idle);
    }
}
