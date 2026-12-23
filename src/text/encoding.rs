//! Bytes of a file to text and back (spec 3.3): the byte order mark, the
//! encoding, the line endings. What a file had is kept and written again.

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};

/// How much of a file decides whether it is text.
pub const PROBE: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Charset {
    Utf32Le,
    Utf32Be,
    /// UTF-8, UTF-16 and every older encoding of the WHATWG list.
    Web(&'static Encoding),
}

impl Charset {
    pub const UTF8: Charset = Charset::Web(UTF_8);

    /// The choices of "Save with encoding" and "Reopen with encoding".
    pub const OFFERED: [Charset; 14] = [
        Charset::UTF8,
        Charset::Web(UTF_16LE),
        Charset::Web(UTF_16BE),
        Charset::Web(encoding_rs::WINDOWS_1252),
        Charset::Web(encoding_rs::WINDOWS_1251),
        Charset::Web(encoding_rs::WINDOWS_1250),
        Charset::Web(encoding_rs::ISO_8859_2),
        Charset::Web(encoding_rs::KOI8_U),
        Charset::Web(encoding_rs::IBM866),
        Charset::Web(encoding_rs::SHIFT_JIS),
        Charset::Web(encoding_rs::EUC_JP),
        Charset::Web(encoding_rs::GBK),
        Charset::Web(encoding_rs::BIG5),
        Charset::Web(encoding_rs::EUC_KR),
    ];

    pub fn name(self) -> &'static str {
        match self {
            Charset::Utf32Le => "UTF-32LE",
            Charset::Utf32Be => "UTF-32BE",
            Charset::Web(encoding) => encoding.name(),
        }
    }

    pub fn named(name: &str) -> Option<Charset> {
        match name {
            "UTF-32LE" => Some(Charset::Utf32Le),
            "UTF-32BE" => Some(Charset::Utf32Be),
            _ => Encoding::for_label(name.as_bytes()).map(Charset::Web),
        }
    }

    /// How many bytes its smallest unit has.
    pub fn unit(self) -> usize {
        match self {
            Charset::Utf32Le | Charset::Utf32Be => 4,
            Charset::Web(encoding) if encoding == UTF_16LE || encoding == UTF_16BE => 2,
            Charset::Web(_) => 1,
        }
    }

    pub fn mark(self) -> &'static [u8] {
        match self {
            Charset::Utf32Le => &[0xFF, 0xFE, 0, 0],
            Charset::Utf32Be => &[0, 0, 0xFE, 0xFF],
            Charset::Web(encoding) if encoding == UTF_8 => &[0xEF, 0xBB, 0xBF],
            Charset::Web(encoding) if encoding == UTF_16LE => &[0xFF, 0xFE],
            Charset::Web(encoding) if encoding == UTF_16BE => &[0xFE, 0xFF],
            Charset::Web(_) => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
    Cr,
}

impl LineEnding {
    pub const ALL: [LineEnding; 3] = [LineEnding::Lf, LineEnding::Crlf, LineEnding::Cr];

    pub fn name(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::Crlf => "CRLF",
            LineEnding::Cr => "CR",
        }
    }

    fn characters(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::Crlf => "\r\n",
            LineEnding::Cr => "\r",
        }
    }
}

/// What a file says besides its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub charset: Charset,
    pub mark: bool,
    pub ending: LineEnding,
    /// The file has more than one kind of ending; saving writes `ending`,
    /// the most common one.
    pub mixed: bool,
}

impl Default for Format {
    fn default() -> Self {
        Format {
            charset: Charset::UTF8,
            mark: false,
            ending: LineEnding::default(),
            mixed: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub text: String,
    pub format: Format,
    /// Some bytes mean nothing in this encoding and became U+FFFD.
    pub lossy: bool,
}

/// Whether the start of a file looks like something other than text.
pub fn is_binary(bytes: &[u8]) -> bool {
    let probe = &bytes[..bytes.len().min(PROBE)];
    marked(bytes).is_none() && unmarked_utf16(probe).is_none() && probe.contains(&0)
}

fn marked(bytes: &[u8]) -> Option<Charset> {
    // UTF-32LE begins with the mark of UTF-16LE.
    [
        Charset::Utf32Le,
        Charset::Utf32Be,
        Charset::UTF8,
        Charset::Web(UTF_16LE),
        Charset::Web(UTF_16BE),
    ]
    .into_iter()
    .find(|charset| bytes.starts_with(charset.mark()))
}

/// UTF-16 without a mark: in text of any alphabet the spaces and line ends
/// still put a zero in every pair, always on the same side.
fn unmarked_utf16(probe: &[u8]) -> Option<Charset> {
    let pairs = probe.len() / 2;
    if pairs < 4 {
        return None;
    }
    let (mut even, mut odd) = (0, 0);
    for pair in probe.as_chunks::<2>().0 {
        even += usize::from(pair[0] == 0);
        odd += usize::from(pair[1] == 0);
    }
    let few = pairs / 10;
    if odd > few && even == 0 {
        Some(Charset::Web(UTF_16LE))
    } else if even > few && odd == 0 {
        Some(Charset::Web(UTF_16BE))
    } else {
        None
    }
}

/// The text of a file: by its mark, then as UTF-8, then by a guess from the
/// bytes. `fallback` is used when nothing points anywhere.
pub fn decode(bytes: &[u8], fallback: Charset) -> Decoded {
    let (charset, mark) = detect(bytes, true, fallback);
    decode_as(bytes, charset, mark)
}

/// The encoding and whether a byte order mark names it. `is_whole` is false
/// for the beginning of a file, which can end in the middle of a letter.
pub fn detect(bytes: &[u8], is_whole: bool, fallback: Charset) -> (Charset, bool) {
    if let Some(charset) = marked(bytes) {
        return (charset, true);
    }
    if let Some(charset) = unmarked_utf16(&bytes[..bytes.len().min(PROBE)]) {
        return (charset, false);
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => (Charset::UTF8, false),
        Err(e) if !is_whole && e.error_len().is_none() => (Charset::UTF8, false),
        Err(_) => (guess(bytes, fallback), false),
    }
}

/// An encoding by what the bytes look like.
pub fn guess(bytes: &[u8], fallback: Charset) -> Charset {
    // Mostly UTF-8 with a few broken bytes is UTF-8: a log cut in the middle
    // of a letter must not turn every other letter into two.
    let broken = String::from_utf8_lossy(bytes)
        .matches(char::REPLACEMENT_CHARACTER)
        .count();
    let letters = bytes.iter().filter(|byte| **byte >= 0x80).count();
    if broken * 10 < letters {
        return Charset::UTF8;
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let encoding = detector.guess(None, Utf8Detection::Deny);
    // Its answer when nothing points anywhere.
    let unsure = encoding == encoding_rs::WINDOWS_1252;
    if unsure && fallback != Charset::UTF8 {
        fallback
    } else {
        Charset::Web(encoding)
    }
}

/// The same for an encoding the user picked.
pub fn decode_as(bytes: &[u8], charset: Charset, mark: bool) -> Decoded {
    // A mark that is in the file is written again, or a reopened file would
    // lose it on the next save.
    let marked = !charset.mark().is_empty() && bytes.starts_with(charset.mark());
    let body = if marked {
        &bytes[charset.mark().len()..]
    } else {
        bytes
    };
    let (text, lossy) = text_of(body, charset);
    let (ending, mixed) = common_ending(endings(&text));
    Decoded {
        text: normal(text),
        format: Format {
            charset,
            mark: mark || marked,
            ending,
            mixed,
        },
        lossy,
    }
}

/// The text of some bytes as it is, and whether some of them meant nothing.
pub fn text_of(bytes: &[u8], charset: Charset) -> (String, bool) {
    match charset {
        Charset::Utf32Le => utf32(bytes, u32::from_le_bytes),
        Charset::Utf32Be => utf32(bytes, u32::from_be_bytes),
        Charset::Web(encoding) => {
            let (text, lossy) = encoding.decode_without_bom_handling(bytes);
            (text.into_owned(), lossy)
        }
    }
}

/// The text with one kind of line end.
pub fn normal(text: String) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text
    }
}

/// Whether `bytes` begin with this ASCII character.
pub fn is_unit(bytes: &[u8], charset: Charset, c: char) -> bool {
    let c = c as u8;
    match charset {
        Charset::Utf32Le => bytes.starts_with(&[c, 0, 0, 0]),
        Charset::Utf32Be => bytes.starts_with(&[0, 0, 0, c]),
        Charset::Web(encoding) if encoding == UTF_16LE => bytes.starts_with(&[c, 0]),
        Charset::Web(encoding) if encoding == UTF_16BE => bytes.starts_with(&[0, c]),
        Charset::Web(_) => bytes.first() == Some(&c),
    }
}

/// Whether every letter can be found again among the bytes also when some of
/// them mean nothing.
pub fn is_exact(charset: Charset) -> bool {
    match charset {
        Charset::Web(encoding) => {
            encoding == UTF_8 || encoding.is_single_byte() || charset.unit() == 2
        }
        _ => true,
    }
}

/// The place among `bytes` of an offset in their text, as [`normal`] has it.
pub fn raw_offset(bytes: &[u8], charset: Charset, offset: usize) -> usize {
    if charset != Charset::UTF8 {
        let width = |c: char| match charset {
            Charset::Web(encoding) if charset.unit() == 1 && !encoding.is_single_byte() => {
                encoding.encode(c.encode_utf8(&mut [0; 4])).0.len()
            }
            _ if charset.unit() == 2 => c.len_utf16() * 2,
            _ => charset.unit(),
        };
        return match walk(&text_of(bytes, charset).0, offset, width) {
            Ok(raw) | Err((raw, _)) => raw.min(bytes.len()),
        };
    }
    if !bytes.contains(&b'\r') && std::str::from_utf8(bytes).is_ok() {
        return offset;
    }
    let (mut raw, mut left) = (0, offset);
    for part in bytes.utf8_chunks() {
        match walk(part.valid(), left, char::len_utf8) {
            Ok(found) => return raw + found,
            Err((passed, rest)) => (raw, left) = (raw + passed, rest),
        }
        if left == 0 {
            return raw;
        }
        if !part.invalid().is_empty() {
            raw += part.invalid().len();
            left = left.saturating_sub(char::REPLACEMENT_CHARACTER.len_utf8());
        }
    }
    raw
}

/// Go `offset` bytes of [`normal`] text into `text` and count what that is
/// among the bytes, where a letter takes `width`. Past the end: how many bytes
/// were passed and how far it still is.
fn walk(text: &str, offset: usize, width: impl Fn(char) -> usize) -> Result<usize, (usize, usize)> {
    let (mut raw, mut at) = (0, 0);
    let mut letters = text.chars().peekable();
    while let Some(c) = letters.next() {
        if at >= offset {
            return Ok(raw);
        }
        raw += width(c);
        if !(c == '\r' && letters.peek() == Some(&'\n')) {
            at += c.len_utf8();
        }
    }
    Err((raw, offset - at))
}

fn utf32(bytes: &[u8], read: fn([u8; 4]) -> u32) -> (String, bool) {
    let mut lossy = !bytes.len().is_multiple_of(4);
    let text = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|unit| {
            char::from_u32(read(*unit)).unwrap_or_else(|| {
                lossy = true;
                char::REPLACEMENT_CHARACTER
            })
        })
        .collect();
    (text, lossy)
}

/// How many line ends there are: LF, CRLF, CR.
fn endings(text: &str) -> [u64; 3] {
    let crlf = text.matches("\r\n").count();
    let lf = text.matches('\n').count() - crlf;
    let cr = text.matches('\r').count() - crlf;
    [lf, crlf, cr].map(|count| count as u64)
}

/// The most common ending and whether there are others. A file without any
/// counts as LF.
pub fn common_ending([lf, crlf, cr]: [u64; 3]) -> (LineEnding, bool) {
    let most = [
        (lf, LineEnding::Lf),
        (crlf, LineEnding::Crlf),
        (cr, LineEnding::Cr),
    ]
    .into_iter()
    .rev()
    .max_by_key(|(count, _)| *count)
    .filter(|(count, _)| *count > 0)
    .map_or(LineEnding::Lf, |(_, ending)| ending);
    let kinds = [lf, crlf, cr].into_iter().filter(|count| *count > 0);
    (most, kinds.count() > 1)
}

/// The bytes of a file. The second value is the first character the encoding
/// has no bytes for: such a file is not written, or the character would be lost.
pub fn encode(text: &str, format: Format) -> Result<Vec<u8>, char> {
    let text = match format.ending {
        LineEnding::Lf => std::borrow::Cow::Borrowed(text),
        other => text.replace('\n', other.characters()).into(),
    };
    let mut bytes = if format.mark {
        format.charset.mark().to_vec()
    } else {
        Vec::new()
    };
    match format.charset {
        Charset::Utf32Le => text
            .chars()
            .for_each(|c| bytes.extend(u32::from(c).to_le_bytes())),
        Charset::Utf32Be => text
            .chars()
            .for_each(|c| bytes.extend(u32::from(c).to_be_bytes())),
        Charset::Web(encoding) if encoding == UTF_16LE => text
            .encode_utf16()
            .for_each(|unit| bytes.extend(unit.to_le_bytes())),
        Charset::Web(encoding) if encoding == UTF_16BE => text
            .encode_utf16()
            .for_each(|unit| bytes.extend(unit.to_be_bytes())),
        Charset::Web(encoding) => {
            let (encoded, _, missing) = encoding.encode(&text);
            if missing {
                let lost = text
                    .chars()
                    .find(|c| encoding.encode(c.encode_utf8(&mut [0; 4])).2);
                return Err(lost.unwrap_or(char::REPLACEMENT_CHARACTER));
            }
            bytes.extend_from_slice(&encoded);
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(bytes: &[u8]) -> Decoded {
        decode(bytes, Charset::UTF8)
    }

    #[test]
    fn every_offered_encoding_survives_a_round_trip() {
        for charset in Charset::OFFERED
            .into_iter()
            .chain([Charset::Utf32Le, Charset::Utf32Be])
        {
            for mark in [false, true] {
                let format = Format {
                    charset,
                    mark,
                    ending: LineEnding::Crlf,
                    mixed: false,
                };
                let text = "let a = 1;\nlet b = 2;\n";
                let bytes = encode(text, format).unwrap();
                let back = decode_as(&bytes, charset, mark);
                assert_eq!(
                    (back.text.as_str(), back.lossy),
                    (text, false),
                    "{format:?}"
                );
                assert_eq!(back.format, format);
                assert_eq!(Charset::named(charset.name()), Some(charset));
            }
        }
    }

    #[test]
    fn a_mark_decides_before_anything_else() {
        let utf16 = decoded(&[0xFF, 0xFE, b'h', 0, b'i', 0]);
        assert_eq!((utf16.text.as_str(), utf16.format.mark), ("hi", true));
        assert_eq!(utf16.format.charset, Charset::Web(UTF_16LE));
        let utf32 = decoded(&[0xFF, 0xFE, 0, 0, b'h', 0, 0, 0]);
        assert_eq!(
            (utf32.text.as_str(), utf32.format.charset),
            ("h", Charset::Utf32Le)
        );
    }

    #[test]
    fn utf16_without_a_mark_is_text_and_not_binary() {
        let format = |encoding| Format {
            charset: Charset::Web(encoding),
            ..Format::default()
        };
        for encoding in [UTF_16LE, UTF_16BE] {
            let bytes = encode("status = ok\nport = 80\n", format(encoding)).unwrap();
            assert!(!is_binary(&bytes));
            assert_eq!(decoded(&bytes).format.charset, Charset::Web(encoding));
        }
        assert!(is_binary(b"PK\x03\x04\0\0\x08\0\0\0\xb4\x5c\x11"));
        assert!(!is_binary(b"plain"));
    }

    #[test]
    fn old_cyrillic_is_recognised() {
        let text = "Сначала прочитай этот файл, потом запускай сборку.";
        let (bytes, ..) = encoding_rs::WINDOWS_1251.encode(text);
        let found = decoded(&bytes);
        assert_eq!(found.text, text);
        assert_eq!(
            found.format.charset,
            Charset::Web(encoding_rs::WINDOWS_1251)
        );
    }

    #[test]
    fn a_few_broken_bytes_leave_the_rest_of_utf8_readable() {
        let mut bytes = "журнал запросов за понедельник, ночная смена"
            .as_bytes()
            .to_vec();
        bytes.truncate(bytes.len() - 1);
        let found = decoded(&bytes);
        assert!(found.lossy && found.text.starts_with("журнал"));
        assert_eq!(found.format.charset, Charset::UTF8);
    }

    #[test]
    fn the_most_common_ending_wins_and_the_text_has_one_kind() {
        let found = decoded(b"a\r\nb\r\nc\nd");
        assert_eq!(found.text, "a\nb\nc\nd");
        assert_eq!(
            (found.format.ending, found.format.mixed),
            (LineEnding::Crlf, true)
        );
        let old = decoded(b"a\rb\rc");
        assert_eq!(
            (old.text.as_str(), old.format.ending),
            ("a\nb\nc", LineEnding::Cr)
        );
        assert_eq!(decoded(b"one line").format.ending, LineEnding::Lf);
        assert_eq!(encode("a\nb", old.format).unwrap(), b"a\rb");
    }

    #[test]
    fn a_character_the_encoding_lacks_is_named() {
        let format = Format {
            charset: Charset::Web(encoding_rs::WINDOWS_1251),
            ..Format::default()
        };
        assert_eq!(encode("ціна 5 €, 漢", format), Err('漢'));
    }

    #[test]
    fn a_mark_stays_when_the_user_picks_the_encoding() {
        for charset in [Charset::UTF8, Charset::Web(UTF_16LE), Charset::Utf32Be] {
            let mut bytes = charset.mark().to_vec();
            let format = Format {
                charset,
                ..Format::default()
            };
            bytes.extend(encode("a\n", format).unwrap());
            let found = decode_as(&bytes, charset, false);
            assert_eq!((found.text.as_str(), found.format.mark), ("a\n", true));
            assert_eq!(encode(&found.text, found.format).unwrap(), bytes);
        }
        let latin = Charset::Web(encoding_rs::WINDOWS_1252);
        assert!(!decode_as(b"a", latin, false).format.mark);
    }

    #[test]
    fn damaged_utf32_says_so() {
        let found = decoded(&[0xFF, 0xFE, 0, 0, 0, 0, 0xFF, 0xFF, 1]);
        assert!(found.lossy);
    }
}
