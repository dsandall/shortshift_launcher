//! bitfix — part-specific fixes an open-flow bitstream needs before the device will run it,
//! applied in place (`shortshift bitfix --part <part> <file.bit>`; the openxc7 flow calls it
//! after bitgen). Parts without a fix pass through untouched.
//!
//! XC7K480T: the startup sequencer never leaves phase 0 unless bit 30 is set in the per-IOB
//! words of one frame of the configuration-bank IO column (FAR 0x400026). Vivado writes
//! those bits in every bitstream; prjxray does not. The fix ORs Vivado's bit-30 pattern into
//! that frame (keeping the design's own content there) and re-arms the configuration CRCs.
//! Found by hardware bisection on an XC7K480T-2FFG1156.

const SYNC: [u8; 4] = [0xaa, 0x99, 0x55, 0x66];
const IDCODE_CMD: [u8; 4] = [0x30, 0x01, 0x80, 0x01];

/// One fix, and the device IDCODE (stream form, no revision nibble) it is valid for.
struct Fix {
    device_prefix: &'static str,
    idcode: u32,
    apply: fn(&mut [u8]) -> Result<String, String>,
}

const FIXES: &[Fix] = &[Fix {
    device_prefix: "xc7k480t",
    idcode: 0x0375_1093,
    apply: eos_xc7k480t,
}];

fn fix_for(part: &str) -> Option<&'static Fix> {
    let part = part.to_ascii_lowercase();
    FIXES.iter().find(|f| part.starts_with(f.device_prefix))
}

/// Whether `part`'s open-flow bitstreams need a fix.
pub fn needed(part: &str) -> bool {
    fix_for(part).is_some()
}

fn word(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(data[at..at + 4].try_into().expect("4 bytes"))
}

fn put(data: &mut [u8], at: usize, w: u32) {
    data[at..at + 4].copy_from_slice(&w.to_be_bytes());
}

fn stream_idcode(data: &[u8]) -> Option<u32> {
    let i = data.windows(4).position(|w| w == IDCODE_CMD)?;
    (i + 8 <= data.len()).then(|| word(data, i + 4))
}

/// Apply `part`'s fix to `data` in place. `Ok(None)` when the part needs none.
pub fn apply(part: &str, data: &mut [u8]) -> Result<Option<String>, String> {
    let Some(fix) = fix_for(part) else {
        return Ok(None);
    };
    match stream_idcode(data) {
        Some(id) if id & 0x0fff_ffff == fix.idcode => {}
        Some(id) => {
            return Err(format!(
                "bitstream IDCODE {id:08x} is not a {} ({:08x}); refusing to patch it",
                fix.device_prefix, fix.idcode
            ));
        }
        None => return Err("bitstream has no IDCODE write; not patching it".into()),
    }
    (fix.apply)(data).map(Some)
}

/// Apply `part`'s fix to the file at `path`, rewriting it atomically.
pub fn fix_file(part: &str, path: &std::path::Path) -> Result<Option<String>, String> {
    let mut data =
        std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let msg = apply(part, &mut data)?;
    if msg.is_some() {
        crate::fs_state::atomic_write(path, &data)?;
    }
    Ok(msg)
}

// ── XC7K480T: the startup (EOS) bit ─────────────────────────────────────────────────────

/// Frame 0x400026's position in the 46,368-frame padded FDRI walk.
const MAGIC_FAR_LINEAR_POS: usize = 17070;
const FRAME_WORDS: usize = 101;
/// Word positions carrying bit 30 in Vivado's config-bank default frame.
const BIT30_WORDS: [usize; 58] = [
    0, 3, 4, 5, 7, 8, 9, 11, 12, 13, 15, 16, 19, 20, 21, 23, 24, 25, 27, 28, 29, 31, 32, 33,
    35, 36, 40, 44, 48, 53, 57, 60, 61, 62, 64, 65, 68, 69, 70, 72, 73, 74, 76, 77, 78, 80,
    81, 82, 84, 85, 86, 89, 92, 93, 94, 96, 97, 98,
];
const BIT30: u32 = 0x4000_0000;
const POLY: u32 = 0x82F6_3B78;

fn table(steps: usize, n: usize) -> Vec<u32> {
    (0..n as u32)
        .map(|i| {
            let mut c = i;
            for _ in 0..steps {
                c = if c & 1 != 0 { (c >> 1) ^ POLY } else { c >> 1 };
            }
            c
        })
        .collect()
}

/// The 7-series configuration CRC over `words` written to register `addr`.
fn crc_words(t8: &[u32], t5: &[u32], mut crc: u32, addr: u32, words: &[u32]) -> u32 {
    for &d in words {
        crc ^= d;
        for _ in 0..4 {
            crc = (crc >> 8) ^ t8[(crc & 0xff) as usize];
        }
        crc = (crc >> 5) ^ t5[((crc ^ addr) & 0x1f) as usize];
    }
    crc
}

fn eos_xc7k480t(data: &mut [u8]) -> Result<String, String> {
    let sync = data
        .windows(4)
        .position(|w| w == SYNC)
        .ok_or("no sync word")?;
    let start = sync + 4;
    // pass 1: OR the bit-30 pattern into the magic frame inside the FDRI payload
    let mut j = start;
    let mut injected = false;
    while j + 4 <= data.len() {
        let w = word(data, j);
        j += 4;
        match w >> 29 {
            1 => {
                if (w >> 27) & 3 == 2 && w & 0x7ff != 0 {
                    j += 4 * (w & 0x7ff) as usize;
                }
            }
            2 => {
                let cnt = (w & 0x07ff_ffff) as usize;
                if cnt < (MAGIC_FAR_LINEAR_POS + 1) * FRAME_WORDS {
                    return Err("FDRI payload too short for a XC7K480T".into());
                }
                let off = j + MAGIC_FAR_LINEAR_POS * FRAME_WORDS * 4;
                if off + FRAME_WORDS * 4 > data.len() {
                    return Err("bitstream truncated inside the FDRI payload".into());
                }
                for wp in BIT30_WORDS {
                    let at = off + 4 * wp;
                    let v = word(data, at);
                    put(data, at, v | BIT30);
                }
                injected = true;
                break;
            }
            _ => {}
        }
    }
    if !injected {
        return Err("no type-2 FDRI payload found".into());
    }
    // pass 2: recompute the CRC writes and arm every RCRC after the first
    let (t8, t5) = (table(8, 256), table(5, 32));
    let (mut crc, mut rcrc, mut fixed) = (0u32, 0u32, 0u32);
    let mut i = start;
    let words_at = |data: &[u8], at: usize, n: usize| -> Vec<u32> {
        (0..n).map(|k| word(data, at + 4 * k)).collect()
    };
    while i + 4 <= data.len() {
        let off = i;
        let w = word(data, i);
        i += 4;
        match w >> 29 {
            1 => {
                let (op, reg, cnt) = ((w >> 27) & 3, (w >> 13) & 0x1f, (w & 0x7ff) as usize);
                if op == 2 && cnt != 0 {
                    if i + 4 * cnt > data.len() {
                        return Err("bitstream truncated inside a packet".into());
                    }
                    let words = words_at(data, i, cnt);
                    if reg == 0 {
                        put(data, i, crc);
                        crc = 0;
                        fixed += 1;
                    } else if reg == 4 && words[0] == 7 {
                        rcrc += 1;
                        if rcrc > 1 {
                            put(data, off, 0x3000_0001);
                            put(data, off + 4, crc);
                            fixed += 1;
                        }
                        crc = 0;
                    } else if reg == 4 && words[0] == 13 {
                        break;
                    } else {
                        crc = crc_words(&t8, &t5, crc, reg, &words);
                    }
                    i += 4 * cnt;
                }
            }
            2 => {
                let cnt = (w & 0x07ff_ffff) as usize;
                if i + 4 * cnt > data.len() {
                    return Err("bitstream truncated inside the FDRI payload".into());
                }
                crc = crc_words(&t8, &t5, crc, 2, &words_at(data, i, cnt));
                i += 4 * cnt;
            }
            _ => {}
        }
    }
    Ok(format!(
        "XC7K480T startup bit-30 pattern set in frame 0x400026, {fixed} CRC writes armed/fixed"
    ))
}

#[cfg(test)]
#[path = "tests/bitfix_tests.rs"]
mod tests;
