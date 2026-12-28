//! Standalone OrkLore controller exercise with synthetic in-process channels only.

mod host_assertion;

use host_assertion::{evaluate, Outcome, REQUEST};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(10);
const FRAME_BYTES: usize = 5;

// Each exchange owns both endpoints. Returning drops the reply receiver,
// cancelling further sends. Only an explicit end marker is clean EOF.
fn exchange(request: SyncSender<[u8; 8]>, reply: Receiver<Option<u8>>) -> Outcome {
    let start = Instant::now();
    exchange_timed(request, reply, LIMIT, || start.elapsed())
}

fn exchange_timed(
    request: SyncSender<[u8; 8]>,
    reply: Receiver<Option<u8>>,
    budget: Duration,
    mut elapsed: impl FnMut() -> Duration,
) -> Outcome {
    if request.try_send(REQUEST).is_err() {
        return Outcome::Unknown;
    }
    drop(request);

    let mut frame = [0; FRAME_BYTES];
    let mut used = 0;
    loop {
        let remaining = budget.saturating_sub(elapsed());
        if remaining.is_zero() {
            return Outcome::Unknown;
        }
        match reply.recv_timeout(remaining) {
            Ok(Some(byte)) if used < frame.len() => {
                frame[used] = byte;
                used += 1;
            }
            Ok(None) => {
                let finished = elapsed();
                return evaluate(&frame[..used], (finished < budget).then_some(finished));
            }
            Ok(Some(_)) | Err(_) => return Outcome::Unknown,
        }
    }
}

fn main() -> Result<(), &'static str> {
    if std::env::args_os().nth(1).is_some() {
        return Err("offline self-test accepts no arguments");
    }

    let (send, requests) = sync_channel(1);
    let (peer, reply) = sync_channel(FRAME_BYTES + 1);
    for event in b"i\0\0\0\x05".iter().copied().map(Some).chain([None]) {
        peer.try_send(event).map_err(|_| "fixture setup failed")?;
    }
    if exchange(send, reply) != Outcome::Pass || requests.try_recv() != Ok(REQUEST) {
        return Err("offline synthetic self-test failed");
    }
    println!("OrkLore offline synthetic self-test passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Outcome::*;

    const CORRECT: &[u8] = b"i\0\0\0\x05";

    #[test]
    fn dispatches_only_the_operands_and_requires_clean_eof() {
        let (send, requests) = sync_channel(1);
        let (peer, reply) = sync_channel(6);
        for byte in CORRECT {
            peer.try_send(Some(*byte)).unwrap();
        }
        peer.try_send(None).unwrap();

        assert_eq!(exchange(send, reply), Pass);
        assert_eq!(requests.try_recv(), Ok([0, 0, 0, 2, 0, 0, 0, 3]));
        assert!(requests.try_recv().is_err());
    }

    fn response(bytes: &[u8], clean: bool) -> Outcome {
        let (send, _requests) = sync_channel(1);
        let (peer, reply) = sync_channel(bytes.len() + 1);
        for byte in bytes {
            peer.try_send(Some(*byte)).unwrap();
        }
        if clean {
            peer.try_send(None).unwrap();
        }
        drop(peer);
        exchange(send, reply)
    }

    #[test]
    fn only_a_complete_wrong_integer_is_a_known_failure() {
        assert_eq!(response(b"i\0\0\0\x04", true), Fail);
        assert_eq!(response(b"f\0\0\0\x05", true), Unknown);
        for length in 0..CORRECT.len() {
            assert_eq!(response(&CORRECT[..length], true), Unknown);
        }
        assert_eq!(response(CORRECT, false), Unknown);
    }

    #[test]
    fn extra_byte_or_second_frame_cancels_a_valid_prefix() {
        assert_eq!(response(&[CORRECT, b"\n"].concat(), true), Unknown);
        assert_eq!(response(&[CORRECT, CORRECT].concat(), true), Unknown);
    }

    #[test]
    fn failed_dispatch_never_credits_a_queued_answer() {
        let (send, _requests) = sync_channel(1);
        send.try_send([0; 8]).unwrap();
        let (peer, reply) = sync_channel(6);
        for byte in CORRECT {
            peer.try_send(Some(*byte)).unwrap();
        }
        peer.try_send(None).unwrap();

        assert_eq!(exchange(send, reply), Unknown);
    }

    #[test]
    fn stalled_eof_times_out_and_closes_the_channel() {
        let (send, _requests) = sync_channel(1);
        let (peer, reply) = sync_channel(6);
        for byte in CORRECT {
            peer.try_send(Some(*byte)).unwrap();
        }
        let budget = Duration::from_millis(10);
        let start = Instant::now();
        assert_eq!(
            exchange_timed(send, reply, budget, || start.elapsed()),
            Unknown
        );
        assert!(start.elapsed() >= budget);
        assert_eq!(
            peer.try_send(None),
            Err(std::sync::mpsc::TrySendError::Disconnected(None))
        );
    }

    #[test]
    fn dispatch_and_reads_share_one_deadline_including_eof() {
        let (send, _requests) = sync_channel(1);
        let (peer, reply) = sync_channel(6);
        for byte in CORRECT {
            peer.try_send(Some(*byte)).unwrap();
        }
        peer.try_send(None).unwrap();
        let mut times = [1, 2, 3, 4, 5, 9, 10].into_iter();
        assert_eq!(
            exchange_timed(send, reply, LIMIT, || Duration::from_secs(
                times.next().unwrap()
            )),
            Unknown
        );
        assert_eq!(times.next(), None);
    }
}
