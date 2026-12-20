use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct ClaudeBackground {
    seen: Option<Instant>,
}

impl ClaudeBackground {
    // The footer can remain unchanged for an entire build. Bound the hold
    // if a redraw or a lost completion leaves us without a clearing signal.
    pub(crate) fn active(&self, now: Instant) -> bool {
        self.seen
            .is_some_and(|seen| now.duration_since(seen) < Duration::from_secs(30 * 60))
    }

    // A PTY read can split the footer or its ANSI sequences. Reuse the
    // existing bounded raw scan buffer only for the row spanning the read.
    pub(crate) fn observe_chunk(
        &mut self,
        previous: &str,
        raw: &str,
        stripped: &str,
        now: Instant,
    ) {
        let tail = previous.rsplit(['\r', '\n']).next().unwrap_or_default();
        if !tail.is_empty() && !raw.starts_with(['\r', '\n']) {
            let first = raw.split(['\r', '\n']).next().unwrap_or_default();
            if tail.len() + first.len() <= 1024 {
                let row = crate::peon::strip_ansi(&format!("{tail}{first}"));
                self.observe(&row, now);
                if let Some(index) = stripped.find(['\r', '\n']) {
                    self.observe(&stripped[index..], now);
                }
                return;
            }
        }
        self.observe(stripped, now);
    }

    pub(crate) fn observe(&mut self, text: &str, now: Instant) {
        for row in text.split(['\r', '\n']).map(str::trim) {
            if let Some((prefix, _)) = row.split_once(" · ↓ to manage") {
                let count = prefix.rsplit_once(" · ").map_or(prefix, |(_, count)| count);
                let mut words = count.split_whitespace().rev();
                if matches!(words.next(), Some("shell" | "shells" | "agent" | "agents"))
                    && words
                        .next()
                        .and_then(|n| n.parse::<u32>().ok())
                        .is_some_and(|n| n > 0)
                    && words.next().is_none()
                {
                    self.seen = Some(now);
                    continue;
                }
            }
            let message = row.trim_start_matches('⏺').trim_start();
            if row.starts_with("⏵⏵ ")
                || (message.starts_with("Background command ") || message.starts_with("Agent \""))
                    && ["completed", "failed", "stopped"]
                        .iter()
                        .any(|s| message.contains(s))
            {
                self.seen = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_split_ansi_footer_and_completion() {
        let mut work = ClaudeBackground::default();
        let now = Instant::now();
        for row in [
            "⏵⏵ auto mode on · 1 shell\x1b[39m · ↓ to manage",
            "⏺Background command \"Build\" completed(exitcode0)",
        ] {
            for (i, _) in row.char_indices() {
                let (before, after) = row.split_at(i);
                work.seen = (!row.starts_with('⏵')).then_some(now);
                work.observe_chunk(before, after, &crate::peon::strip_ansi(after), now);
                assert_eq!(work.active(now), row.starts_with('⏵'));
            }
        }
    }

    #[test]
    fn preserves_quiet_build_until_completion() {
        let mut work = ClaudeBackground::default();
        let now = Instant::now();
        work.observe("\r⏵⏵ auto mode on · 1 shell · ↓ to manage\r", now);
        work.observe("✻Worked for 7s · done 8:28 AM", now);
        assert!(work.active(now + Duration::from_secs(600)));
        work.observe("⏺Background command \"Build\" completed(exitcode0)", now);
        assert!(!work.active(now));
    }

    #[test]
    fn agents_expire_and_newer_footer_wins() {
        let mut work = ClaudeBackground::default();
        let now = Instant::now();
        work.observe(
            "Example: 1 shell · ↓ to manage\rRan 2 shell commands\r0 agents · ↓ to manage",
            now,
        );
        assert!(!work.active(now));
        work.observe("2 agents · ↓ to manage", now);
        assert!(work.active(now));
        assert!(!work.active(now + Duration::from_secs(3600)));
        work.observe("1 agent · ↓ to manage\r⏵⏵ auto mode on\r", now);
        assert!(!work.active(now));
    }
}
