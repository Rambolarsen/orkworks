//! Offline addition case. No transport, guest code, or study authority.

use std::time::Duration;

/// Two big-endian signed 32-bit operands. The expected value stays local.
pub const REQUEST: [u8; 8] = [0, 0, 0, 2, 0, 0, 0, 3];

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    Fail,
    Unknown,
}

/// Evaluate the entire response, never a prefix. Only the host may supply
/// elapsed time from dispatch through clean EOF. Use None for any interruption.
pub fn evaluate(response: &[u8], elapsed_at_eof: Option<Duration>) -> Outcome {
    match (response, elapsed_at_eof) {
        ([b'i', a, b, c, d], Some(elapsed)) if elapsed < Duration::from_secs(10) => {
            if i32::from_be_bytes([*a, *b, *c, *d]) == 5 {
                Outcome::Pass
            } else {
                Outcome::Fail
            }
        }
        _ => Outcome::Unknown,
    }
}
