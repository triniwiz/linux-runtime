//! WHATWG Encoding: the decoders behind `TextDecoder` (UTF-8, UTF-16LE/BE, windows-1252).

use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Windows1252,
}

const LABELS: &[(&str, Encoding)] = &[
    ("ansi_x3.4-1968", Encoding::Windows1252),
    ("ascii", Encoding::Windows1252),
    ("cp1252", Encoding::Windows1252),
    ("cp819", Encoding::Windows1252),
    ("csisolatin1", Encoding::Windows1252),
    ("csunicode", Encoding::Utf16Le),
    ("ibm819", Encoding::Windows1252),
    ("iso-10646-ucs-2", Encoding::Utf16Le),
    ("iso-8859-1", Encoding::Windows1252),
    ("iso-ir-100", Encoding::Windows1252),
    ("iso8859-1", Encoding::Windows1252),
    ("iso88591", Encoding::Windows1252),
    ("iso_8859-1", Encoding::Windows1252),
    ("iso_8859-1:1987", Encoding::Windows1252),
    ("l1", Encoding::Windows1252),
    ("latin1", Encoding::Windows1252),
    ("ucs-2", Encoding::Utf16Le),
    ("unicode", Encoding::Utf16Le),
    ("unicode-1-1-utf-8", Encoding::Utf8),
    ("unicode11utf8", Encoding::Utf8),
    ("unicode20utf8", Encoding::Utf8),
    ("unicodefeff", Encoding::Utf16Le),
    ("unicodefffe", Encoding::Utf16Be),
    ("us-ascii", Encoding::Windows1252),
    ("utf-16", Encoding::Utf16Le),
    ("utf-16be", Encoding::Utf16Be),
    ("utf-16le", Encoding::Utf16Le),
    ("utf-8", Encoding::Utf8),
    ("utf8", Encoding::Utf8),
    ("windows-1252", Encoding::Windows1252),
    ("x-cp1252", Encoding::Windows1252),
    ("x-unicode20utf8", Encoding::Utf8),
];

const WINDOWS_1252_HIGH: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
];

impl Encoding {
    pub fn for_label(label: &str) -> Option<Self> {
        let label = label
            .trim_matches(|c| matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' '))
            .to_ascii_lowercase();
        LABELS
            .binary_search_by(|(name, _)| name.cmp(&label.as_str()))
            .ok()
            .map(|i| LABELS[i].1)
    }

    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "utf-8",
            Encoding::Utf16Le => "utf-16le",
            Encoding::Utf16Be => "utf-16be",
            Encoding::Windows1252 => "windows-1252",
        }
    }
}

/// Fatal mode met invalid input.
#[derive(Debug, PartialEq, Eq)]
pub struct Invalid;

pub struct Decoder {
    pub encoding: Encoding,
    pub fatal: bool,
    pub ignore_bom: bool,
    /// bytes of a character split across `stream` calls
    pending: Vec<u8>,
    bom_seen: bool,
    do_not_flush: bool,
}

impl Decoder {
    pub fn new(encoding: Encoding, fatal: bool, ignore_bom: bool) -> Self {
        Decoder { encoding, fatal, ignore_bom, pending: Vec::new(), bom_seen: false, do_not_flush: false }
    }

    /// The whole state in 32 bits (a split character is at most 3 bytes), for an engine object's slot.
    pub fn pack(&self) -> u32 {
        let encoding = match self.encoding {
            Encoding::Utf8 => 0,
            Encoding::Utf16Le => 1,
            Encoding::Utf16Be => 2,
            Encoding::Windows1252 => 3,
        };
        let flags = [self.fatal, self.ignore_bom, self.bom_seen, self.do_not_flush]
            .iter()
            .enumerate()
            .fold(0, |acc, (i, &on)| acc | (on as u32) << (2 + i));
        let pending = self.pending.iter().enumerate().fold(0, |acc, (i, &b)| acc | (b as u32) << (8 + 8 * i));
        encoding | flags | (self.pending.len() as u32) << 6 | pending
    }

    pub fn unpack(bits: u32) -> Self {
        let encoding = [Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be, Encoding::Windows1252][(bits & 3) as usize];
        let flag = |i: u32| bits & 1 << (2 + i) != 0;
        let pending = (0..(bits >> 6 & 3)).map(|i| (bits >> (8 + 8 * i)) as u8).collect();
        Decoder { encoding, fatal: flag(0), ignore_bom: flag(1), bom_seen: flag(2), do_not_flush: flag(3), pending }
    }

    pub fn decode<'a>(&mut self, input: &'a [u8], stream: bool) -> Result<Cow<'a, str>, Invalid> {
        if !self.do_not_flush {
            self.pending.clear();
            self.bom_seen = false;
        }
        self.do_not_flush = stream;
        let data: Cow<'a, [u8]> = if self.pending.is_empty() {
            Cow::Borrowed(input)
        } else {
            let mut joined = std::mem::take(&mut self.pending);
            joined.extend_from_slice(input);
            Cow::Owned(joined)
        };
        let text = match self.encoding {
            Encoding::Utf8 => self.utf8(data, stream)?,
            Encoding::Utf16Le => Cow::Owned(self.utf16(&data, stream, false)?),
            Encoding::Utf16Be => Cow::Owned(self.utf16(&data, stream, true)?),
            Encoding::Windows1252 => Cow::Owned(windows_1252(&data)),
        };
        if self.bom_seen || text.is_empty() || self.encoding == Encoding::Windows1252 {
            return Ok(text);
        }
        self.bom_seen = true;
        if self.ignore_bom || !text.starts_with('\u{FEFF}') {
            return Ok(text);
        }
        let bom = '\u{FEFF}'.len_utf8();
        Ok(match text {
            Cow::Borrowed(s) => Cow::Borrowed(&s[bom..]),
            Cow::Owned(s) => Cow::Owned(s[bom..].to_owned()),
        })
    }

    fn utf8<'a>(&mut self, data: Cow<'a, [u8]>, stream: bool) -> Result<Cow<'a, str>, Invalid> {
        let end = data.len() - if stream { incomplete_utf8_tail(&data) } else { 0 };
        self.pending = data[end..].to_vec();
        let fatal = self.fatal;
        match data {
            Cow::Borrowed(bytes) => utf8_slice(&bytes[..end], fatal),
            Cow::Owned(bytes) => utf8_slice(&bytes[..end], fatal).map(|s| Cow::Owned(s.into_owned())),
        }
    }

    fn utf16(&mut self, data: &[u8], stream: bool, big_endian: bool) -> Result<String, Invalid> {
        let even = data.len() & !1;
        let mut units: Vec<u16> = data[..even]
            .chunks_exact(2)
            .map(|c| if big_endian { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) })
            .collect();
        let odd = even != data.len();
        let mut end = data.len();
        if stream {
            if odd {
                end = even;
            }
            if units.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
                units.pop();
                end = even - 2;
            }
            self.pending = data[end..].to_vec();
        }
        let mut out = String::with_capacity(units.len());
        for c in char::decode_utf16(units) {
            match c {
                Ok(c) => out.push(c),
                Err(_) if self.fatal => return Err(Invalid),
                Err(_) => out.push('\u{FFFD}'),
            }
        }
        if odd && !stream {
            if self.fatal {
                return Err(Invalid);
            }
            out.push('\u{FFFD}');
        }
        Ok(out)
    }
}

fn utf8_slice(bytes: &[u8], fatal: bool) -> Result<Cow<'_, str>, Invalid> {
    match std::str::from_utf8(bytes) {
        Ok(s) => Ok(Cow::Borrowed(s)),
        Err(_) if fatal => Err(Invalid),
        // maximal-subpart replacement, as WHATWG specifies
        Err(_) => Ok(String::from_utf8_lossy(bytes)),
    }
}

/// Length of a valid but unfinished sequence at the end of `bytes`.
fn incomplete_utf8_tail(bytes: &[u8]) -> usize {
    for n in 1..=bytes.len().min(3) {
        let start = bytes.len() - n;
        let need = match bytes[start] {
            0x80..=0xBF => continue,
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return 0,
        };
        let unfinished = std::str::from_utf8(&bytes[start..]).is_err_and(|e| e.error_len().is_none());
        return if need > n && unfinished { n } else { 0 };
    }
    0
}

fn windows_1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => char::from_u32(WINDOWS_1252_HIGH[(b - 0x80) as usize] as u32).unwrap(),
            _ => b as char,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoder(label: &str) -> Decoder {
        Decoder::new(Encoding::for_label(label).unwrap(), false, false)
    }

    #[test]
    fn labels() {
        assert_eq!(Encoding::for_label(" UTF8\n"), Some(Encoding::Utf8));
        assert_eq!(Encoding::for_label("unicode"), Some(Encoding::Utf16Le));
        assert_eq!(Encoding::for_label("latin1").map(Encoding::name), Some("windows-1252"));
        assert_eq!(Encoding::for_label("utf-32"), None);
        assert!(LABELS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn utf8_streams_split_characters() {
        let mut d = decoder("utf-8");
        let euro = "€".as_bytes();
        assert_eq!(d.decode(&euro[..1], true).unwrap(), "");
        assert_eq!(d.decode(&euro[1..2], true).unwrap(), "");
        assert_eq!(d.decode(&euro[2..], false).unwrap(), "€");
        assert_eq!(d.decode(&euro[..2], false).unwrap(), "\u{FFFD}");
    }

    #[test]
    fn utf8_replacement_and_fatal() {
        assert_eq!(decoder("utf-8").decode(b"a\xFFb\xE2\x82", false).unwrap(), "a\u{FFFD}b\u{FFFD}");
        assert_eq!(Decoder::new(Encoding::Utf8, true, false).decode(b"a\xFF", false), Err(Invalid));
        let mut d = Decoder::new(Encoding::Utf8, true, false);
        assert_eq!(d.decode(b"\xE2\x82", true).unwrap(), "");
        assert_eq!(d.decode(b"", false), Err(Invalid));
    }

    #[test]
    fn bom_once_per_stream() {
        let mut d = decoder("utf-8");
        assert_eq!(d.decode(b"\xEF\xBB", true).unwrap(), "");
        assert_eq!(d.decode(b"\xBFx\xEF\xBB\xBF", false).unwrap(), "x\u{FEFF}");
        assert_eq!(d.decode(b"\xEF\xBB\xBFy", false).unwrap(), "y");
        let mut keep = Decoder::new(Encoding::Utf8, false, true);
        assert_eq!(keep.decode(b"\xEF\xBB\xBFy", false).unwrap(), "\u{FEFF}y");
    }

    #[test]
    fn utf16() {
        let bytes: Vec<u8> = "a😀".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut d = decoder("utf-16le");
        assert_eq!(d.decode(&bytes[..3], true).unwrap(), "a");
        assert_eq!(d.decode(&bytes[3..5], true).unwrap(), "");
        assert_eq!(d.decode(&bytes[5..], false).unwrap(), "😀");
        let be: Vec<u8> = "\u{FEFF}hi".encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert_eq!(decoder("utf-16be").decode(&be, false).unwrap(), "hi");
        assert_eq!(decoder("utf-16le").decode(&[0x3D, 0xD8, 0x61], false).unwrap(), "\u{FFFD}\u{FFFD}");
        assert_eq!(Decoder::new(Encoding::Utf16Le, true, false).decode(&[0x61], false), Err(Invalid));
    }

    #[test]
    fn state_round_trips_between_calls() {
        let mut d = Decoder::new(Encoding::Utf16Be, true, false);
        assert_eq!(d.decode(&[0x00, 0x61, 0xD8, 0x3D, 0xDE], true).unwrap(), "a");
        let mut d = Decoder::unpack(d.pack());
        assert!(d.fatal && !d.ignore_bom && d.encoding == Encoding::Utf16Be);
        assert_eq!(d.decode(&[0x00], false).unwrap(), "😀");
    }

    #[test]
    fn windows_1252_high_range() {
        assert_eq!(decoder("ascii").decode(b"\x80\x9F\xE9", false).unwrap(), "€Ÿé");
    }
}
