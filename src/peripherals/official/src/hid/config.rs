use super::*;
use anyhow::{Context, Result, ensure};

fn keyboard(f: &File, split: usize) -> Result<Vec<u8>> {
    let profile = mx(f, 5, 1, 0).context("profile")?[8];
    let mut block = [0; 64];
    for (i, slice) in block.chunks_mut(split).enumerate() {
        let n = slice.len();
        let frame = mx(f, 5, n as u8, 64 * u16::from(profile) + (i * split) as u16)
            .context("profile segment")?;
        slice.copy_from_slice(&frame[8..8 + n])
    }
    ensure!(mx(f, 5, 1, 0).context("profile check")?[8] == profile);
    Ok([&[profile][..], &block].concat())
}
fn snapshot(i: usize, f: &File) -> Result<Vec<u8>> {
    match i {
        0 | 1 => {
            let data = keyboard(f, 24)?;
            ensure!(data == keyboard(f, 16)?, "unstable keyboard");
            Ok(data)
        }
        2 => {
            let fw = feature(f, 4).context("firmware")?;
            ensure!(&fw[2..9] == b"\x060.1.7\0");
            let state = feature(f, 6).context("M6 status")?;
            ensure!(
                state[..3] == [0x51, 6, 1]
                    && state[4..8] == [0x34, 0x34, 0x3f, 0xd0]
                    && state[11] <= 100,
                "invalid M6 status"
            );

            let rates = feature(f, 7).context("M6 status")?;
            let profile = read_feature(f, 0x52, 0x67).context("M6 profile")?;
            Ok([&rates[..], &profile[..]].concat())
        }
        3 => radio::snapshot(f),
        _ => anyhow::bail!("unsupported interface"),
    }
}
fn backup(path: &std::path::Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut out = OpenOptions::new().write(true).create_new(true).open(path)?;
    let result = (|| -> Result<()> {
        out.write_all(data)?;
        out.sync_all()?;
        drop(out);
        ensure!(std::fs::read(path)? == data);
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}
fn target(i: usize, a: &[u8], hz: u16) -> Result<Vec<u8>> {
    let mut b = a.to_vec();
    ensure!(verified_rates(i).contains(&hz));
    match i {
        0 | 1 => {
            ensure!(a.len() == 65 && a[0] == 0 && a[54] <= 6 && a[55] <= 3);
            let slot = 54 + i;
            ensure!(verified_rates(i).contains(&MX[a[slot] as usize]));
            b[slot] = MX
                .iter()
                .position(|&v| v == hz)
                .context("invalid keyboard rate")? as u8;
        }
        2 | 3 => {
            let stride = if i == 2 { 1001 } else { 21 };
            ensure!(a.len() == if i == 2 { 2002 } else { 86 });
            ensure!(a[2] == 0 && a[stride + 2] == 0);
            let old = a[3] >> 4;
            ensure!(
                a[stride + 3..stride + 6].iter().all(|v| v >> 4 == 2),
                "unsupported M6 profile"
            );
            ensure!(
                M6.get(old as usize)
                    .is_some_and(|hz| verified_rates(i).contains(hz))
                    && a[5] >> 4 == 0
            );
            let index = M6.iter().position(|v| *v == hz).context("invalid rate")? as u8;
            for j in [3, 4] {
                ensure!(a[j] >> 4 == old);
                b[j] = a[j] & 15 | (index << 4);
            }
        }
        _ => anyhow::bail!("unsupported"),
    }
    Ok(b)
}
fn delay(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms))
}
// Both MX transports share the final 8-byte segment. Never submit the
// other 48 bytes (lighting, sleep timers and other independent settings).
fn keyboard_tail(i: usize, a: &[u8], hz: u16) -> Result<[u8; 64]> {
    ensure!(i <= 1);
    let desired = target(i, a, hz)?;
    let mut tail = request(6, 8, 0x30);
    tail[7] = 0x55;
    tail[8..16].copy_from_slice(&desired[49..57]);
    let sum = tail[3..].iter().map(|&v| u16::from(v)).sum::<u16>();
    tail[1..3].copy_from_slice(&sum.to_le_bytes());
    Ok(tail)
}
fn send_keyboard(i: usize, f: &File, a: &[u8], hz: u16) -> Result<()> {
    let tail = keyboard_tail(i, a, hz)?;
    ensure!(
        mx(f, 0x1a, 3, 0).is_some_and(|r| (20..=100).contains(&r[8]) && r[9] == u8::from(i == 0)),
        "power or link"
    );
    exchange_mx(f, request(1, 0, 0)).context("start")?;
    let result = (|| -> Result<()> {
        ensure!(keyboard(f, 24)? == a, "configuration changed");
        exchange_mx(f, tail).context("MX rate segment")?;
        Ok(())
    })();
    delay(10);
    let end = exchange_mx(f, request(2, 0, 0));
    result?;
    ensure!(end.is_some(), "end");
    Ok(())
}

fn send_mouse(i: usize, f: &File, a: &[u8], hz: u16) -> Result<()> {
    let expected = target(i, a, hz)?;
    let frame = packets::m6_frame(hz).context("rate")?;
    ensure!(frame[2] == expected[3] >> 4 && frame[3] == expected[4] >> 4);
    ensure!(snapshot(i, f)? == a, "profile changed");
    if i == 3 {
        ensure!(discover(2, &paths().context("paths")?).is_empty());
        return radio::write(f, &frame);
    }
    ensure!(
        unsafe { HidD_SetFeature(f.as_raw_handle(), frame.as_ptr().cast(), frame.len() as _) },
        "SetFeature failed: {}",
        std::io::Error::last_os_error()
    );
    Ok(())
}

// Use a create-new journal before issuing a write. A crash or uncertain
// reply leaves the journal in place and blocks all subsequent writes.
pub(super) fn apply(
    i: usize,
    f: &File,
    from: u16,
    to: u16,
    folder: &std::path::Path,
    current_plan: impl Fn() -> bool,
) -> Result<bool> {
    ensure!([from, to].iter().all(|hz| verified_rates(i).contains(hz)));
    let original = snapshot(i, f)?;
    let desired = target(i, &original, to)?;
    ensure!(target(i, &desired, from)? == original, "档位已变化");
    if desired == original {
        return Ok(true);
    }
    if i <= 1 {
        ensure!(original[3] != 0 && original[22] == 0, "请先唤醒键盘");
    }
    ensure!(snapshot(i, f)? == original, "配置不稳定");
    ensure!(
        !folder.join(format!("pending-{}.bin", i ^ 1)).try_exists()?,
        "另一接口有未确认写入"
    );
    let pending = folder.join(format!("pending-{i}.bin"));
    let last = folder.join(format!("last-{i}.bin"));
    std::fs::create_dir_all(folder)?;
    backup(&pending, &original).context("无法保存备份或上次写入未确认")?;
    // Cancellation is safe until the transaction starts. After that always
    // complete the device protocol and verify the resulting snapshot.
    if !current_plan() {
        std::fs::remove_file(&pending)?;
        return Ok(false);
    }
    let sent = match i {
        0 | 1 => send_keyboard(i, f, &original, to),
        2 | 3 => send_mouse(i, f, &original, to),
        _ => unreachable!(),
    };
    delay(500);
    let current = snapshot(i, f).or_else(|_| {
        delay(450);
        snapshot(i, f)
    })?;
    if current == original {
        std::fs::remove_file(pending)?;
        anyhow::bail!("配置未生效，已确认原值");
    }
    ensure!(current == desired, "回读不匹配，保留备份");
    sent?;
    if archive_snapshot(&pending, &last, i).is_err() {
        // Hardware already matched. Preserve pending to block further writes.
        ARCHIVE_WARNING.store(true, std::sync::atomic::Ordering::Release);
    }
    Ok(true)
}

pub(crate) static ARCHIVE_WARNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn archive_snapshot(
    pending: &std::path::Path,
    last: &std::path::Path,
    i: usize,
) -> std::io::Result<()> {
    for attempt in 0..=15 {
        if attempt != 0 {
            delay(100);
        }
        if std::fs::rename(pending, last).is_ok() {
            return Ok(());
        }
    }
    let recovery = pending.with_file_name(format!(
        "recovery-{i}-{}-{}.bin",
        std::process::id(),
        jiff::Timestamp::now().as_nanosecond()
    ));
    std::fs::rename(pending, recovery)?;
    ARCHIVE_WARNING.store(true, std::sync::atomic::Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locked_archive_keeps_new_backup() {
        use std::{fs, os::windows::fs::OpenOptionsExt};
        let dir = std::env::temp_dir().join(format!(
            "archive-test-{}-{}",
            std::process::id(),
            jiff::Timestamp::now().as_nanosecond()
        ));
        fs::create_dir(&dir).unwrap();
        let pending = dir.join("pending-2.bin");
        let last = dir.join("last-2.bin");
        fs::write(&pending, b"recent").unwrap();
        fs::write(&last, b"old").unwrap();
        let guard = fs::File::options()
            .read(true)
            .share_mode(1)
            .open(&last)
            .unwrap();
        archive_snapshot(&pending, &last, 2).unwrap();
        assert_eq!(fs::read(&last).unwrap(), b"old");
        let recovered = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("recovery-2-"))
            .unwrap();
        assert_eq!(fs::read(recovered.path()).unwrap(), b"recent");
        drop(guard);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    #[ignore = "Read-only MX 8.3 USB backup"]
    fn mx_usb_backup() -> Result<()> {
        let all = paths().context("paths")?;
        let p = discover(0, &all);
        ensure!(p.len() == 1, "需要唯一的 MX 8.3 USB 接口");
        let f = open(0, &p[0]).context("USB")?;
        let a = snapshot(0, &f)?;
        ensure!(snapshot(0, &f)? == a && keyboard(&f, 8)? == a);
        let rates = mx_rates(&f).context("short read")?;
        ensure!(rates == [a[54], a[55]].map(|v| MX.get(v as usize).copied()));
        let folder = std::path::PathBuf::from("target/hid-review").join(format!(
            "MX-USB-{}",
            jiff::Timestamp::now().as_millisecond()
        ));
        std::fs::create_dir_all(&folder)?;
        backup(&folder.join("before.bin"), &a)?;
        println!(
            "{}: profile {}, light {}/{}, rates {rates:?}, stable",
            folder.display(),
            a[0],
            a[3],
            a[22]
        );
        Ok(())
    }
    #[test]
    fn mx_usb_all_rates_preserve_the_other_fields() {
        let mut saved = std::array::from_fn::<_, 65, _>(|i| i as u8);
        saved[55] = 3;
        for (old, &from) in MX.iter().enumerate() {
            saved[54] = old as u8;
            for (new, &to) in MX.iter().enumerate() {
                let mut expected = saved;
                expected[54] = new as u8;
                let changed = target(0, &saved, to).unwrap();
                assert_eq!(changed, expected);
                assert_eq!(target(0, &changed, from).unwrap(), saved);
                let tail = keyboard_tail(0, &saved, to).unwrap();
                assert_eq!(&tail[3..8], &[6, 8, 0x30, 0, 0x55]);
                assert_eq!(&tail[8..16], &expected[49..57]);
                assert!(tail[16..].iter().all(|&v| v == 0));
                assert_eq!(
                    u16::from_le_bytes([tail[1], tail[2]]),
                    tail[3..].iter().map(|&v| u16::from(v)).sum::<u16>()
                );
            }
        }
        assert!(target(0, &saved, 1500).is_err());
        assert!(target(1, &saved, 8000).is_err());
        saved[54] = 7;
        assert!(target(0, &saved, 1000).is_err());
    }
    #[test]
    fn mx_wireless_round_trips_all_verified_rates() {
        for (old, from) in [125, 250, 500, 1000].into_iter().enumerate() {
            let mut saved = std::array::from_fn::<_, 65, _>(|i| i as u8);
            saved[54] = 5;
            saved[55] = old as u8;
            for (new, to) in [125, 250, 500, 1000].into_iter().enumerate() {
                let mut expected = saved;
                expected[55] = new as u8;
                let changed = target(1, &saved, to).unwrap();
                assert_eq!(changed, expected);
                assert_eq!(target(1, &changed, from).unwrap(), saved);
            }
            assert!(target(1, &saved, 2000).is_err());
            assert!(target(1, &saved[..64], 125).is_err());
        }
    }
    #[test]
    fn rollback_is_byte_exact() {
        let mut a = vec![0; 65];
        a[54] = 5;
        a[55] = 3;
        let b = target(1, &a, 500).unwrap();
        assert_eq!(b[55], 2);
        assert_eq!(target(1, &b, 1000).unwrap(), a);
        a[0] = 1;
        assert!(target(1, &a, 500).is_err());
        let mut m = vec![0; 2002];
        m[3..6].copy_from_slice(&[0x22, 0x22, 2]);
        m[1004..1007].fill(0x22);
        let x = target(2, &m, 500).unwrap();
        assert_eq!(&x[3..6], &[0x12, 0x12, 2]);
        assert_eq!(&x[5..], &m[5..]);
        assert_eq!(target(2, &x, 1000).unwrap(), m);
        let radio = [&m[..21], &m[1001..1066]].concat();
        let changed = target(3, &radio, 500).unwrap();
        assert_eq!(&changed[3..6], &[0x12, 0x12, 2]);
        assert_eq!(target(3, &changed, 1000).unwrap(), radio);
        assert!(target(3, &radio[..85], 500).is_err());
        let slow = target(3, &radio, 125).unwrap();
        assert_eq!(&slow[3..6], &[2, 2, 2]);
        assert_eq!(target(3, &slow, 1000).unwrap(), radio);
        assert_eq!(target(3, &slow, 500).unwrap(), changed);
        assert_eq!(target(3, &changed, 125).unwrap(), slow);
        assert!(target(3, &radio, 250).is_err());
        let usb_slow = target(2, &m, 125).unwrap();
        assert_eq!(&usb_slow[3..6], &[2, 2, 2]);
        assert_eq!(&usb_slow[5..], &m[5..]);
        assert_eq!(target(2, &usb_slow, 1000).unwrap(), m);
        assert_eq!(target(2, &usb_slow, 500).unwrap(), x);
        assert_eq!(target(2, &x, 125).unwrap(), usb_slow);
        assert!(target(2, &m, 250).is_err());
        assert!(target(2, &m[..2001], 125).is_err());
        assert!(target(1, &a, 125).is_err());
        m[4] = 0x12;
        assert!(target(2, &m, 500).is_err());
    }
    #[test]
    #[ignore = "Explicit hardware backup, read-only"]
    fn backup_current() -> Result<()> {
        let folder = std::path::PathBuf::from("target/hid-review").join(format!(
            "snapshot-{}",
            jiff::Timestamp::now().as_millisecond()
        ));
        std::fs::create_dir_all(&folder)?;
        println!("{}", folder.display());
        let all = paths().context("enumerate")?;
        for i in [1, 2] {
            let p = discover(i, &all);
            ensure!(p.len() == 1);
            let f = open(i, &p[0]).context("device")?;
            let a = snapshot(i, &f)?;
            let b = snapshot(i, &f)?;
            let diffs: Vec<_> = a
                .iter()
                .zip(&b)
                .enumerate()
                .filter(|(_, (x, y))| x != y)
                .map(|(k, _)| k)
                .collect();
            println!("device {i}, {} bytes, differences {diffs:?}", a.len());
            if i == 2 {
                println!("M6 {:02x?} {:02x?}", &a[..21], &a[1001..1024]);
            } else {
                println!(
                    "MX profile {}, light {}, rates {:?}",
                    a[0],
                    a[3],
                    &a[54..56]
                );
            }
            ensure!(a == b);
            backup(&folder.join(format!("{i}.bin")), &a)?;
        }
        Ok(())
    }
}
