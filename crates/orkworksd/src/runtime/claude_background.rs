use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub(crate) struct ClaudeBackground {
    completed: Vec<u64>,
    seen: Option<(Instant, u32)>,
}

impl ClaudeBackground {
    // The footer can remain unchanged for an entire build. Bound the hold
    // if a redraw or a lost completion leaves us without a clearing signal.
    pub(crate) fn active(&self, now: Instant) -> bool {
        self.seen
            .is_some_and(|(seen, _)| now.duration_since(seen) < Duration::from_secs(30 * 60))
    }

    // A PTY read can split the footer or its ANSI sequences. Reuse the
    // existing bounded raw scan buffer only for the row spanning the read.
    pub(crate) fn observe_chunk(&mut self, previous: &str, raw: &str, now: Instant) {
        let tail = previous.rsplit(['\r', '\n']).next().unwrap_or_default();
        if tail.is_empty() || tail.len() > 1024 {
            self.observe(&crate::peon::strip_ansi_for_redraws(raw), now);
            return;
        }
        let prefix = crate::peon::strip_ansi_for_redraws(tail);
        let text = crate::peon::strip_ansi_for_redraws(&format!("{tail}{raw}"));
        let mut end = 0;
        for row in text.split_inclusive(['\r', '\n']) {
            end += row.len();
            // A cursor-only redraw may terminate an old row but cannot
            // supply new evidence for a job count or completion.
            let complete = row.ends_with(['\r', '\n']);
            let new_text = end - row.len() + row.trim_end().len() > prefix.len();
            let newly_cleared = complete
                && end > prefix.len()
                && row.trim().starts_with("⏵⏵ ")
                && footer_count(row.trim()).is_none();
            if new_text || newly_cleared {
                self.observe_row(row.trim(), complete, now);
            }
        }
    }

    pub(crate) fn observe(&mut self, text: &str, now: Instant) {
        for row in text.split_inclusive(['\r', '\n']) {
            self.observe_row(row.trim(), row.ends_with(['\r', '\n']), now);
        }
    }

    fn observe_row(&mut self, row: &str, complete: bool, now: Instant) {
        if let Some(count) = footer_count(row) {
            if !self.active(now) || count == 0 {
                self.completed.clear();
            }
            self.seen = (count > 0).then_some((now, count));
            return;
        }
        if complete && row.starts_with("⏵⏵ ") {
            self.seen = None;
            return;
        }
        let Some((_, count)) = self.seen else { return };
        let message = row.trim_start_matches('⏺').trim_start();
        let Some((name, result)) = message
            .strip_prefix("Background command \"")
            .or_else(|| message.strip_prefix("Agent \""))
            .and_then(|job| job.rsplit_once('"'))
        else {
            return;
        };
        let finished_agent = message.starts_with("Agent \"")
            && matches!(result.split_whitespace().next(), Some("finished"));
        if !finished_agent
            && !["completed", "failed", "stopped"]
                .iter()
                .any(|word| result.trim_start().starts_with(word))
        {
            return;
        }
        // Redraws can repeat notices after the footer drops to one job.
        // Keep bounded fingerprints for this wait, never terminal text.
        let mut hash = DefaultHasher::new();
        name.hash(&mut hash);
        let key = hash.finish();
        if self.completed.contains(&key) {
            return;
        }
        if count == 1 {
            self.seen = None;
        } else if self.completed.len() < 32 {
            self.completed.push(key);
        }
    }
}

fn footer_count(row: &str) -> Option<u32> {
    let (prefix, _) = row.split_once(" · ↓ to manage")?;
    let count = prefix.rsplit_once(" · ").map_or(prefix, |(_, count)| count);
    let (number, unit) = count.split_once(' ')?;
    match unit {
        "shell" | "shells" | "agent" | "agents" => number.parse().ok(),
        _ => None,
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
                work.seen = (!row.starts_with('⏵')).then_some((now, 1));
                work.observe_chunk(before, after, now);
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
    fn cursor_redraw_does_not_refresh_a_previous_footer() {
        let mut work = ClaudeBackground::default();
        let now = Instant::now();
        let footer = "1 shell · ↓ to manage";
        work.observe(footer, now);
        let redraw = "\x1b[1G\x1b[2K⏺Background command \"Build\" completed(exitcode0)\r";
        work.observe_chunk(footer, redraw, now);
        assert!(!work.active(now));
        work.observe_chunk(footer, "\x1b[1G", now);
        assert!(!work.active(now));
    }

    #[test]
    fn stale_badge_agent_finished_releases_background_hold() {
        let now = Instant::now();
        let mut work = ClaudeBackground::default();
        work.observe("1 agent · ↓ to manage", now);
        work.observe("⏺ Agent \"Compute\" finished · 2s", now);
        assert!(!work.active(now));
    }

    #[test]
    fn job_name_is_not_a_result() {
        let mut work = ClaudeBackground::default();
        let now = Instant::now();
        work.observe("1 agent · ↓ to manage", now);
        work.observe("⏺Agent \"Review failed tests\" ", now);
        assert!(work.active(now));
        work.observe("⏺Agent \"Review failed tests\" completed", now);
        assert!(!work.active(now));
    }

    #[test]
    fn split_terminator_can_clear_but_not_refresh_a_footer() {
        let now = Instant::now();
        for end in ["\r", "\x1b[1G"] {
            let mut work = ClaudeBackground::default();
            work.observe("1 shell · ↓ to manage", now);
            work.observe_chunk("⏵⏵ auto mode on", end, now);
            assert!(!work.active(now));
            work.observe_chunk("⏵⏵ auto mode on · 1 shell · ↓ to manage", end, now);
            assert!(!work.active(now));
        }
    }

    #[test]
    fn incomplete_footer_cannot_clear_work() {
        let mut work = ClaudeBackground::default();
        let now = Instant::now();
        work.observe("1 shell · ↓ to manage", now);
        work.observe("⏵⏵ auto mode on · ", now);
        assert!(work.active(now));
    }

    #[test]
    fn one_completion_cannot_clear_multiple_jobs() {
        let mut work = ClaudeBackground::default();
        let now = Instant::now();
        work.observe("2 shells · ↓ to manage", now);
        work.observe("⏺Background command \"first\" completed", now);
        assert!(work.active(now));
        work.observe("1 shell · ↓ to manage", now);
        work.observe("⏺Background command \"first\" completed", now);
        assert!(work.active(now));
        work.observe("⏺Background command \"second\" completed", now);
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
