//! Replay one synthetic Claude launch, never installed as a hook.
//! Each line pairs an ordered fixture event with an optional later
//! foreground observation. Output contains no IDs, prompt text or commands.
#[path = "../src/runtime/claude_jobs.rs"]
mod claude_jobs;
#[path = "../src/runtime/claude_membership.rs"]
mod claude_membership;

use claude_jobs::{Candidate, Jobs};
use serde::Deserialize;
use std::io::{self, BufRead, Read};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame<'a> {
    sequence: u64,
    #[serde(borrow)]
    hook: &'a serde_json::value::RawValue,
    foreground: Option<Candidate>,
}

fn replay(mut input: impl BufRead) -> Result<(), ()> {
    let mut jobs = Jobs::new("bca03a1b-a9b2-4441-b03e-14a78803b1d4");
    loop {
        let mut line = Vec::new();
        let bytes = input
            .by_ref()
            .take(262145)
            .read_until(b'\n', &mut line)
            .map_err(|_| ())?;
        if bytes == 0 {
            return Ok(());
        }
        if bytes > 262144 {
            return Err(());
        }
        let frame: Frame = serde_json::from_slice(&line).map_err(|_| ())?;
        if !jobs.observe(frame.sequence, frame.hook.get().as_bytes()) {
            return Err(());
        }
        println!(
            "{}",
            match jobs.project(frame.foreground) {
                Some(Candidate::NeedsYou) => "needs_you",
                Some(Candidate::Working) => "working",
                Some(Candidate::Idle) => "idle",
                None => "unknown",
            }
        );
    }
}

fn main() -> std::process::ExitCode {
    if replay(io::stdin().lock()).is_err() {
        eprintln!("Invalid synthetic Claude fixture");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
