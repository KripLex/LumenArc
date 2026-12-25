//! Local profiles only. No shell strings, search paths, or executable discovery by PATH.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema_version: u8,
    pub device: Identity,
    pub adapter: Adapter,
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub polling_rate: Rates,
    #[serde(default)]
    pub connections: Option<Connections>,
    pub schedule: Option<Schedule>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub category: String,
    #[serde(default)]
    pub author: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adapter {
    #[serde(default = "oneshot")]
    pub mode: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub path: String,
    pub interpreter: Option<String>,
    #[serde(default = "interval")]
    pub interval: i64,
    #[serde(default = "timeout")]
    pub timeout: u64,
}
fn oneshot() -> String {
    "oneshot".into()
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connections {
    #[serde(default)]
    pub usb: Vec<u16>,
    #[serde(default)]
    pub receiver: Vec<u16>,
}
fn interval() -> i64 {
    30
}
fn timeout() -> u64 {
    5
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Capabilities {
    pub battery: bool,
    pub charging: bool,
    pub polling_rate_read: bool,
    pub polling_rate_write: bool,
    pub restore: bool,
    pub linked: bool,
    pub external_power: bool,
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rates {
    pub options: Vec<u16>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub mode: String,
    #[serde(default)]
    pub times: [i32; 2],
    #[serde(default)]
    pub offsets: [i32; 2],
    pub hz: [u16; 2],
}
impl Schedule {
    pub fn plan(&self) -> crate::core::Plan {
        crate::core::Plan {
            mode: if self.mode == "fixed" { 1 } else { 2 },
            times: self.times,
            offsets: self.offsets,
        }
    }
}
fn label(s: &str, max: usize) -> bool {
    s.len() <= max
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn leaf(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && !s.starts_with('.')
        && !s.ends_with(['.', ' '])
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._- ".contains(&c))
}
impl Manifest {
    pub fn program(&self) -> bool {
        self.adapter.kind != "file"
    }
    pub fn rates(&self, slot: usize) -> &[u16] {
        if let Some(c) = &self.connections {
            if slot == 0 { &c.usb } else { &c.receiver }
        } else {
            &self.polling_rate.options
        }
    }
    pub fn persistent(&self) -> bool {
        self.adapter.mode == "persistent"
    }
    fn validate(&self) -> Result<()> {
        let d = &self.device;
        ensure!(
            matches!(self.schema_version, 1 | 2)
                && !d.id.is_empty()
                && d.id.len() <= 48
                && d.id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-._".contains(&b))
                && !d.id.starts_with('.')
                && !d.name.trim().is_empty()
                && label(&d.name, 72)
                && label(&d.author, 64)
                && label(&d.category, 24)
        );
        let a = &self.adapter;
        ensure!((5..=3600).contains(&a.interval) && (1..=15).contains(&a.timeout) && leaf(&a.path));
        match a.kind.as_str() {
            "file" => ensure!(a.path.ends_with(".json") && a.interpreter.is_none()),
            "executable" => ensure!(a.path.ends_with(".exe") && a.interpreter.is_none()),
            "python" => {
                let p = a.interpreter.as_deref().context("python")?;
                ensure!(
                    a.path.ends_with(".py")
                        && label(p, 220)
                        && p.as_bytes().get(1) == Some(&b':')
                        && Path::new(p).is_absolute()
                        && Path::new(p).ends_with("python.exe")
                );
            }
            _ => bail!("type"),
        }
        let c = &self.capabilities;
        let opts = &self.polling_rate.options;
        ensure!(
            a.mode == "oneshot" || self.schema_version == 2 && self.persistent() && self.program()
        );
        if self.schema_version == 1 {
            ensure!(self.connections.is_none() && !c.linked && !c.external_power)
        }
        if self.connections.is_some() {
            ensure!(opts.is_empty())
        }
        for slot in 0..2 {
            let values = self.rates(slot);
            ensure!(
                values.len() <= 12
                    && values
                        .iter()
                        .enumerate()
                        .all(|(i, v)| (1..=32000).contains(v) && !values[..i].contains(v))
            );
        }
        ensure!(!c.linked || self.rates(0) == self.rates(1));
        ensure!(!c.restore || c.polling_rate_write);
        ensure!(
            !c.polling_rate_write
                || (self.program()
                    && c.polling_rate_read
                    && (!self.rates(0).is_empty() || !self.rates(1).is_empty()))
        );

        if let Some(s) = &self.schedule {
            ensure!(
                self.schema_version == 1
                    && c.polling_rate_write
                    && s.hz.iter().all(|h| opts.contains(h))
            );
            ensure!(
                s.offsets.iter().all(|v| (-120..=120).contains(v))
                    && s.times.iter().all(|v| (0..1440).contains(v))
            );
            ensure!(s.mode == "solar" || s.mode == "fixed" && s.times[0] != s.times[1]);
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct Spec {
    pub official: bool,
    pub folder: String,
    pub manifest: Manifest,
    pub hash: String,
}
pub fn root() -> PathBuf {
    crate::dir().join("devices")
}
const GUIDE: &str = include_str!("../../../docs/adapters/适配器开发指南.txt");

pub(super) fn ensure_guide(dir: &Path) -> Result<PathBuf> {
    use std::io::{ErrorKind, Write};

    fs::create_dir_all(dir)?;
    let _root = locked(dir, true)?;
    // Never overwrite a user's notes or follow a link at the guide path.
    for index in 1..=32 {
        let path = dir.join(if index == 1 {
            "适配器开发指南.txt".to_owned()
        } else {
            format!("适配器开发指南 ({index}).txt")
        });
        match File::create_new(&path) {
            Ok(mut file) => {
                file.write_all(GUIDE.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if let Ok(file) = locked(&path, false)
                    && bytes(&file, GUIDE.len() as u64).is_ok_and(|data| data == GUIDE.as_bytes())
                {
                    return Ok(path);
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    bail!("适配文档同名文件过多")
}

fn locked(path: &Path, dir: bool) -> Result<File> {
    let mut options = File::options();
    options
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    if dir {
        options
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(3);
    } else {
        options.share_mode(FILE_SHARE_READ);
    }
    let file = options.open(path)?;
    let m = file.metadata()?;
    ensure!(
        m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && if dir { m.is_dir() } else { m.is_file() }
    );
    Ok(file)
}
pub(super) fn bytes(file: &File, limit: u64) -> Result<Vec<u8>> {
    let mut b = vec![];
    file.take(limit + 1).read_to_end(&mut b)?;
    ensure!(b.len() as u64 <= limit);
    Ok(b)
}
pub fn file_status(path: &Path, interval: i64) -> Result<Vec<u8>> {
    let f = locked(path, false)?;
    let age = f
        .metadata()?
        .modified()?
        .elapsed()
        .context("状态文件时间无效")?;
    ensure!(age.as_secs() <= interval as u64 * 3, "状态文件已过期");
    bytes(&f, 8192)
}
// Hold non-delete-sharing handles to both directories and each executable
// input through launch, including the script while Python opens it.
pub fn load(folder: &str, official: bool) -> Result<(Spec, Vec<File>)> {
    let base = base(official);
    let dir = base.join(folder);
    let mut handles = vec![
        locked(&base, true)?,
        locked(&dir, true)?,
        locked(&dir.join("device.toml"), false)?,
    ];
    let raw = bytes(&handles[2], 16384)?;
    let manifest: Manifest =
        toml::from_str(std::str::from_utf8(&raw)?.trim_start_matches('\u{feff}'))?;
    manifest.validate()?;
    let mut digest = Sha256::new();
    digest.update(Sha256::digest(folder.as_bytes()));
    digest.update(Sha256::digest(&raw));
    if manifest.program() {
        let a = &manifest.adapter;
        for path in
            std::iter::once(dir.join(&a.path)).chain(a.interpreter.iter().map(PathBuf::from))
        {
            let mut f = locked(&path, false)?;
            ensure!(f.metadata()?.len() <= 128 * 1024 * 1024);
            let mut h = Sha256::new();
            let mut buf = [0; 32768];
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n])
            }
            digest.update(h.finalize());
            handles.push(f);
        }
    }
    let mut hash = String::new();
    use std::fmt::Write;
    for b in digest.finalize() {
        write!(hash, "{b:02x}")?
    }
    Ok((
        Spec {
            official,
            folder: folder.into(),
            manifest,
            hash,
        },
        handles,
    ))
}
pub fn base(official: bool) -> PathBuf {
    if official {
        crate::dir().join("official-adapters")
    } else {
        root()
    }
}
const OFFICIAL: [(&str, &[u8]); 2] = [
    (
        include_str!("../official/cherry-mx83/device.toml"),
        include_bytes!(concat!(env!("OUT_DIR"), "/cherry-mx83.exe")),
    ),
    (
        include_str!("../official/keychron-m6-1k/device.toml"),
        include_bytes!(concat!(env!("OUT_DIR"), "/keychron-m6-1k.exe")),
    ),
];
fn fingerprint(parts: &[&[u8]]) -> String {
    use std::fmt::Write;
    let mut hash = String::new();
    let mut h = Sha256::new();
    for part in parts {
        h.update(Sha256::digest(part));
    }
    for byte in h.finalize() {
        write!(hash, "{byte:02x}").unwrap()
    }
    hash
}
pub fn official() -> Vec<Spec> {
    OFFICIAL
        .iter()
        .enumerate()
        .map(|(i, (toml, bin))| {
            let manifest: Manifest = toml::from_str(toml).expect("embedded manifest");
            manifest.validate().expect("invalid official manifest");
            assert_eq!(manifest.device.id, super::super::plans::OFFICIAL[i]);
            for slot in 0..2 {
                assert_eq!(
                    manifest.rates(slot),
                    crate::safety::verified_rates(2 * i + slot)
                )
            }
            let folder = format!(
                "{}-{}",
                manifest.device.id,
                &fingerprint(&[toml.as_bytes(), bin])[..20]
            );
            let hash = fingerprint(&[folder.as_bytes(), toml.as_bytes(), bin]);
            Spec {
                folder,
                manifest,
                hash,
                official: true,
            }
        })
        .collect()
}
pub fn install(spec: &Spec) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let i = super::super::plans::OFFICIAL
        .iter()
        .position(|id| *id == spec.manifest.device.id)
        .context("unknown official id")?;
    let (toml, bin) = OFFICIAL[i];
    let root = base(true);
    fs::create_dir_all(&root)?;
    let _base = locked(&root, true)?;
    let dir = root.join(&spec.folder);
    if !dir.exists() {
        fs::create_dir(&dir)?;
    }
    let _dir = locked(&dir, true)?;
    for (file, bytes) in [
        ("device.toml", toml.as_bytes()),
        (&spec.manifest.adapter.path, bin),
    ] {
        use std::io::Write;
        let dest = dir.join(file);
        let meta = dest.symlink_metadata().ok();
        let regular_file = meta
            .as_ref()
            .is_some_and(|m| m.is_file() && !m.file_type().is_symlink());
        let unchanged = regular_file && fs::read(&dest).ok().as_deref() == Some(bytes);
        if !unchanged {
            if meta.as_ref().is_some_and(|m| m.file_type().is_symlink()) {
                let _ = fs::remove_file(&dest);
            }
            let seq = SEQ.fetch_add(1, Ordering::Relaxed);
            let temp = dir.join(format!(".{}-{}-{seq}.tmp", file, std::process::id()));
            let result = (|| -> Result<()> {
                let mut out = File::create_new(&temp)?;
                out.write_all(bytes)?;
                out.sync_all()?;
                drop(out);
                let mut renamed = fs::rename(&temp, &dest);
                for _ in 0..5 {
                    if renamed.is_ok() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(40));
                    renamed = fs::rename(&temp, &dest);
                }
                renamed?;
                Ok(())
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temp);
            }
            result?;
        }
    }
    Ok(())
}
pub fn scan() -> (Vec<Spec>, String, std::collections::BTreeSet<String>) {
    let mut duplicates = std::collections::BTreeSet::new();
    let mut specs = Vec::new();
    let mut errors = Vec::new();
    let Ok(entries) = fs::read_dir(root()) else {
        return (
            specs,
            if root().try_exists().unwrap_or(true) {
                "设备目录不可读".into()
            } else {
                String::new()
            },
            duplicates,
        );
    };
    let mut count = 0;
    for entry in entries {
        let Ok((entry, kind)) = entry.and_then(|e| e.file_type().map(|k| (e, k))) else {
            errors.push("部分设备目录不可读".into());
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        count += 1;
        if count > 16 {
            return (
                vec![],
                "外部设备目录超过 16 个，请移出不使用的目录后刷新".into(),
                duplicates,
            );
        }
        let folder = entry.file_name().to_string_lossy().into_owned();
        if !label(&folder, 80) || folder.contains('\u{fffd}') {
            errors.push("目录名称无效".into());
            continue;
        }
        match load(&folder, false) {
            Ok((spec, _))
                if !super::super::plans::OFFICIAL.contains(&spec.manifest.device.id.as_str()) =>
            {
                specs.push(spec)
            }
            Ok(_) => errors.push(format!("{folder} 使用了保留 ID")),
            Err(_) => errors.push(format!("{folder} 配置或入口无效")),
        }
    }
    let mut ids = std::collections::BTreeSet::new();
    for s in &specs {
        if !ids.insert(s.manifest.device.id.clone()) {
            duplicates.insert(s.manifest.device.id.clone());
        }
    }
    specs.retain(|s| !duplicates.contains(&s.manifest.device.id));
    for id in &duplicates {
        errors.push(format!("{id} ID 重复"))
    }
    specs.sort_by(|a, b| a.manifest.device.id.cmp(&b.manifest.device.id));
    errors.truncate(3);
    (specs, errors.join(" · "), duplicates)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MOUSE: &str = include_str!("../../../docs/adapters/mouse-demo/device.toml");
    const FILE: &str = include_str!("../../../docs/adapters/file-demo/device.toml");
    const PYTHON: &str = include_str!("../../../docs/adapters/python-demo/device.toml");
    fn valid(s: &str) -> bool {
        toml::from_str::<Manifest>(s).is_ok_and(|m| m.validate().is_ok())
    }
    #[test]
    fn guide_examples_use_valid_v2_manifests_and_readings() {
        let text = GUIDE.replace("\r\n", "\n");
        for (heading, end) in [
            ("【device.toml · 只读】", "【status.json】"),
            ("【device.toml · 程序】", "3  清单和适配规则"),
        ] {
            let body = text.split_once(heading).unwrap().1;
            let doc = body.split_once(end).unwrap().0.trim();
            assert!(valid(doc));
            assert_eq!(toml::from_str::<Manifest>(doc).unwrap().schema_version, 2);
        }
        let readings: Vec<_> = text
            .lines()
            .filter(|line| line.starts_with("{\"readings\":"))
            .map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).unwrap();
                serde_json::from_value::<[Reading; 2]>(value["readings"].clone()).unwrap()
            })
            .collect();
        assert_eq!(readings[0][1].percent, Some(76));
        assert_eq!(readings[1][0].rates[0], Some(1000));
    }

    #[test]
    fn guide_reuses_matching_files_and_preserves_user_edits() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "lumenarc-guide-{}-{}",
            std::process::id(),
            jiff::Timestamp::now().as_nanosecond()
        ));
        let first = ensure_guide(&dir)?;
        assert_eq!(fs::read_to_string(&first)?, GUIDE);
        assert_eq!(ensure_guide(&dir)?, first);
        fs::write(&first, "我的备注")?;
        let next = ensure_guide(&dir)?;
        assert_ne!(next, first);
        assert_eq!(fs::read_to_string(&first)?, "我的备注");
        assert_eq!(ensure_guide(&dir)?, next);
        fs::remove_file(first)?;
        fs::remove_file(next)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn samples_and_solar() {
        for doc in [MOUSE, FILE, PYTHON] {
            assert!(valid(doc))
        }
        assert!(valid(
            &MOUSE
                .replace("\"fixed\"", "\"solar\"")
                .replace("times = [420, 1140]", "offsets = [-30, 20]")
        ));
    }
    #[test]
    fn reject_unsafe_entry_points_and_unknown_versions() {
        for path in [
            "../run.exe",
            "D:/run.exe",
            "input.bat",
            "adapter.exe --args",
            ".exe",
            "a:b.exe",
            "a\\\\b.exe",
        ] {
            assert!(!valid(&MOUSE.replace("adapter.exe", path)));
        }
        assert!(!valid(
            &PYTHON.replace(r"C:\Python312\python.exe", "python.exe")
        ));
        assert!(!valid(&PYTHON.replace("python.exe", "cmd.exe")));
        assert!(!valid(
            &MOUSE.replace("schema_version = 1", "schema_version = 2")
        ));
        assert!(!valid(&format!("{MOUSE}\nextra = 1")));
    }
    #[test]
    fn constrain_rates_permissions_and_timeouts() {
        for (a, b) in [
            ("interval = 30", "interval = 0"),
            ("timeout = 5", "timeout = 60"),
            ("125, 250", "125, 125"),
            ("1000, 500", "3000, 500"),
            ("420, 1140", "420, 420"),
            ("polling_rate_read = true", "polling_rate_read = false"),
        ] {
            assert!(!valid(&MOUSE.replace(a, b)))
        }
        assert!(!valid(&format!("{FILE}\npolling_rate_write = true")));
    }
    #[test]
    fn disconnected_and_undeclared_values_are_hidden() {
        let m = toml::from_str::<Manifest>(FILE).unwrap();
        let s=Status::parse(br#"{"connected":false,"battery":42,"charging":true,"polling_rate":500,"connection":"usb"}"#,&m).unwrap();
        assert!(
            s.connection.is_none()
                && s.battery.is_none()
                && s.charging.is_none()
                && s.polling_rate.is_none()
        );
        let s = Status::parse(br#"{"connected":true,"polling_rate":125}"#, &m).unwrap();
        assert!(s.polling_rate.is_none() && !s.writable(&m));
    }
    #[test]
    fn readback_must_use_valid_values_and_transport() {
        let m = toml::from_str::<Manifest>(MOUSE).unwrap();
        for bad in [
            r#"{"connected":true,"battery":101}"#,
            r#"{"connected":true,"polling_rate":0}"#,
            r#"{"connected":1}"#,
            r#"{"connected":true,"connection":"unknown"}"#,
        ] {
            assert!(Status::parse(bad.as_bytes(), &m).is_err())
        }
        for transport in ["usb", "2.4G", "bluetooth", "other"] {
            let value =
                format!(r#"{{"connected":true,"connection":"{transport}","polling_rate":500}}"#);
            assert_eq!(
                Status::parse(value.as_bytes(), &m).unwrap().writable(&m),
                matches!(transport, "usb" | "2.4G")
            );
        }
    }
}
