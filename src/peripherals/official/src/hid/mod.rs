//! Only the four vendor collections documented for MX 8.3 and M6 Classic.
mod bluetooth;
pub(crate) mod config;
mod radio;
use super::*;
use std::{
    fs::{File, OpenOptions},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::Win32::{
    Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*},
    Foundation::*,
    Storage::FileSystem::*,
    System::{IO::*, Threading::*},
};

fn paths() -> Option<Vec<String>> {
    const CR_BUFFER_SMALL: u32 = 0x1A;
    unsafe {
        let mut guid = std::mem::zeroed();
        HidD_GetHidGuid(&mut guid);
        for _ in 0..4 {
            let mut n = 0;
            if CM_Get_Device_Interface_List_SizeW(&mut n, &guid, null(), 0) != 0 {
                return None;
            }
            let mut b = vec![0u16; n as usize];
            let cr = CM_Get_Device_Interface_ListW(&guid, null(), b.as_mut_ptr(), n, 0);
            if cr == CR_BUFFER_SMALL {
                continue;
            }
            if cr != 0 {
                return None;
            }
            return Some(
                b.split(|&x| x == 0)
                    .filter(|s| !s.is_empty())
                    .map(String::from_utf16_lossy)
                    .collect(),
            );
        }
        None
    }
}

const IDS: [(u16, u16); 4] = [
    (0x46a, 0x1da),
    (0x46a, 0x1db),
    (0x3434, 0xd03f),
    (0x3434, 0xd030),
];
fn mx_revision(i: usize, f: &File) -> bool {
    // The tested keyboard and its receiver expose different USB revisions.
    let Some(&expected) = [0x0125, 0x0110].get(i) else {
        return false;
    };
    unsafe {
        let mut a: HIDD_ATTRIBUTES = std::mem::zeroed();
        a.Size = std::mem::size_of_val(&a) as u32;
        HidD_GetAttributes(f.as_raw_handle(), &mut a)
            && (a.VendorID, a.ProductID) == IDS[i]
            && a.VersionNumber == expected
    }
}
fn matches_caps(i: usize, f: &File) -> bool {
    unsafe {
        let h = f.as_raw_handle();
        let mut a: HIDD_ATTRIBUTES = std::mem::zeroed();
        a.Size = std::mem::size_of_val(&a) as _;
        if !HidD_GetAttributes(h, &mut a) || (a.VendorID, a.ProductID) != IDS[i] {
            return false;
        }
        let mut data = 0;
        if !HidD_GetPreparsedData(h, &mut data) {
            return false;
        }
        let mut c: HIDP_CAPS = std::mem::zeroed();
        let ok = HidP_GetCaps(data, &mut c) == HIDP_STATUS_SUCCESS;
        HidD_FreePreparsedData(data);
        ok && match i {
            0 | 1 => {
                c.UsagePage == 0xff1c
                    && c.Usage == 0x92
                    && c.InputReportByteLength == 64
                    && c.OutputReportByteLength == 64
            }
            2 => c.UsagePage == 0x8c && c.FeatureReportByteLength == 1001,
            _ => c.UsagePage == 0x8c && c.InputReportByteLength == 33,
        }
    }
}
fn discover(i: usize, paths: &[String]) -> Vec<String> {
    let (vid, pid) = IDS[i];
    let id = format!("vid_{vid:04x}&pid_{pid:04x}");
    paths
        .iter()
        .filter(|s| {
            s.to_ascii_lowercase().contains(&id)
                && OpenOptions::new()
                    .read(true)
                    .access_mode(0)
                    .open(s)
                    .is_ok_and(|f| matches_caps(i, &f))
        })
        .cloned()
        .collect()
}
fn open(i: usize, path: &str) -> Option<File> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(path)
        .ok()?;
    matches_caps(i, &f).then_some(f)
}

// One outstanding request per handle. Always drain cancelled I/O before
// releasing the stack buffer and OVERLAPPED.
fn transfer(f: &File, b: &mut [u8], write: bool, ms: u32) -> Option<usize> {
    unsafe {
        let h = f.as_raw_handle();
        let mut ov: OVERLAPPED = std::mem::zeroed();
        ov.hEvent = CreateEventW(null(), 1, 0, null());
        if ov.hEvent.is_null() {
            return None;
        }
        let ok = if write {
            WriteFile(h, b.as_ptr(), b.len() as _, null_mut(), &mut ov)
        } else {
            ReadFile(h, b.as_mut_ptr(), b.len() as _, null_mut(), &mut ov)
        };
        let mut n = 0;
        let result = if ok == 0 && GetLastError() != ERROR_IO_PENDING {
            None
        } else if WaitForSingleObject(ov.hEvent, ms) != WAIT_OBJECT_0 {
            CancelIoEx(h, &ov);
            if GetOverlappedResult(h, &ov, &mut n, 1) != 0 {
                Some(n as usize)
            } else {
                Some(0)
            }
        } else {
            (GetOverlappedResult(h, &ov, &mut n, 0) != 0).then_some(n as usize)
        };
        CloseHandle(ov.hEvent);
        result
    }
}
fn request(cmd: u8, len: u8, addr: u16) -> [u8; 64] {
    let mut q = [0u8; 64];
    q[0] = 4;
    q[3] = cmd;
    q[4] = len;
    q[5..7].copy_from_slice(&addr.to_le_bytes());
    if cmd == 0x1a {
        q[7] = 0x55
    }
    let sum: u16 = q[3..].iter().map(|&v| v as u16).sum();
    q[1..3].copy_from_slice(&sum.to_le_bytes());
    q
}
fn reply(q: &[u8; 64], b: &[u8]) -> bool {
    b.len() == 64
        && b[..7] == q[..7]
        && if q[3] == 0x1a {
            b[7] == 0x55
        } else {
            b[7] < 0xfe
        }
}
fn mx(f: &File, cmd: u8, len: u8, addr: u16) -> Option<[u8; 64]> {
    exchange_mx(f, request(cmd, len, addr))
}
fn exchange_mx(f: &File, mut q: [u8; 64]) -> Option<[u8; 64]> {
    if transfer(f, &mut q, true, 350)? != 64 {
        return None;
    }
    let start = Instant::now();
    let mut b = [0; 64];
    while let Some(ms) = 650u32.checked_sub(start.elapsed().as_millis() as u32) {
        let n = transfer(f, &mut b, false, ms)?;
        if n == 0 {
            return None;
        }
        if reply(&q, &b[..n]) {
            return Some(b);
        }
    }
    None
}
fn mx_rates(f: &File) -> Option<[Option<u16>; 2]> {
    let profile = mx(f, 5, 1, 0)?[8];
    let b = mx(f, 5, 2, u16::from(profile) * 64 + 0x35)?;
    if mx(f, 5, 1, 0)?[8] != profile {
        return None;
    }
    Some([b[8], b[9]].map(|x| MX.get(x as usize).copied()))
}
fn feature(f: &File, cmd: u8) -> Option<[u8; 1001]> {
    read_feature(f, 0x51, cmd)
}
fn read_feature(f: &File, id: u8, cmd: u8) -> Option<[u8; 1001]> {
    let mut b = [0u8; 1001];
    b[0] = id;
    b[1] = cmd;
    unsafe {
        if !HidD_SetFeature(f.as_raw_handle(), b.as_mut_ptr().cast(), 1001) {
            return None;
        }
        b.fill(0);
        b[0] = id;
        if !HidD_GetFeature(f.as_raw_handle(), b.as_mut_ptr().cast(), 1001) {
            return None;
        }
    }
    (b[..2] == [id, cmd]).then_some(b)
}
fn status(b: &[u8]) -> Option<(u8, bool)> {
    (b.len() >= 13 && b[..3] == [0x51, 6, 1] && b[4..8] == [0x34, 0x34, 0x3f, 0xd0] && b[11] <= 100)
        .then(|| (b[11], b[12] & 3 == 1))
}
fn event(b: &[u8]) -> Option<u8> {
    (b.len() >= 8 && b[..3] == [0x54, 0xe2, 1] && b[5] <= 100 && b[6] < 5 && b[7] <= 2)
        .then(|| b[5])
}
fn query(i: usize, f: &File) -> Reading {
    let mut r = Reading {
        present: true,
        at: jiff::Timestamp::now().as_second(),
        ..Default::default()
    };
    if i < 2 {
        if let Some(b) = mx(f, 0x1a, 3, 0).filter(|b| b[8] <= 100) {
            r.percent = Some(b[8]);
            r.flag = (b[9] <= 1).then_some(b[9] == 1);
        }
        r.rates = mx_rates(f).or_else(|| mx_rates(f)).unwrap_or_default();
        r.supported = mx_revision(i, f)
            && r.flag == Some(i == 0)
            && r.percent.is_some_and(|v| v >= 20)
            && r.rates[i].is_some_and(|hz| verified_rates(i).contains(&hz))
            && mx(f, 5, 1, 0).is_some_and(|v| v[8] == 0);
        // Backlight status can change independently of the saved rate.
        // Keep the plan armed but wait for the validated awake state.
        r.waiting = r.supported && !mx(f, 5, 22, 0).is_some_and(|b| b[10] != 0 && b[29] == 0);
    } else if let Some((v, c)) = feature(f, 6).and_then(|b| status(&b)) {
        r.percent = Some(v);
        r.flag = Some(c);
        if let Some(b) = feature(f, 7) {
            r.rates = [b[3], b[4]].map(|x| M6.get(((x >> 4) & 7) as usize).copied());
            r.supported = b[2] == 0
                && b[3] >> 4 == b[4] >> 4
                && matches!(b[3] >> 4, 0..=2)
                && b[5] >> 4 == 0
                && feature(f, 4).is_some_and(|fw| &fw[2..9] == b"\x060.1.7\0");
        }
    }
    r
}

pub(super) use super::Work;
pub(super) enum Report {
    Status(usize, [Reading; 2]),
    Done(bool),
    Deferred,
}
struct Link {
    path: String,
    file: File,
    session: u64,
}
// No configuration was touched if a connection changed while the request
// was queued. Defer and re-evaluate against the next fresh report.
fn ready(link: &Link, i: usize, session: u64) -> bool {
    if session == 0 || session != link.session {
        return false;
    }
    let Some(all) = paths() else { return false };
    discover(i, &all) == [&link.path[..]]
        && matches_caps(i, &link.file)
        && (i >= 2 || mx_revision(i, &link.file))
        && (i.is_multiple_of(2) || discover(i - 1, &all).is_empty())
        && (i != 3 || matches!(radio::info(&link.file), Ok((20..=100, _))))
}
pub(super) fn start(
    tx: std::sync::mpsc::Sender<Report>,
    model: usize,
) -> std::sync::mpsc::SyncSender<Work> {
    let (wake, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut link: Option<Link> = None;
        let mut session = jiff::Timestamp::now().as_millisecond() as u64;
        let mut values = [Reading::default(); 2];
        let mut path_errors = 0u8;
        loop {
            let Some(all) = paths() else {
                path_errors = path_errors.saturating_add(1);
                if path_errors >= 5 {
                    path_errors = 0;
                    if tx.send(Report::Status(model, values)).is_err() {
                        return;
                    }
                }
                match rx.recv_timeout(std::time::Duration::from_millis(200)) {
                    Ok(Work::Write { .. }) => {
                        if tx.send(Report::Deferred).is_err() {
                            return;
                        }
                    }
                    Ok(Work::Refresh) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                }
                continue;
            };
            path_errors = 0;
            // Prefer a direct USB collection. Never fall through to the
            // receiver if the USB identity is ambiguous.
            let usb = model * 2;
            let interface = usb + usize::from(discover(usb, &all).is_empty());
            let bluetooth = if interface != usb {
                bluetooth::connected(model)
            } else {
                None
            };
            for (j, r) in values.iter_mut().enumerate() {
                let i = model * 2 + j;
                let previous = *r;
                *r = Reading::default();
                if i != interface {
                    continue;
                }
                if let Some(bt) = bluetooth {
                    link = None;
                    *r = bt;
                    continue;
                }
                let candidates = discover(i, &all);
                if candidates.len() != 1 {
                    r.ambiguous = candidates.len() > 1;
                    if i == interface {
                        link = None
                    }
                    continue;
                }
                r.present = i == usb;
                let path = &candidates[0];

                if !link
                    .as_ref()
                    .is_some_and(|l| l.path == *path && matches_caps(i, &l.file))
                {
                    session += 1;
                    link = open(i, path).map(|file| Link {
                        file,
                        path: path.clone(),
                        session,
                    });
                }
                if let Some(l) = &link {
                    if i == 3 {
                        *r = radio::poll(&l.file, previous, l.session);
                        r.present = !r.listening;
                    } else {
                        *r = query(i, &l.file);
                        if r.percent.is_none() {
                            r.present = i == usb;
                            link = None
                        } else if r.supported {
                            r.session = l.session;
                        }
                    }
                }
            }
            if tx.send(Report::Status(model, values)).is_err() {
                return;
            }
            let start = Instant::now();
            while start.elapsed().as_secs() < 30 {
                use std::sync::mpsc::RecvTimeoutError::*;
                let delay = if interface == 3 && link.is_some() {
                    0
                } else {
                    30000
                };
                match rx.recv_timeout(std::time::Duration::from_millis(delay)) {
                    Ok(Work::Refresh) => break,
                    Ok(Work::Write {
                        session,
                        from,
                        to,
                        automatic,
                    }) => {
                        let current = || automatic.as_ref().is_none_or(|t| t.strong_count() != 0);
                        let Some(l) = link
                            .as_ref()
                            .filter(|l| current() && ready(l, interface, session))
                        else {
                            if tx.send(Report::Deferred).is_err() {
                                return;
                            }
                            break;
                        };
                        let result = backup_dir().and_then(|dir| {
                            config::apply(interface, &l.file, from, to, &dir, current)
                        });
                        if matches!(result, Ok(false)) {
                            let _ = tx.send(Report::Deferred);
                            break;
                        }
                        if let Err(ref e) = result {
                            eprintln!("外设 {} 回报率校验失败 {e}", model + 1);
                        }
                        if tx.send(Report::Done(result.is_ok())).is_err() {
                            return;
                        }
                        break;
                    }
                    Err(Disconnected) => return,
                    Err(Timeout) => {
                        if interface != 3 {
                            break;
                        }
                    }
                }
                if interface != 3 {
                    break;
                }
                let Some(l) = &link else { break };
                let f = &l.file;
                let mut b = [0; 33];
                let Some(n) = transfer(f, &mut b, false, 500) else {
                    link = None;
                    values[1].listening = false;
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    break;
                };
                // An event carries no model ID. Re-probe pairing and status
                // before publishing any value, even on an existing handle.
                if event(&b[..n]).is_some() {
                    break;
                }
            }
        }
    });
    wake
}
fn backup_dir() -> anyhow::Result<std::path::PathBuf> {
    use anyhow::Context;
    Ok(std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .context("LOCALAPPDATA")?
        .join("LumenArc")
        .join("peripheral-backups"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "read-only HID identity check"]
    fn check_revisions() {
        let all = paths().unwrap();
        for i in 0..4 {
            let devices = discover(i, &all);
            println!("interface {i}: {} candidate(s)", devices.len());
            if i < 2 && devices.len() == 1 {
                let f = OpenOptions::new()
                    .read(true)
                    .access_mode(0)
                    .open(&devices[0])
                    .unwrap();
                assert!(mx_revision(i, &f));
            }
        }
    }
    #[test]
    fn frames() {
        let q = request(0x1a, 3, 0);
        assert_eq!(&q[..8], &[4, 0x72, 0, 0x1a, 3, 0, 0, 0x55]);
        let mut b = q;
        b[8] = 84;
        assert!(reply(&q, &b));
        b[5] = 3;
        assert!(!reply(&q, &b));
        assert!(!reply(&q, &[]));
        assert_eq!(request(5, 2, 0x35)[1], 0x3c);
        assert_eq!(event(&[0x54, 0xe2, 1, 1, 0, 74, 2, 2]), Some(74));
        assert_eq!(event(&[0x54, 0xe2, 1, 2, 0, 100, 4, 1]), Some(100));
        assert_eq!(event(&[0x54, 0xe2, 1, 2, 0, 80, 4, 9]), None);
        assert_eq!(event(&[0x54, 0xe2, 1, 1, 0, 101, 2, 2]), None);
        let mut s = [81, 6, 1, 0, 52, 52, 63, 208, 7, 1, 0, 0, 1];
        assert_eq!(status(&s), Some((0, true)));
        s[11] = 100;
        s[12] = 2;
        assert_eq!(status(&s), Some((100, false)));
        s[4] = 0;
        assert_eq!(status(&s), None);
    }
    #[test]
    #[ignore = "explicit read-only hardware probe"]
    fn probe() {
        let all = paths().unwrap();
        println!("total HID collections {}", all.len());
        for i in 0..4 {
            let v = discover(i, &all);
            println!("interface {i}: {}", v.len());
            if v.len() == 1 && i != 3 {
                let f = open(i, &v[0]).unwrap();
                let reading = query(i, &f);
                println!("{reading:?}");
                assert!(reading.percent.is_some(), "no battery response");
                if i < 2 {
                    let snapshot = || -> Option<(u8, [u8; 64])> {
                        let profile = mx(&f, 5, 1, 0)?[8];
                        let mut data = [0; 64];
                        for (j, chunk) in data.chunks_mut(24).enumerate() {
                            let n = chunk.len();
                            let frame =
                                mx(&f, 5, n as u8, u16::from(profile) * 64 + (j * 24) as u16)?;
                            chunk.copy_from_slice(&frame[8..8 + n])
                        }
                        (mx(&f, 5, 1, 0)?[8] == profile).then_some((profile, data))
                    };
                    let first = snapshot().expect("no complete MX profile");
                    assert!(Some(first) == snapshot(), "unstable MX profile");
                    assert_eq!(
                        [first.1[0x35], first.1[0x36]].map(|x| MX.get(x as usize).copied()),
                        reading.rates
                    );
                    println!("MX active profile stable over two segmented reads");
                }
                if i == 2 {
                    let fw = feature(&f, 4).unwrap();
                    println!("M6 classic 0.1.7: {}", fw[3..8] == *b"0.1.7");
                }
            }
        }
    }
}
