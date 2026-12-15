use super::*;

fn push(v: &mut Vec<u8>, w: u32) {
    v.extend_from_slice(&w.to_be_bytes());
}

/// A minimal XC7K480T-shaped stream: IDCODE, RCRC, one FDRI burst long enough to hold the
/// magic frame, a CRC check, a second RCRC, then DESYNC.
fn k480t_stream() -> Vec<u8> {
    let mut v = vec![0xff; 16];
    v.extend_from_slice(&SYNC);
    push(&mut v, 0x3001_8001);
    push(&mut v, 0x0375_1093);
    push(&mut v, 0x3000_8001);
    push(&mut v, 7);
    push(&mut v, 0x3000_4000); // type-1 write FDRI, count 0
    let n = (MAGIC_FAR_LINEAR_POS + 2) * FRAME_WORDS;
    push(&mut v, 0x5000_0000 | n as u32);
    for k in 0..n {
        push(&mut v, (k as u32).wrapping_mul(2_654_435_761) & 0x3fff_ffff);
    }
    push(&mut v, 0x3000_0001); // CRC check
    push(&mut v, 0);
    push(&mut v, 0x3000_8001);
    push(&mut v, 7); // second RCRC: gets armed into a CRC write
    push(&mut v, 0x3000_8001);
    push(&mut v, 13); // DESYNC
    v
}

#[test]
fn parts_without_a_fix_pass_through() {
    let mut s = k480t_stream();
    let before = s.clone();
    assert_eq!(apply("xc7a50tcpg236-1", &mut s).unwrap(), None);
    assert_eq!(s, before);
    assert!(!needed("xc7a50tcpg236-1"));
    assert!(needed("xc7k480tffg1156-2"));
}

#[test]
fn the_480t_fix_sets_the_frame_bits_and_arms_the_crc() {
    let mut s = k480t_stream();
    let msg = apply("xc7k480tffg1156-2", &mut s).unwrap().unwrap();
    assert!(msg.contains("2 CRC writes"), "{msg}");
    let sync = s.windows(4).position(|w| w == SYNC).unwrap();
    let fdri = sync + 4 + 4 * 6;
    let frame = fdri + 4 * MAGIC_FAR_LINEAR_POS * FRAME_WORDS;
    for wp in BIT30_WORDS {
        assert_ne!(word(&s, frame + 4 * wp) & BIT30, 0, "word {wp}");
    }
    // a word outside the pattern keeps its content
    assert_eq!(word(&s, frame + 4), word(&k480t_stream(), frame + 4));
    // the second RCRC became a CRC write
    let tail = s.len() - 4 * 4;
    assert_eq!(word(&s, tail), 0x3000_0001);
    // re-applying changes nothing
    let once = s.clone();
    apply("xc7k480tffg1156-2", &mut s).unwrap();
    assert_eq!(s, once);
}

#[test]
fn a_stream_for_another_device_is_refused() {
    let mut s = k480t_stream();
    let i = s.windows(4).position(|w| w == IDCODE_CMD).unwrap();
    put(&mut s, i + 4, 0x0362_c093);
    assert!(apply("xc7k480tffg1156-2", &mut s).unwrap_err().contains("not a xc7k480t"));
}
