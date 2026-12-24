//! Tells files that have been encrypted from ordinary ones, by their first bytes.
//!
//! Encrypted data looks like random noise. So do photos, videos and zip files, but those
//! start with a known signature, and encryption destroys it.

use std::fs::File;
use std::io::Read;
use std::path::Path;

const SAMPLE: u64 = 64 * 1024;
/// Smaller samples can't be told apart reliably.
pub const MIN_SAMPLE: usize = 2048;

const SIGNATURES: [&[u8]; 32] = [
    b"PK", b"%PDF", b"\xFF\xD8\xFF", b"\x89PNG", b"GIF8", b"RIFF", b"RIFX", b"BM", b"II*\0", b"MM\0*", b"8BPS",
    b"\xD0\xCF\x11\xE0", b"{\\rtf", b"SQLite format 3", b"7z\xBC\xAF", b"Rar!", b"\x1F\x8B", b"BZh", b"\xFD7zXZ",
    b"\x28\xB5\x2F\xFD", b"\x04\x22\x4D\x18", b"MSCF", b"ID3", b"fLaC", b"OggS", b"\x1A\x45\xDF\xA3", b"MZ", b"\x7FELF",
    b"wOFF", b"wOF2", b"!BDN", b"FLV",
];

/// The start of a file, or None if it can't be read or is too small to judge.
pub fn head(path: &Path) -> Option<Vec<u8>> {
    let mut buf = vec![];
    File::open(path).ok()?.take(SAMPLE).read_to_end(&mut buf).ok()?;
    (buf.len() >= MIN_SAMPLE).then_some(buf)
}

fn has_signature(b: &[u8]) -> bool {
    SIGNATURES.iter().any(|s| b.starts_with(s))
        // MP4, MOV and HEIC; MP3 without a tag; JPEG XL.
        || b.get(4..8) == Some(b"ftyp")
        || (b[0] == 0xFF && b[1] & 0xE0 == 0xE0)
}

/// Shannon entropy in bits per byte (8 = every byte value equally common).
fn entropy(b: &[u8]) -> f64 {
    let mut counts = [0usize; 256];
    for x in b {
        counts[*x as usize] += 1;
    }
    let n = b.len() as f64;
    counts.iter().filter(|c| **c > 0).map(|c| *c as f64 / n).map(|p| -p * p.log2()).sum()
}

/// Noise with no known file signature. A random sample of n bytes falls short of 8 bits
/// by about 184/n, so allow twice that.
pub fn looks_encrypted(b: &[u8]) -> bool {
    !has_signature(b) && entropy(b) >= 8.0 - 368.0 / b.len() as f64
}

/// Clearly not encrypted: a known signature, or far from random.
pub fn looks_ordinary(b: &[u8]) -> bool {
    has_signature(b) || entropy(b) < 7.5
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise from a fixed seed (xorshift).
    fn noise(n: usize) -> Vec<u8> {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8
            })
            .collect()
    }

    #[test]
    fn noise_is_encrypted_and_text_is_not() {
        for n in [MIN_SAMPLE, 10_000, 65_536] {
            assert!(looks_encrypted(&noise(n)) && !looks_ordinary(&noise(n)), "{n}");
        }
        let text = b"The quick brown fox jumps over the lazy dog. ".repeat(200);
        assert!(!looks_encrypted(&text) && looks_ordinary(&text));
    }

    #[test]
    fn compressed_formats_are_recognised_by_their_signature() {
        for sig in [&b"\xFF\xD8\xFF"[..], b"PK\x03\x04", b"\0\0\0\x20ftyp", b"\x1F\x8B"] {
            let mut b = noise(20_000);
            b[..sig.len()].copy_from_slice(sig);
            assert!(!looks_encrypted(&b) && looks_ordinary(&b), "{sig:?}");
        }
    }
}
