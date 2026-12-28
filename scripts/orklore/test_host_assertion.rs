mod host_assertion;

use host_assertion::{evaluate, Outcome::*, REQUEST};
use std::time::Duration;

const EXPECTED: &[u8] = &[b'i', 0, 0, 0, 5];

#[test]
fn only_operands_leave_the_host() {
    assert_eq!(REQUEST, [0, 0, 0, 2, 0, 0, 0, 3]);
}

#[test]
fn correct_result_requires_complete_input_before_deadline() {
    assert_eq!(evaluate(EXPECTED, None), Unknown);
    assert_eq!(evaluate(EXPECTED, Some(Duration::from_millis(9999))), Pass);
    assert_eq!(evaluate(EXPECTED, Some(Duration::from_secs(10))), Unknown);
    assert_eq!(evaluate(EXPECTED, Some(Duration::MAX)), Unknown);
}

#[test]
fn valid_wrong_integers_are_known_failures() {
    for value in [i32::MIN, -1, 0, 6, 5 << 24, i32::MAX] {
        let mut frame = [b'i', 0, 0, 0, 0];
        frame[1..].copy_from_slice(&value.to_be_bytes());
        assert_eq!(evaluate(&frame, Some(Duration::ZERO)), Fail);
        assert_eq!(evaluate(&frame, None), Unknown);
    }
}

#[test]
fn partial_extra_or_forged_responses_are_unknown() {
    for length in 0..EXPECTED.len() {
        assert_eq!(evaluate(&EXPECTED[..length], Some(Duration::ZERO)), Unknown);
    }
    for bytes in [
        b"pass".as_slice(),
        b"5",
        b"f\0\0\0\x05",
        &[EXPECTED, EXPECTED].concat(),
        &[EXPECTED, b"\n"].concat(),
        &[0; 65],
    ] {
        assert_eq!(evaluate(bytes, Some(Duration::ZERO)), Unknown);
    }
}
