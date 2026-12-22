//! Keychron Link 1K (D030). The HID descriptor maximum is not the wire size.
//! A successful GetFeature can still be the previous reply.
use super::*;
use anyhow::{Context, Result, ensure};
use std::time::Duration;

fn send(f: &File, b: &[u8]) -> Result<()> {
    ensure!(matches!((b[0], b.len()), (0x51, 21) | (0x52, 65)));
    ensure!(
        unsafe { HidD_SetFeature(f.as_raw_handle(), b.as_ptr().cast(), b.len() as _) },
        "radio send failed"
    );
    Ok(())
}
fn ready(f: &File) -> Result<()> {
    let start = Instant::now();
    let mut pending = false;
    let mut b = [0; 33];
    while let Some(ms) = 400u32.checked_sub(start.elapsed().as_millis() as u32) {
        let n = transfer(f, &mut b, false, ms).context("receiver disconnected")?;
        if n == 0 {
            break;
        }
        match &b[..n] {
            [0x54, 0xe4, 0, ..] => pending = true,
            [0x54, 0xe4, 1, ..] if pending => return Ok(()),
            [0x54, 0xe4, 2 | 4, ..] => pending = false,
            _ => {}
        }
    }
    anyhow::bail!("no fresh 1K reply")
}
fn matches_reply(b: &[u8], id: u8, cmd: u8) -> bool {
    b.len() == if id == 0x51 { 21 } else { 65 } && b.starts_with(&[id, cmd])
}
fn read(f: &File, cmd: u8) -> Result<Vec<u8>> {
    let (id, n) = match cmd {
        3 | 4 | 6 | 7 => (0x51, 21),
        0x67 => (0x52, 65),
        _ => anyhow::bail!("unsupported query"),
    };
    let mut b = vec![0; n];
    b[0] = id;
    b[1] = cmd;
    send(f, &b)?;
    if cmd != 3 {
        ready(f)?;
    }
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(15));
        b.fill(0);
        b[0] = id;
        if unsafe { HidD_GetFeature(f.as_raw_handle(), b.as_mut_ptr().cast(), n as _) }
            && matches_reply(&b, id, cmd)
        {
            return Ok(b);
        }
    }
    anyhow::bail!("receiver GetFeature mismatch")
}
fn linked(b: &[u8]) -> Option<(u8, bool)> {
    let v = status(b)?;
    (b[10] & 15 == 9).then_some(v)
}
fn paired_reply(b: &[u8]) -> bool {
    b.starts_with(&[0x51, 3, 1, 0x34, 0x34, 0x3f, 0xd0])
}
fn paired(f: &File) -> Result<()> {
    let b = read(f, 3)?;
    ensure!(paired_reply(&b), "not M6 1K");
    Ok(())
}
pub(super) fn info(f: &File) -> Result<(u8, bool)> {
    linked(&read(f, 6)?).context("inactive mouse")
}
pub(super) fn snapshot(f: &File) -> Result<Vec<u8>> {
    paired(f)?;
    let (pct, _) = info(f)?;
    ensure!(pct >= 20, "battery below 20%");
    ensure!(&read(f, 4)?[2..9] == b"\x060.1.7\0", "firmware");
    let rates = read(f, 7)?;
    let profile = read(f, 0x67)?;
    Ok([rates, profile].concat())
}
pub(super) fn write(f: &File, b: &[u8; 21]) -> Result<()> {
    ensure!(b[..2] == [0x51, 0x41]);
    // 0x41 may omit E4 even when both rate slots have changed. The caller
    // verifies the full snapshot after a settling delay, never resending.
    send(f, b)
}
pub(super) fn poll(f: &File, previous: Reading, session: u64) -> Reading {
    let mut r = Reading {
        present: true,
        listening: true,
        waiting: true,
        session,
        ..Default::default()
    };
    if paired(f).is_err() {
        return Reading {
            waiting: true,
            listening: true,
            ..Default::default()
        };
    }
    if previous.session == session {
        r.percent = previous.percent;
        r.at = previous.at;
        r.rates = previous.rates;
        r.supported = previous.supported;
    }
    let Ok((percent, charging)) = info(f) else {
        return r;
    };
    r.at = jiff::Timestamp::now().as_second();
    r.percent = Some(percent);
    r.flag = Some(charging);
    r.listening = false;
    let Ok(fw) = read(f, 4) else { return r };
    if &fw[2..9] != b"\x060.1.7\0" {
        r.supported = false;
        r.rates = [None; 2];
        return r;
    }
    let Ok(b) = read(f, 7) else { return r };
    r.rates = [b[3], b[4]].map(|x| M6.get((x >> 4) as usize).copied());
    r.supported =
        b[2] == 0 && b[3] >> 4 == b[4] >> 4 && matches!(b[3] >> 4, 0..=2) && b[5] >> 4 == 0;
    r.waiting = percent < 20;
    r
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pairing_requires_exact_model() {
        assert!(paired_reply(&[0x51, 3, 1, 0x34, 0x34, 0x3f, 0xd0]));
        assert!(!paired_reply(&[0x51, 3, 1, 0x34, 0x34, 0x30, 0xd0]));
        assert!(!paired_reply(&[0x54, 0xe2, 1, 1, 0, 74, 2, 2]));
    }
    #[test]
    fn stale_or_unlinked_status_is_rejected() {
        let mut b = [0u8; 21];
        b[..13].copy_from_slice(&[0x51, 6, 1, 0, 52, 52, 63, 208, 7, 1, 9, 100, 0]);
        assert!(matches_reply(&b, 0x51, 6));
        assert!(!matches_reply(&b, 0x51, 7));
        assert!(!matches_reply(&b[..10], 0x51, 6));
        assert_eq!(linked(&b), Some((100, false)));
        b[10] = 1;
        assert_eq!(linked(&b), None);
        b[10] = 9;
        b[6] = 0x33;
        assert_eq!(linked(&b), None);
    }
    #[test]
    #[ignore = "read-only 2.4 GHz check"]
    fn probe_radio() -> Result<()> {
        let all = paths().context("paths")?;
        ensure!(discover(2, &all).is_empty(), "USB");
        let p = discover(3, &all);
        ensure!(p.len() == 1);
        let f = open(3, &p[0]).context("open")?;
        paired(&f)?;
        println!("M6 {:?}", info(&f)?);
        let a = snapshot(&f)?;
        ensure!(a == snapshot(&f)?);
        println!("wireless {:x?} stable", &a[..6]);
        Ok(())
    }
}
