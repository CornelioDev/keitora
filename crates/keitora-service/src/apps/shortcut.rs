// SPDX-License-Identifier: MIT OR Apache-2.0

//! Reading the target of a shortcut file (MS-SHLLINK, `.lnk`) from its
//! bytes alone.
//!
//! A shortcut in a user's Start Menu is a file that user controls, and the
//! service reads it as `SYSTEM`, so it is read as untrusted data: every
//! length and offset is checked against the bytes before it is used, and
//! nothing in the file is followed, resolved or opened. Shell APIs
//! (`IShellLink`, `IPersistFile`, `Resolve`) are never used: they would load
//! shell extensions into the service, track links, and could reach the
//! network.
//!
//! The parts of a shortcut, in order:
//!
//! 1. the header, `0x4C` bytes with the shell link class id and the
//!    `LinkFlags` that say which parts follow;
//! 2. `LinkTargetIDList`, if present: skipped by its size, never
//!    interpreted;
//! 3. `LinkInfo`, if present: the target's local path, `LocalBasePath`
//!    followed by `CommonPathSuffix`. Its Unicode form is read when the
//!    `LinkInfo` has one, otherwise its ANSI form, in the system's ANSI code
//!    page: Windows writes no Unicode form when that code page holds every
//!    character, as `é` in code page 1252;
//! 4. `StringData`: up to five counted strings, skipped by their counts,
//!    except `COMMAND_LINE_ARGUMENTS`, which is kept as text: UTF-16 when
//!    the header says the strings are Unicode, otherwise the ANSI code page;
//! 5. extra data blocks, each skipped by its size whatever its signature,
//!    up to the terminal block, which is required: a shortcut cut short is
//!    malformed.
//!
//! Anything that doesn't fit is malformed, and the shortcut gives nothing. So
//! does a target longer than [`MAX_APP_ID_LEN`] bytes, which no blocklist can
//! hold: each of its two parts is measured before it is decoded, so a small
//! file can't grow into a much longer text (#179).

use keitora_core::model::MAX_APP_ID_LEN;
use keitora_sys::globalization::decode_ansi;

/// The size of the header, which its first field must state.
const HEADER_LEN: usize = 0x4C;

/// `LinkCLSID`, 00021401-0000-0000-C000-000000000046, as stored.
const LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// Where `LinkFlags` sits in the header.
const FLAGS_AT: usize = 0x14;

/// `LinkFlags`: a `LinkTargetIDList` follows the header.
const HAS_LINK_TARGET_ID_LIST: u32 = 0x0000_0001;
/// `LinkFlags`: a `LinkInfo` follows.
const HAS_LINK_INFO: u32 = 0x0000_0002;
/// `LinkFlags`: the strings of `StringData` are UTF-16.
const IS_UNICODE: u32 = 0x0000_0080;
/// `LinkFlags`: the `LinkInfo` is to be ignored.
const FORCE_NO_LINK_INFO: u32 = 0x0000_0100;

/// `LinkFlags` of the strings of `StringData`, in the order they appear:
/// `NAME_STRING`, `RELATIVE_PATH`, `WORKING_DIR`, `COMMAND_LINE_ARGUMENTS`
/// and `ICON_LOCATION`.
const STRING_FLAGS: [u32; 5] = [0x04, 0x08, 0x10, HAS_ARGUMENTS, 0x40];

/// `LinkFlags`: `StringData` has `COMMAND_LINE_ARGUMENTS`.
const HAS_ARGUMENTS: u32 = 0x0000_0020;

/// `LinkInfoFlags`: the `LinkInfo` has a `VolumeID` and a `LocalBasePath`.
const VOLUME_ID_AND_LOCAL_BASE_PATH: u32 = 0x0000_0001;

/// The size of a `LinkInfo` header without the Unicode offsets.
const LINK_INFO_HEADER: u32 = 0x1C;

/// The least size of a `LinkInfo` header with the Unicode offsets.
const LINK_INFO_HEADER_UNICODE: u32 = 0x24;

/// The least size of a `VolumeID`.
const MIN_VOLUME_ID_LEN: u32 = 0x10;

/// An extra data block whose size is below this is the terminal block.
const TERMINAL_BLOCK_BELOW: u32 = 4;

/// The least size of any other extra data block: its size and signature.
const MIN_EXTRA_BLOCK_LEN: u32 = 8;

/// The local path a shortcut file (MS-SHLLINK) records for its target,
/// read from the bytes alone, or `None` if the bytes aren't a complete,
/// well-formed shortcut that records a local path.
///
/// The path is the `LinkInfo`'s `LocalBasePath` followed by its
/// `CommonPathSuffix`, in their Unicode form when the `LinkInfo` has one,
/// otherwise in the system's ANSI code page. A shortcut to a network path
/// only, or one whose `LinkInfo` is to be ignored, records no local path. One
/// longer than [`MAX_APP_ID_LEN`] bytes is `None` too.
///
/// It never panics, and its work grows linearly with the size of `bytes`.
#[must_use]
pub fn parse_shortcut(bytes: &[u8]) -> Option<String> {
    parse_link(bytes).map(|link| link.target)
}

/// What a shortcut records about the program it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Link {
    /// The program's local path, as [`parse_shortcut`] reads it.
    pub(super) target: String,
    /// The shortcut's `COMMAND_LINE_ARGUMENTS`; `None` if it has none, or
    /// if they aren't valid text.
    pub(super) arguments: Option<String>,
}

/// The target and the arguments a shortcut records, read as
/// [`parse_shortcut`] reads the target: `None` exactly when it gives
/// `None`. Arguments that aren't valid text don't make the shortcut
/// malformed; they are `None`.
pub(super) fn parse_link(bytes: &[u8]) -> Option<Link> {
    let mut reader = Reader::new(bytes);
    let header = reader.take(HEADER_LEN)?;
    if u32_at(header, 0)? != u32::try_from(HEADER_LEN).ok()? || header.get(4..20)? != LINK_CLSID {
        return None;
    }
    let flags = u32_at(header, FLAGS_AT)?;
    if flags & HAS_LINK_TARGET_ID_LIST != 0 {
        let len = reader.u16()?;
        reader.take(usize::from(len))?;
    }
    let target = if flags & HAS_LINK_INFO == 0 {
        None
    } else {
        let len = u32_at(reader.rest(), 0)?;
        let info = reader.take(usize::try_from(len).ok()?)?;
        Some(local_path(info)?)
    };
    let mut arguments = None;
    for flag in STRING_FLAGS {
        if flags & flag != 0 {
            let count = usize::from(reader.u16()?);
            let len = if flags & IS_UNICODE == 0 {
                count
            } else {
                count.checked_mul(2)?
            };
            let text = reader.take(len)?;
            if flag == HAS_ARGUMENTS {
                arguments = if flags & IS_UNICODE == 0 {
                    ansi_text(text)
                } else {
                    utf16_text(text)
                };
            }
        }
    }
    loop {
        let len = reader.u32()?;
        if len < TERMINAL_BLOCK_BELOW {
            break;
        }
        if len < MIN_EXTRA_BLOCK_LEN {
            return None;
        }
        // The size counts the size field itself, already read.
        let rest = len.checked_sub(TERMINAL_BLOCK_BELOW)?;
        reader.take(usize::try_from(rest).ok()?)?;
    }
    if flags & FORCE_NO_LINK_INFO != 0 {
        return None;
    }
    Some(Link {
        target: target?,
        arguments,
    })
}

/// The local path a `LinkInfo` structure, `info` (its whole length), holds;
/// `None` if it holds none, is malformed or the path is too long.
fn local_path(info: &[u8]) -> Option<String> {
    let len = u32::try_from(info.len()).ok()?;
    let header_len = u32_at(info, 4)?;
    if (header_len != LINK_INFO_HEADER && header_len < LINK_INFO_HEADER_UNICODE) || header_len > len
    {
        return None;
    }
    let flags = u32_at(info, 8)?;
    if flags & VOLUME_ID_AND_LOCAL_BASE_PATH == 0 {
        return None;
    }
    // Every offset points past the header and inside the structure.
    let offset = |at: usize| -> Option<usize> {
        let value = u32_at(info, at)?;
        (header_len..len)
            .contains(&value)
            .then(|| usize::try_from(value).ok())
            .flatten()
    };
    let volume_at = offset(12)?;
    let volume_len = u32_at(info, volume_at)?;
    let volume_end = usize::try_from(volume_len)
        .ok()
        .and_then(|volume_len| volume_at.checked_add(volume_len))?;
    if volume_len < MIN_VOLUME_ID_LEN || volume_end > info.len() {
        return None;
    }
    let ansi_base = nul_terminated(info, offset(16)?)?;
    let ansi_suffix = nul_terminated(info, offset(24)?)?;
    let (unicode_base, unicode_suffix) = if header_len >= LINK_INFO_HEADER_UNICODE {
        (u32_at(info, 0x1C)?, u32_at(info, 0x20)?)
    } else {
        (0, 0)
    };
    let base = if unicode_base == 0 {
        ansi_text(ansi_base)?
    } else {
        utf16_nul_terminated(info, offset(0x1C)?)?
    };
    let suffix = if unicode_suffix == 0 {
        ansi_text(ansi_suffix)?
    } else {
        utf16_nul_terminated(info, offset(0x20)?)?
    };
    // Decoded, each part may be up to three times as long as it was.
    let len = base.len().checked_add(suffix.len())?;
    (1..=MAX_APP_ID_LEN).contains(&len).then(|| base + &suffix)
}

/// The bytes of `bytes` from `at` up to its first NUL; `None` without one
/// after [`MAX_APP_ID_LEN`] bytes, as text takes no fewer in UTF-8.
fn nul_terminated(bytes: &[u8], at: usize) -> Option<&[u8]> {
    let text = bytes.get(at..)?;
    let end = text
        .iter()
        .take(MAX_APP_ID_LEN.saturating_add(1))
        .position(|&byte| byte == 0)?;
    text.get(..end)
}

/// The UTF-16LE text of `bytes` from `at` up to its first NUL unit; `None`
/// without one after [`MAX_APP_ID_LEN`] units, as each takes at least a byte
/// in UTF-8, or if it isn't valid UTF-16.
fn utf16_nul_terminated(bytes: &[u8], at: usize) -> Option<String> {
    let mut units = Vec::new();
    let (pairs, _) = bytes.get(at..)?.as_chunks::<2>();
    for &pair in pairs.iter().take(MAX_APP_ID_LEN.saturating_add(1)) {
        let unit = u16::from_le_bytes(pair);
        if unit == 0 {
            return String::from_utf16(&units).ok();
        }
        units.push(unit);
    }
    None
}

/// The UTF-16LE text of all of `bytes`, which has no terminator; `None` if
/// it isn't valid UTF-16 or has an odd length.
fn utf16_text(bytes: &[u8]) -> Option<String> {
    let (pairs, odd) = bytes.as_chunks::<2>();
    if !odd.is_empty() {
        return None;
    }
    let units: Vec<u16> = pairs.iter().map(|&pair| u16::from_le_bytes(pair)).collect();
    String::from_utf16(&units).ok()
}

/// `bytes` read in the system's ANSI code page; ASCII needs no conversion.
fn ansi_text(bytes: &[u8]) -> Option<String> {
    if bytes.is_ascii() {
        return std::str::from_utf8(bytes).ok().map(str::to_owned);
    }
    decode_ansi(bytes).ok()
}

/// The little-endian `u32` at `at` in `bytes`.
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let raw = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
}

/// Reads a shortcut's bytes from the start, never past their end.
#[derive(Debug)]
struct Reader<'a> {
    /// What is left to read.
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    /// A reader at the start of `bytes`.
    const fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    /// What is left, without reading it.
    const fn rest(&self) -> &'a [u8] {
        self.rest
    }

    /// The next `len` bytes, or `None` if fewer are left.
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.rest.split_at_checked(len)?;
        self.rest = rest;
        Some(taken)
    }

    /// The next little-endian `u16`.
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    /// The next little-endian `u32`.
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shortcut with a header, a `LinkInfo` of `info` and the terminal
    /// block.
    fn with_info(info: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0_u8; HEADER_LEN];
        bytes[0] = 0x4C;
        bytes[4..20].copy_from_slice(&LINK_CLSID);
        bytes[FLAGS_AT..FLAGS_AT + 4].copy_from_slice(&(HAS_LINK_INFO | IS_UNICODE).to_le_bytes());
        bytes.extend_from_slice(info);
        bytes.extend_from_slice(&[0; 4]);
        bytes
    }

    /// A `LinkInfo` without Unicode offsets, whose `LocalBasePath` is
    /// `base` and `CommonPathSuffix` is `suffix`.
    fn info(base: &[u8], suffix: &[u8]) -> Vec<u8> {
        let volume_at = 0x1C_u32;
        let after = |at: u32, text: &[u8]| {
            u32::try_from(text.len())
                .ok()
                .and_then(|len| at.checked_add(len)?.checked_add(1))
                .expect("short")
        };
        let base_at = volume_at.checked_add(0x11).expect("short");
        let suffix_at = after(base_at, base);
        let len = after(suffix_at, suffix);
        let mut out = Vec::new();
        for field in [len, 0x1C, 1, volume_at, base_at, 0, suffix_at] {
            out.extend_from_slice(&field.to_le_bytes());
        }
        out.extend_from_slice(&0x11_u32.to_le_bytes());
        out.extend_from_slice(&[0; 13]);
        out.extend_from_slice(base);
        out.push(0);
        out.extend_from_slice(suffix);
        out.push(0);
        out
    }

    /// A shortcut to `C:\Zq\Update.exe` whose `StringData` has a working
    /// folder and the arguments `arguments`, in UTF-16 if `unicode`,
    /// otherwise as bytes, which count themselves.
    fn with_arguments(arguments: &[u8], unicode: bool) -> Vec<u8> {
        let mut bytes = with_info(&info(br"C:\Zq\Update.exe", b""));
        let terminal = bytes.len().checked_sub(4).expect("a terminal block");
        bytes.truncate(terminal);
        let mut flags = HAS_LINK_INFO | 0x10 | HAS_ARGUMENTS;
        if unicode {
            flags |= IS_UNICODE;
        }
        bytes[FLAGS_AT..FLAGS_AT + 4].copy_from_slice(&flags.to_le_bytes());
        let working: &[u8] = if unicode { &[b'C', 0] } else { b"C" };
        let unit_len = if unicode { 2 } else { 1 };
        for text in [working, arguments] {
            let count = text.len().checked_div(unit_len).expect("a unit length");
            let count = u16::try_from(count).expect("short");
            bytes.extend_from_slice(&count.to_le_bytes());
            bytes.extend_from_slice(text);
        }
        bytes.extend_from_slice(&[0; 4]);
        bytes
    }

    /// `text` in UTF-16LE.
    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn the_arguments_are_read_with_the_target() {
        let link = parse_link(&with_arguments(&utf16("--processStart Zq.exe"), true));
        assert_eq!(
            link,
            Some(Link {
                target: r"C:\Zq\Update.exe".to_owned(),
                arguments: Some("--processStart Zq.exe".to_owned()),
            })
        );
        let ansi = parse_link(&with_arguments(b"--processStart Zq.exe", false));
        assert_eq!(
            ansi.and_then(|link| link.arguments).as_deref(),
            Some("--processStart Zq.exe")
        );
    }

    #[test]
    fn a_shortcut_without_arguments_has_none() {
        let link = parse_link(&with_info(&info(br"C:\Zq\zq.exe", b""))).expect("a shortcut");
        assert_eq!(link.arguments, None);
    }

    #[test]
    fn arguments_that_arent_text_dont_make_the_shortcut_malformed() {
        // A lone surrogate isn't text.
        let bytes = with_arguments(&[0x00, 0xD8], true);
        let link = parse_link(&bytes).expect("a shortcut");
        assert_eq!(link.target, r"C:\Zq\Update.exe");
        assert_eq!(link.arguments, None);
        assert_eq!(parse_shortcut(&bytes).as_deref(), Some(r"C:\Zq\Update.exe"));
        assert_eq!(utf16_text(b"a"), None, "an odd length");
        assert_eq!(utf16_text(&[]).as_deref(), Some(""));
    }

    #[test]
    fn the_suffix_follows_the_base_path() {
        let bytes = with_info(&info(br"C:\Zq\", b"zq.exe"));
        assert_eq!(parse_shortcut(&bytes).as_deref(), Some(r"C:\Zq\zq.exe"));
    }

    #[test]
    fn an_empty_path_or_one_the_header_ignores_is_nothing() {
        assert_eq!(parse_shortcut(&with_info(&info(b"", b""))), None);
        let mut ignored = with_info(&info(br"C:\Zq\zq.exe", b""));
        ignored[FLAGS_AT + 1] |= 0x01;
        assert_eq!(parse_shortcut(&ignored), None, "ForceNoLinkInfo");
    }

    #[test]
    fn a_volume_id_out_of_bounds_or_too_small_is_malformed() {
        let good = info(br"C:\zq.exe", b"");
        assert!(parse_shortcut(&with_info(&good)).is_some());
        let mut small = good.clone();
        small[0x1C..0x20].copy_from_slice(&4_u32.to_le_bytes());
        assert_eq!(parse_shortcut(&with_info(&small)), None);
        let mut long = good.clone();
        long[0x1C..0x20].copy_from_slice(&0xFFFF_u32.to_le_bytes());
        assert_eq!(parse_shortcut(&with_info(&long)), None);
        let mut inside_header = good;
        inside_header[12..16].copy_from_slice(&4_u32.to_le_bytes());
        assert_eq!(parse_shortcut(&with_info(&inside_header)), None);
    }

    #[test]
    fn a_header_size_between_the_two_forms_is_malformed() {
        let mut odd = info(br"C:\zq.exe", b"");
        odd[4..8].copy_from_slice(&0x20_u32.to_le_bytes());
        assert_eq!(parse_shortcut(&with_info(&odd)), None);
    }

    #[test]
    fn text_without_a_terminator_is_nothing() {
        assert_eq!(nul_terminated(b"abc", 0), None);
        assert_eq!(nul_terminated(b"ab\0c", 0), Some(&b"ab"[..]));
        assert_eq!(nul_terminated(b"ab", 5), None);
        assert_eq!(utf16_nul_terminated(&[b'a', 0, b'b', 0], 0), None);
        assert_eq!(
            utf16_nul_terminated(&[b'a', 0, 0, 0], 0).as_deref(),
            Some("a")
        );
        // A lone surrogate isn't text.
        assert_eq!(utf16_nul_terminated(&[0x00, 0xD8, 0, 0], 0), None);
    }

    #[test]
    fn the_reader_never_reads_past_the_end() {
        let mut reader = Reader::new(&[1, 2, 3]);
        assert_eq!(reader.u16(), Some(0x0201));
        assert_eq!(reader.u32(), None);
        assert_eq!(reader.take(1), Some(&[3_u8][..]));
        assert_eq!(reader.take(1), None);
        assert_eq!(u32_at(&[1, 2, 3], 0), None);
        assert_eq!(u32_at(&[1, 2, 3, 4], usize::MAX), None);
    }
}
