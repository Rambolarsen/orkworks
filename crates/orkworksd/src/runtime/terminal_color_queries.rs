//! Recognition over original PTY output for the fixed OSC reply contract.
//! The scanner retains no output and cannot decide to write to the PTY.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ColorQuery {
    Foreground,
    Background,
}

#[derive(Default)]
pub(super) struct ColorQueries {
    state: State,
    utf8: [u8; 4],
    utf8_len: usize,
    uncertain: bool,
}

#[derive(Default)]
enum State {
    #[default]
    Ground,
    Escape {
        from_ground: bool,
    },
    EscapeIntermediate,
    Csi,
    ControlString,
    Osc(Osc),
    OscEscape(Option<ColorQuery>),
}

struct Osc {
    from_ground: bool,
    id: Option<u16>,
    reading_id: bool,
    raw_prefix: [u8; 4],
    raw_len: usize,
}

impl Osc {
    fn new(from_ground: bool) -> Self {
        Self {
            from_ground,
            id: Some(0),
            reading_id: true,
            raw_prefix: [0; 4],
            raw_len: 0,
        }
    }

    fn put(&mut self, byte: u8) {
        if let Some(slot) = self.raw_prefix.get_mut(self.raw_len) {
            *slot = byte;
        }
        self.raw_len = (self.raw_len + 1).min(self.raw_prefix.len() + 1);
        // xterm ignores these controls in an OSC identifier. They still rule
        // out a byte-exact query even when they leave the effective ID intact.
        if !self.reading_id || byte < 0x20 {
            return;
        }
        if byte == b';' {
            self.reading_id = false;
        } else if byte.is_ascii_digit() {
            self.id = self
                .id
                .and_then(|id| id.checked_mul(10)?.checked_add(u16::from(byte - b'0')));
        } else {
            self.id = None;
        }
    }

    fn exact_query(&self) -> Option<ColorQuery> {
        if self.raw_len != self.raw_prefix.len() {
            return None;
        }
        match &self.raw_prefix {
            b"10;?" => Some(ColorQuery::Foreground),
            b"11;?" => Some(ColorQuery::Background),
            _ => None,
        }
    }

    fn could_change_colors(&self) -> bool {
        self.exact_query().is_none() && matches!(self.id, None | Some(10 | 11 | 110 | 111))
    }
}

impl ColorQueries {
    pub(super) fn advance(&mut self, bytes: &[u8], mut on_query: impl FnMut(ColorQuery)) {
        for &byte in bytes {
            if self.uncertain {
                break;
            }
            if self.utf8_len > 0 && byte & 0xc0 != 0x80 {
                self.invalid_utf8();
                if self.uncertain {
                    break;
                }
            }
            if byte.is_ascii() {
                self.ascii_or_data(byte, &mut on_query);
            } else if self.utf8_len == 0 && !(0xc2..=0xf4).contains(&byte) {
                self.invalid_utf8();
            } else {
                self.utf8[self.utf8_len] = byte;
                self.utf8_len += 1;
                match std::str::from_utf8(&self.utf8[..self.utf8_len]) {
                    Ok(text) => {
                        let codepoint = text.chars().next().expect("decoded one UTF-8 character");
                        self.utf8_len = 0;
                        self.non_ascii(codepoint, &mut on_query);
                    }
                    Err(error) if error.error_len().is_none() => {}
                    Err(_) => self.invalid_utf8(),
                }
            }
        }
    }

    pub(super) fn colors_known(&self) -> bool {
        !self.uncertain
    }

    fn finish_osc(&mut self, osc: Osc) -> Option<ColorQuery> {
        self.uncertain |= osc.could_change_colors();
        osc.exact_query().filter(|_| osc.from_ground)
    }

    fn invalid_utf8(&mut self) {
        self.utf8_len = 0;
        // The renderer can discard a malformed byte. Inside a control
        // sequence that can join bytes into a setter or reset.
        self.uncertain |= !matches!(self.state, State::Ground);
    }

    fn non_ascii(&mut self, codepoint: char, on_query: &mut impl FnMut(ColorQuery)) {
        // xterm decodes C1 controls from UTF-8 and discards the BOM.
        match codepoint {
            '\u{80}'..='\u{9f}' => self.c1(codepoint as u8),
            '\u{feff}' => self.uncertain |= !matches!(self.state, State::Ground),
            _ if matches!(
                self.state,
                State::Ground | State::ControlString | State::Osc(_)
            ) =>
            {
                self.ascii_or_data(0xff, on_query);
            }
            _ => self.uncertain = true,
        }
    }

    fn c1(&mut self, byte: u8) {
        let previous = std::mem::take(&mut self.state);
        if let State::Osc(osc) = previous {
            self.uncertain |= osc.could_change_colors();
        }
        self.state = match byte {
            0x9b => State::Csi,
            0x90 | 0x98 | 0x9e | 0x9f => State::ControlString,
            0x9d => State::Osc(Osc::new(false)),
            _ => State::Ground,
        };
    }

    fn ascii_or_data(&mut self, byte: u8, on_query: &mut impl FnMut(ColorQuery)) {
        let state = std::mem::take(&mut self.state);
        if matches!(byte, 0x18 | 0x1a) {
            // CAN and SUB end an OSC without committing its payload.
            return;
        }
        self.state = match (state, byte) {
            (State::Osc(osc), 0x07) => {
                if let Some(query) = self.finish_osc(osc) {
                    on_query(query);
                }
                State::Ground
            }
            (State::Osc(osc), 0x1b) => State::OscEscape(self.finish_osc(osc)),
            (State::OscEscape(query), b'\\') => {
                if let Some(query) = query {
                    on_query(query);
                }
                State::Ground
            }
            (State::Osc(mut osc), _) => {
                osc.put(byte);
                State::Osc(osc)
            }
            (State::Ground, 0x1b) => State::Escape { from_ground: true },
            (_, 0x1b) => State::Escape { from_ground: false },
            (State::OscEscape(_), _) => Self::escape(false, byte),
            (State::Escape { from_ground }, _) => Self::escape(from_ground, byte),
            (State::EscapeIntermediate, 0..=0x2f | 0x7f) => State::EscapeIntermediate,
            (State::Csi, 0..=0x3f | 0x7f) => State::Csi,
            (State::ControlString, _) => State::ControlString,
            _ => State::Ground,
        };
    }

    fn escape(from_ground: bool, byte: u8) -> State {
        match byte {
            b']' => State::Osc(Osc::new(from_ground)),
            b'[' => State::Csi,
            b'P' | b'X' | b'^' | b'_' => State::ControlString,
            0..=0x1f | 0x7f => State::Escape { from_ground: false },
            0x20..=0x2f => State::EscapeIntermediate,
            _ => State::Ground,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(scanner: &mut ColorQueries, chunks: &[&[u8]]) -> Vec<ColorQuery> {
        let mut queries = Vec::new();
        for chunk in chunks {
            scanner.advance(chunk, |query| queries.push(query));
        }
        queries
    }

    #[test]
    fn exact_queries_survive_each_split_and_identical_queries_are_independent() {
        for (bytes, expected) in [
            (b"\x1b]10;?\x07".as_slice(), ColorQuery::Foreground),
            (b"\x1b]10;?\x1b\\".as_slice(), ColorQuery::Foreground),
            (b"\x1b]11;?\x07".as_slice(), ColorQuery::Background),
            (b"\x1b]11;?\x1b\\".as_slice(), ColorQuery::Background),
        ] {
            for split in 1..bytes.len() {
                let mut scanner = ColorQueries::default();
                assert!(collect(&mut scanner, &[&bytes[..split]]).is_empty());
                assert_eq!(
                    collect(&mut scanner, &[&bytes[split..], bytes]),
                    [expected, expected]
                );
                assert!(scanner.colors_known());
            }
        }
    }

    #[test]
    fn ordinary_text_and_cancelled_or_non_ground_queries_never_get_a_reply() {
        let mut scanner = ColorQueries::default();
        let observed = collect(
            &mut scanner,
            &[
                b"]11;?\x07 ",
                b"\x1b]10;?\x18\x07",
                b"\x1b]11;?\x1a\x07",
                b"\x1bP1q\x1b]11;?\x1b\\\x1b\\",
                b"\x1b[0\x1b]11;?\x07",
                b"\x1b]11;?\x1b[31m",
                b"\xc2\x9d11;?\xc2\x9c",
                b"\x9d11;?\x9c",
                b"\x1b]11;?\x07",
            ],
        );
        assert_eq!(observed, [ColorQuery::Background]);
        assert!(scanner.colors_known());
    }

    #[test]
    fn visible_mutation_or_ambiguous_color_command_ends_reply_authority() {
        for bytes in [
            b"\x1b]10;#123456;?\x07".as_slice(),
            b"\x1b]10;?;?\x07",
            b"\x1b]11;rgb:1111/2222/3333\x1b\\",
            b"\x1b]110\x07",
            b"\x1b]011;#123456\x07",
            b"\x1b]1\t1;#123456\x07",
            b"\xc2\x9d11;#123456\xc2\x9c",
            b"\x1bP1q\x1b]11;#123456\x07",
            b"\x1b]11;#123456\x1b",
            b"\x1b]11;?\t\x07",
        ] {
            let mut scanner = ColorQueries::default();
            for chunk in bytes.chunks(1) {
                assert!(collect(&mut scanner, &[chunk]).is_empty(), "{bytes:?}");
            }
            assert!(!scanner.colors_known(), "{bytes:?}");
            assert!(collect(&mut scanner, &[b"\x1b]11;?\x07"]).is_empty());
        }
    }

    #[test]
    fn other_osc_and_a_cancelled_setter_preserve_color_certainty() {
        let mut scanner = ColorQueries::default();
        let observed = collect(
            &mut scanner,
            &[
                b"\x1b]0;application title\x07",
                b"\x1b]4;3;#123456\x07",
                b"\x1b]11;#123456\x18",
                b"\x1b[31m",
                b"\x1b]11;?\x07",
            ],
        );
        assert_eq!(observed, [ColorQuery::Background]);
        assert!(scanner.colors_known());
    }

    #[test]
    fn decoder_ignored_bytes_cannot_hide_a_color_mutation() {
        for mutation in [
            b"\x1b\xff]11;#123456\x07".as_slice(),
            b"\x1b\xef\xbb\xbf]11;#123456\x07",
            b"\x1b]1\xef\xbb\xbf1;#123456\x07",
            b"\x1b\xc2]11;#123456\x07",
        ] {
            let mut scanner = ColorQueries::default();
            for chunk in mutation.chunks(1) {
                assert!(collect(&mut scanner, &[chunk]).is_empty(), "{mutation:?}");
            }
            assert!(!scanner.colors_known(), "{mutation:?}");
            assert!(collect(&mut scanner, &[b"\x1b]11;?\x07"]).is_empty());
        }
    }

    #[test]
    fn long_unrelated_payload_retains_only_the_fixed_query_prefix() {
        let mut scanner = ColorQueries::default();
        let title = "🙂 workspace ".repeat(16_384);
        assert!(collect(&mut scanner, &[b"\x1b]0;"]).is_empty());
        for chunk in title.as_bytes().chunks(31) {
            assert!(collect(&mut scanner, &[chunk]).is_empty());
        }
        let State::Osc(ref osc) = scanner.state else {
            panic!("OSC remains open while its payload is streaming");
        };
        assert_eq!(osc.raw_len, osc.raw_prefix.len() + 1);
        assert_eq!(
            collect(&mut scanner, &[b"\x07\x1b]10;?\x07"]),
            [ColorQuery::Foreground]
        );
        assert!(scanner.colors_known());
    }
}
