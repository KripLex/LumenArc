//! HID packet encoding. Real writes are constrained and verified in hid/config.rs.
//! Never infer write capability from successful decoding.
use super::{M6, MX};

fn index(table: &[u16], hz: u16) -> Option<u8> {
    table.iter().position(|&v| v == hz).map(|v| v as u8)
}

pub(super) fn mx_frames(
    profile: u8,
    original: &[u8; 64],
    wireless: bool,
    hz: u16,
) -> Option<Vec<[u8; 64]>> {
    let mut data = *original;
    data[0x35 + usize::from(wireless)] = index(MX, hz)?;
    let mut start = [0u8; 64];
    start[0] = 4;
    start[1] = 1;
    start[3] = 1;
    let mut frames = vec![start];
    let size = if wireless { 24 } else { 56 };
    let mut b = [0u8; 64]; // CHERRY reuses the preceding payload tail on the final short segment.
    for (i, chunk) in data[..56].chunks(size).enumerate() {
        let base = u16::from(profile) * 64 + (i * size) as u16;
        b[0] = 4;
        b[3] = 6;
        b[4] = chunk.len() as u8;
        b[5..7].copy_from_slice(&base.to_le_bytes());
        b[7] = 0x55;
        b[8..8 + chunk.len()].copy_from_slice(chunk);
        let sum: u16 = b[3..].iter().map(|&v| u16::from(v)).sum();
        b[1..3].copy_from_slice(&sum.to_le_bytes());
        frames.push(b);
    }
    start[1] = 2;
    start[3] = 2;
    frames.push(start);
    Some(frames)
}

pub(super) fn m6_frame(hz: u16) -> Option<[u8; 21]> {
    let rr = index(M6, hz)?;
    let mut b = [0; 21];
    b[..11].copy_from_slice(&[0x51, 0x41, rr, rr, rr, 0x7d, 0, 0xf4, 1, 0xe8, 3]);
    Some(b)
}

// M6 Classic 0.1.7 updates both transport rates with the same 21-byte report.
pub fn simulate(model: usize, rates: [Option<u16>; 2], hz: u16) -> Option<[Option<u16>; 2]> {
    if model == 1 {
        let b = m6_frame(hz)?;
        return Some([
            M6.get(b[2] as usize).copied(),
            M6.get(b[3] as usize).copied(),
        ]);
    }
    let mut profile = [0xa5; 64];
    profile[0x35] = index(MX, rates[0]?)?;
    profile[0x36] = index(MX, rates[1]?)?;
    let frames = mx_frames(0, &profile, false, hz)?;
    profile[..56].copy_from_slice(&frames[1][8..]);
    Some([profile[0x35], profile[0x36]].map(|v| MX.get(v as usize).copied()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wireless_preserves_every_other_byte() {
        let backup = std::array::from_fn(|i| i as u8);
        let frames = mx_frames(2, &backup, true, 500).unwrap();
        assert_eq!(frames.len(), 5);
        let mut readback = backup;
        for b in &frames[1..4] {
            let off = u16::from_le_bytes([b[5], b[6]]) as usize - 128;
            let len = b[4] as usize;
            assert!(len <= 24);
            assert_eq!(
                u16::from_le_bytes([b[1], b[2]]),
                b[3..].iter().map(|&v| u16::from(v)).sum::<u16>()
            );
            readback[off..off + len].copy_from_slice(&b[8..8 + len]);
        }
        let mut expected = backup;
        expected[0x36] = 2;
        assert_eq!(readback, expected);
    }
    #[test]
    fn classic_linked_slots() {
        assert_eq!(simulate(1, [Some(1000); 2], 125), Some([Some(125); 2]));
        assert!(m6_frame(250).is_none());
        assert!(mx_frames(0, &[0; 64], false, 777).is_none());
    }
}
