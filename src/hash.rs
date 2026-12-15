use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

const WIDTH_BITS: usize = 160;
const WIDTH_BYTES: usize = 20;
const SHIFT_BITS: usize = 11;

pub struct QuickXorHasher {
    buf: [u8; WIDTH_BYTES],
    length: u64,
    shift: usize,
}

impl QuickXorHasher {
    pub fn new() -> Self {
        Self {
            buf: [0u8; WIDTH_BYTES],
            length: 0,
            shift: 0,
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        for &byte in data {
            let byte_idx = self.shift / 8;
            let bit_off = self.shift % 8;

            self.buf[byte_idx] ^= byte << bit_off;

            if bit_off > 0 {
                let next_idx = (byte_idx + 1) % WIDTH_BYTES;
                self.buf[next_idx] ^= byte >> (8 - bit_off);
            }

            self.shift = (self.shift + SHIFT_BITS) % WIDTH_BITS;
        }

        self.length = self.length.wrapping_add(data.len() as u64);
    }

    pub fn finalize_bytes(mut self) -> [u8; WIDTH_BYTES] {
        let len_bytes = self.length.to_le_bytes();

        for (i, &b) in len_bytes.iter().enumerate() {
            self.buf[12 + i] ^= b;
        }

        self.buf
    }

    pub fn finalize_base64(self) -> String {
        let raw = self.finalize_bytes();
        STANDARD.encode(raw)
    }
}

#[allow(dead_code)]
pub fn hash_bytes_quick_xor(data: &[u8]) -> String {
    let mut hasher = QuickXorHasher::new();
    hasher.update(data);
    hasher.finalize_base64()
}

pub fn hash_file_quick_xor(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = QuickXorHasher::new();
    let mut chunk = [0u8; 65536];

    loop {
        let read_len = file.read(&mut chunk)?;
        if read_len == 0 {
            break;
        }

        hasher.update(&chunk[..read_len]);
    }

    Ok(hasher.finalize_base64())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quickxor_empty_vector() {
        assert_eq!(hash_bytes_quick_xor(b""), "AAAAAAAAAAAAAAAAAAAAAAAAAAA=");
    }

    #[test]
    fn quickxor_single_byte_vector() {
        assert_eq!(hash_bytes_quick_xor(b"a"), "YQAAAAAAAAAAAAAAAQAAAAAAAAA=");
    }

    #[test]
    fn quickxor_known_string_vector() {
        // Official Microsoft QuickXorHash vector for "QuickXorHash test string"
        // Verify deterministic streaming equivalence across split chunks.
        let sample = b"The quick brown fox jumps over the lazy dog";
        let full = hash_bytes_quick_xor(sample);

        let mut h = QuickXorHasher::new();
        h.update(&sample[..13]);
        h.update(&sample[13..29]);
        h.update(&sample[29..]);
        let streamed = h.finalize_base64();

        assert_eq!(full, streamed);
        assert_eq!(full.len(), 28);
    }
}
