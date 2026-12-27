//! Pictures as PNG files, without a library for it: rows as the difference with the row above, packed with the fixed codes of deflate.

use std::path::Path;

use anyhow::{Context, Result, ensure};

/// `pixels` are red, green and blue, rows from the top.
pub fn save(path: &Path, [width, height]: [u32; 2], pixels: &[u8]) -> Result<()> {
    ensure!(pixels.len() == (width * height * 3) as usize && width > 0, "{} bytes are no picture of {width} x {height}", pixels.len());
    std::fs::write(path, pack([width, height], pixels)).with_context(|| format!("writing {}", path.display()))
}

fn pack([width, height]: [u32; 2], pixels: &[u8]) -> Vec<u8> {
    let row = width as usize * 3;
    let mut plain = Vec::with_capacity((row + 1) * height as usize);
    for y in 0..height as usize {
        let here = &pixels[y * row..(y + 1) * row];
        plain.push(4u8);
        for x in 0..row {
            let left = if x >= 3 { here[x - 3] } else { 0 };
            let (up, corner) = if y > 0 { (pixels[(y - 1) * row + x], if x >= 3 { pixels[(y - 1) * row + x - 3] } else { 0 }) } else { (0, 0) };
            plain.push(here[x].wrapping_sub(paeth(left, up, corner)));
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut head = Vec::new();
    head.extend(width.to_be_bytes());
    head.extend(height.to_be_bytes());
    head.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &head);
    let mut packed = vec![0x78, 0x01];
    packed.extend(deflate(&plain));
    packed.extend(adler(&plain).to_be_bytes());
    chunk(&mut out, b"IDAT", &packed);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let (a, b, c) = (i32::from(left), i32::from(up), i32::from(corner));
    let guess = a + b - c;
    let [pa, pb, pc] = [a, b, c].map(|it| (guess - it).abs());
    if pa <= pb && pa <= pc {
        left
    } else if pb <= pc {
        up
    } else {
        corner
    }
}

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_be_bytes());
    let first = out.len();
    out.extend(name);
    out.extend(bytes);
    let sum = crc(&out[first..]);
    out.extend(sum.to_be_bytes());
}

fn crc(bytes: &[u8]) -> u32 {
    let table: [u32; 256] = std::array::from_fn(|it| (0..8).fold(it as u32, |c, _| if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 }));
    !bytes.iter().fold(!0u32, |c, it| table[((c ^ u32::from(*it)) & 255) as usize] ^ (c >> 8))
}

fn adler(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for part in bytes.chunks(5000) {
        for it in part {
            a += u32::from(*it);
            b += a;
        }
        (a, b) = (a % 65521, b % 65521);
    }
    b << 16 | a
}

struct Bits {
    out: Vec<u8>,
    held: u64,
    many: u32,
}

impl Bits {
    /// The lowest bit first.
    fn put(&mut self, bits: u32, many: u32) {
        self.held |= u64::from(bits) << self.many;
        self.many += many;
        while self.many >= 8 {
            self.out.push(self.held as u8);
            (self.held, self.many) = (self.held >> 8, self.many - 8);
        }
    }

    /// A code of deflate, the highest bit first.
    fn code(&mut self, code: u32, many: u32) {
        self.put(code.reverse_bits() >> (32 - many), many);
    }

    fn symbol(&mut self, it: u32) {
        match it {
            0..=143 => self.code(0x30 + it, 8),
            144..=255 => self.code(0x190 + it - 144, 9),
            256..=279 => self.code(it - 256, 7),
            _ => self.code(0xc0 + it - 280, 8),
        }
    }
}

/// The symbol of a length or a distance, how many more bits it has, and what stands in those.
fn step(value: u32, first: u32, group: u32) -> (u32, u32, u32) {
    let off = value - first;
    let whole = 1 << group;
    if off < 2 * whole {
        return (off, 0, 0);
    }
    let more = 31 - off.leading_zeros() - group;
    ((more << group) + (off >> more), more, off & ((1 << more) - 1))
}

fn deflate(bytes: &[u8]) -> Vec<u8> {
    const LONGEST: usize = 258;
    const FAR: usize = 32768;
    let mut out = Bits { out: Vec::with_capacity(bytes.len() / 3), held: 0, many: 0 };
    out.put(1, 1);
    out.put(1, 2);
    let mut last = vec![usize::MAX; 1 << 15];
    let hash = |at: usize| (u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]).wrapping_mul(0x9e37_79b1) >> 17) as usize;
    let mut at = 0;
    while at < bytes.len() {
        let mut long = 0;
        let mut back = 0;
        if at + 4 <= bytes.len() {
            let key = hash(at);
            let before = std::mem::replace(&mut last[key], at);
            if before != usize::MAX && at - before <= FAR {
                long = bytes[before..].iter().zip(&bytes[at..]).take(LONGEST).take_while(|(a, b)| a == b).count();
                back = at - before;
            }
        }
        if long < 4 {
            out.symbol(u32::from(bytes[at]));
            at += 1;
            continue;
        }
        if long == LONGEST {
            out.symbol(285);
        } else {
            let (symbol, more, rest) = step(long as u32, 3, 2);
            out.symbol(257 + symbol);
            out.put(rest, more);
        }
        let (symbol, more, rest) = step(back as u32, 1, 1);
        out.code(symbol, 5);
        out.put(rest, more);
        for skipped in at + 1..(at + long).min(bytes.len().saturating_sub(3)) {
            last[hash(skipped)] = skipped;
        }
        at += long;
    }
    out.symbol(256);
    out.put(0, 7);
    out.out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads only what [`deflate`] writes: one block with the fixed codes.
    fn inflate(bytes: &[u8]) -> Vec<u8> {
        let mut at = 0usize;
        let mut bit = || {
            at += 1;
            u32::from(bytes[(at - 1) / 8] >> ((at - 1) % 8) & 1)
        };
        let mut low = |many: u32| (0..many).fold(0, |sum, k| sum | bit() << k);
        assert_eq!((low(1), low(2)), (1, 1));
        let mut out: Vec<u8> = Vec::new();
        loop {
            let mut code = 0;
            for _ in 0..7 {
                code = code << 1 | low(1);
            }
            let symbol = if code < 24 {
                256 + code
            } else {
                code = code << 1 | low(1);
                match code {
                    0x30..=0xbf => code - 0x30,
                    0xc0..=0xc7 => 280 + code - 0xc0,
                    _ => 144 + (code << 1 | low(1)) - 0x190,
                }
            };
            match symbol {
                0..=255 => out.push(symbol as u8),
                256 => return out,
                _ => {
                    let read = |symbol: u32, first: u32, group: u32, low: &mut dyn FnMut(u32) -> u32| {
                        if symbol < 2 << group {
                            return first + symbol;
                        }
                        let more = (symbol >> group) - 1;
                        first + (((1 << group) + (symbol & ((1 << group) - 1))) << more) + low(more)
                    };
                    let long = if symbol == 285 { 258 } else { read(symbol - 257, 3, 2, &mut low) };
                    let mut code = 0;
                    for _ in 0..5 {
                        code = code << 1 | low(1);
                    }
                    let back = read(code, 1, 1, &mut low) as usize;
                    for _ in 0..long {
                        out.push(out[out.len() - back]);
                    }
                }
            }
        }
    }

    #[test]
    fn what_was_packed_comes_out_as_it_was() {
        let mut state = 7u32;
        let mut noise = |many: usize, among: u32| -> Vec<u8> {
            (0..many)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    ((state >> 16) % among) as u8
                })
                .collect()
        };
        let far = [noise(300, 256), vec![0; 40000], noise(300, 256)].concat();
        for bytes in [vec![], vec![1, 2, 3], vec![9; 5000], noise(40000, 3), noise(9000, 256), far] {
            assert_eq!(inflate(&deflate(&bytes)), bytes);
        }
        assert!(deflate(&[9; 5000]).len() < 60);
    }

    #[test]
    fn the_sums_are_the_ones_everybody_uses() {
        assert_eq!(crc(b"123456789"), 0xcbf4_3926);
        assert_eq!(adler(b"Wikipedia"), 0x11e6_0398);
    }
}
