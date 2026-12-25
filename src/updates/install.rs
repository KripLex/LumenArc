//! Update coordination. The UI downloads before shutdown. A copy of the
//! running executable owns the transaction until both new processes are ready.
pub use super::download::Progress;
use super::{download, stable};
use crate::ipc::{Cmd, call};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE},
};

const APP: &str = "LumenArc.exe";
const SUMS: &str = "SHA256SUMS.txt";
const EXTRAS: [&str; 4] = ["LICENSE", "NOTICE", "LICENSE-LUCIDE", "LumenArc-source.zip"];
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX: usize = 128 * 1024 * 1024;
const EXIT_OK: &str = "已准备更新";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\KripLex.LumenArc_is1";
pub const BUSY: &str = "设备操作尚未结束，请等待试用、写入或恢复完成";
pub fn ready_message() -> &'static str {
    EXIT_OK
}

fn registry() -> Result<Option<RegKey>> {
    let key = if crate::sandbox() {
        let Ok(id) = fs::read_to_string(crate::dir().join("mock-install-id")) else {
            return Ok(None);
        };
        ensure!(
            id.starts_with("LumenArcCheck-")
                && id.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'-')
        );
        format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{id}_is1")
    } else {
        UNINSTALL.to_string()
    };
    match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY)
    {
        Ok(k) => Ok(Some(k)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn installed(exe: &Path) -> Result<bool> {
    let parent = exe.parent().context("parent")?;
    let uninstaller = parent.join("unins000.exe").is_file();
    if let Some(key) = registry()? {
        let location: String = key.get_value("InstallLocation")?;
        if !location.is_empty()
            && fs::canonicalize(location).ok().as_deref() == Some(&fs::canonicalize(parent)?)
        {
            ensure!(
                uninstaller
                    && exe
                        .file_name()
                        .is_some_and(|f| f.eq_ignore_ascii_case(std::ffi::OsStr::new(APP))),
                "安装目录不完整，请手动更新"
            );
            return Ok(true);
        }
    }
    ensure!(
        !uninstaller || !parent.join("LumenArc-source.zip").exists(),
        "安装信息不一致，请手动更新"
    );
    Ok(false)
}
pub fn channel() -> Result<&'static str> {
    Ok(if installed(&std::env::current_exe()?)? {
        "安装版"
    } else {
        "便携版"
    })
}

fn newer(v: &str) -> bool {
    stable(v).is_some_and(|n| {
        n.build.is_empty()
            && n.to_string() == v
            && n > semver::Version::parse(VERSION).expect("package version")
    })
}
pub(super) fn checksum(bytes: &[u8], name: &str) -> Result<String> {
    let text = std::str::from_utf8(bytes)?.trim_start_matches('\u{feff}');
    let mut found = None;
    for line in text.lines() {
        let Some((hash, file)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        if file.trim_start().trim_start_matches('*') != name {
            continue;
        }
        ensure!(
            found.is_none() && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid checksum"
        );
        found = Some(hash.to_ascii_lowercase());
    }
    found.context("missing checksum")
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(s, "{byte:02x}").unwrap()
    }
    s
}
fn digest(file: &Path) -> Result<String> {
    let mut f = File::open(file)?;
    ensure!(f.metadata()?.len() <= MAX as u64);
    let mut h = Sha256::new();
    let mut buf = [0; 32768];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = File::create_new(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}
fn copy_checked(src: &Path, dst: &Path) -> Result<()> {
    let mut file = File::create_new(dst)?;
    std::io::copy(&mut File::open(src)?, &mut file)?;
    file.sync_all()?;
    drop(file);
    ensure!(digest(src)? == digest(dst)?);
    Ok(())
}
fn asset(v: &str, name: &str, limit: usize, progress: &impl Fn(Progress)) -> Result<Vec<u8>> {
    if crate::sandbox() && !super::online_test() {
        let bytes = fs::read(crate::dir().join("mock-release").join(name))?;
        ensure!(bytes.len() <= limit);
        return Ok(bytes);
    }
    download::get(v, name, limit, progress)
}

#[derive(Serialize, Deserialize)]
struct Plan {
    version: String,
    installed: bool,
    file: String,
    payload_hash: String,
    app_hash: String,
}
impl Plan {
    fn payload(&self) -> String {
        if self.installed {
            format!("LumenArc-{}-Setup-x64.exe", self.version)
        } else {
            APP.into()
        }
    }
    fn files(&self) -> Vec<&str> {
        let mut files = vec![self.file.as_str()];
        if self.installed {
            files.extend(EXTRAS)
        }
        files
    }
}
fn prepare(
    stage: &Path,
    exe: &Path,
    v: &str,
    installed: bool,
    progress: &impl Fn(Progress),
) -> Result<Plan> {
    ensure!(newer(v), "更新版本无效");
    let mut plan = Plan {
        version: v.into(),
        installed,
        file: exe
            .file_name()
            .and_then(|f| f.to_str())
            .context("路径无效")?
            .into(),
        payload_hash: String::new(),
        app_hash: String::new(),
    };
    let name = plan.payload();
    progress(Progress::message("正在下载校验清单…"));
    let sums = asset(v, SUMS, 65536, progress)?;
    plan.app_hash = checksum(&sums, APP).context("缺少有效的主程序校验值")?;
    plan.payload_hash = checksum(&sums, &name).context("缺少对应版本的校验值，请手动下载")?;
    progress(Progress::message("正在下载更新包…"));
    let bytes = asset(v, &name, MAX, progress)?;
    progress(Progress::message("正在校验更新包…"));
    ensure!(
        hex(&Sha256::digest(&bytes)) == plan.payload_hash,
        "更新包 SHA-256 校验失败，未安装"
    );
    write_new(&stage.join(&name), &bytes)?;
    copy_checked(exe, &stage.join("updater.exe"))?;
    Ok(plan)
}
pub fn browser_url(v: &str, installed: bool) -> Result<String> {
    ensure!(newer(v), "更新版本无效");
    let name = if installed {
        format!("LumenArc-{v}-Setup-x64.exe")
    } else {
        format!("LumenArc-{v}-windows-x64.zip")
    };
    Ok(format!("{}/releases/download/v{v}/{name}", super::REPO))
}
pub fn begin(v: &str, expected: &str, progress: impl Fn(Progress)) -> Result<()> {
    ensure!(newer(v), "更新版本无效");
    crate::background::log(&format!("开始更新 {VERSION} → {v} {expected}"));
    start(v, expected, progress)
        .inspect_err(|e| crate::background::log(&format!("更新 v{v} 未完成：{e:#}")))
}
fn start(v: &str, expected: &str, progress: impl Fn(Progress)) -> Result<()> {
    let exe = std::env::current_exe()?;
    if crate::sandbox() {
        ensure!(
            exe.parent() == Some(crate::dir().join("app").as_path()),
            "测试程序必须位于隔离目录"
        )
    }
    ensure!(channel()? == expected, "安装信息已变化，请重新确认");
    let stage = exe.parent().context("路径无效")?.join(format!(
        ".lumenarc-update-{}-{}",
        std::process::id(),
        jiff::Timestamp::now().as_nanosecond()
    ));
    fs::create_dir(&stage).context("程序目录不可写，请手动更新")?;
    let result = (|| {
        let plan = prepare(&stage, &exe, v, expected == "安装版", &progress)?;
        progress(Progress::message("正在等待设备任务结束…"));
        let mut worker = Command::new(stage.join("updater.exe"))
            .arg("--update-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("无法启动更新进程")?;
        serde_json::to_writer(worker.stdin.take().context("stdin")?, &plan)?;
        let pipe = worker.stdout.take().context("stdout")?;
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            if BufReader::new(pipe.take(128)).read_line(&mut line).is_ok() {
                let _ = tx.send(line);
            }
        });
        let message = match rx.recv_timeout(Duration::from_secs(120)) {
            Ok(line) => line,
            Err(_) => {
                stop_child(&mut worker)?;
                if !active("Host") {
                    let _ = Command::new(&exe).arg("--background").spawn();
                }
                bail!("更新交接超时")
            }
        };
        if message.trim() != "ready" {
            wait_child(&mut worker, Duration::from_secs(5))?;
        }
        match message.trim() {
            "ready" => Ok(()),
            "busy" => bail!("设备操作尚未结束，请稍后重试"),
            _ => bail!("无法安全退出，请确认后台和窗口来自同一份程序并重试"),
        }
    })();
    if result.is_err() && !stage.join("backup").exists() {
        let _ = fs::remove_dir_all(stage);
    }
    result
}
fn signal(s: &str) -> Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{s}")?;
    out.flush()?;
    Ok(())
}
fn redirect_stdout_to_nul() {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        },
    };
    const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(nstdhandle: u32) -> HANDLE;
    }
    unsafe extern "C" {
        fn _open_osfhandle(osfhandle: isize, flags: i32) -> i32;
        fn _dup2(fd1: i32, fd2: i32) -> i32;
        fn _close(fd: i32) -> i32;
    }
    // Hold Rust's stdout lock so no concurrent Rust stdout write can observe a
    // closing handle, and redirect via UCRT `_dup2` so both CRT fd 1 and Win32
    // STD_OUTPUT_HANDLE update atomically without leaving a dangling handle.
    let _guard = std::io::stdout().lock();
    unsafe {
        let old = GetStdHandle(STD_OUTPUT_HANDLE);
        if old == GetStdHandle(STD_ERROR_HANDLE) || old == GetStdHandle(STD_INPUT_HANDLE) {
            return;
        }
        let nul = CreateFileW(
            windows_sys::w!("NUL"),
            FILE_GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if nul != INVALID_HANDLE_VALUE {
            let fd = _open_osfhandle(nul as isize, 0);
            if fd != -1 {
                let _ = _dup2(fd, 1);
                let _ = _close(fd);
            } else {
                CloseHandle(nul);
            }
        }
    }
}
pub fn gate() {
    let mut go = [0];
    if signal(VERSION).is_err() || std::io::stdin().read_exact(&mut go).is_err() || go != *b"1" {
        std::process::exit(2)
    }
    // The updater closes its stdout reader right after reading VERSION. Replace
    // the broken pipe so future stdout writes never panic under panic="abort".
    redirect_stdout_to_nul();
}
pub fn active(name: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, GetLastError},
        System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
    };
    let key = crate::wide(&format!("Local\\Solume.{name}.{}", crate::instance()));
    unsafe {
        let h = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, key.as_ptr());
        if h.is_null() {
            return GetLastError() != ERROR_FILE_NOT_FOUND;
        }
        CloseHandle(h);
        true
    }
}
fn wait_idle() -> Result<()> {
    let start = Instant::now();
    while ["UI", "Host", "BrightnessWorker", "RefreshWorker"]
        .iter()
        .any(|s| active(s))
    {
        ensure!(
            start.elapsed() < Duration::from_secs(45),
            "等待应用退出超时"
        );
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

// A running Windows executable can remain locked until process exit.
fn restart(exe: &Path) -> Result<Command> {
    let mut command = Command::new(exe);
    // A restarted resident process must not keep the updater's handoff pipes open.
    // Candidate::start explicitly replaces these with its own handshake pipes.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let me = std::env::current_exe()?;
    command.env("LUMENARC_UPDATE_DIR", me.parent().context("stage")?);
    Ok(command)
}
pub fn cleanup() {
    let Some(stage) = std::env::var_os("LUMENARC_UPDATE_DIR").map(PathBuf::from) else {
        return;
    };
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if stage.parent() != exe.parent()
        || !stage
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix(".lumenarc-update-"))
            .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
    {
        return;
    }
    thread::spawn(move || {
        for _ in 0..300 {
            thread::sleep(Duration::from_millis(100));
            if active("Updater") {
                continue;
            }
            if !stage
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
                || !matches!(stage.join("restore-failed").try_exists(), Ok(false))
            {
                return;
            }
            for sub in ["backup", "payload"] {
                let path = stage.join(sub);
                if path
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
                {
                    let _ = fs::remove_dir_all(path);
                }
            }
            let _ = fs::remove_file(stage.join("updater.exe"));
            if fs::remove_dir(&stage).is_ok() {
                return;
            }
        }
    });
}
struct Candidate(Child);
impl Candidate {
    fn start(exe: &Path, role: &str, version: &str) -> Result<Self> {
        let mut candidate = Self(
            restart(exe)?
                .arg(role)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let pipe = candidate.0.stdout.take().context("stdout")?;
        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            if BufReader::new(pipe.take(128)).read_line(&mut line).is_ok() {
                let _ = tx.send(line);
            }
        });
        let line = rx.recv_timeout(Duration::from_secs(20))?;
        ensure!(
            line.trim() == version && candidate.0.try_wait()?.is_none(),
            "新版启动失败或版本不匹配"
        );
        Ok(candidate)
    }
    fn commit(&mut self) -> Result<()> {
        self.0.stdin.as_mut().context("stdin")?.write_all(b"1")?;
        Ok(())
    }
}
impl Drop for Candidate {
    fn drop(&mut self) {
        // Only terminate our own uncommitted children, still before scheduling.
        if self.0.stdin.take().is_some() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn stop_child(child: &mut Child) -> Result<()> {
    if child.try_wait()?.is_none() {
        child.kill()?;
    }
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        ensure!(start.elapsed() < Duration::from_secs(5), "更新进程未退出");
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
fn wait_child(child: &mut Child, limit: Duration) -> Result<std::process::ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if start.elapsed() >= limit {
            stop_child(child)?;
            bail!("更新进程超时")
        }
        thread::sleep(Duration::from_millis(50));
    }
}
fn unpack(stage: &Path, plan: &Plan) -> Result<PathBuf> {
    let payload = stage.join(plan.payload());
    ensure!(digest(&payload)? == plan.payload_hash, "校验失败");
    if !plan.installed {
        return Ok(stage.to_owned());
    }
    let extract = stage.join("payload");
    fs::create_dir(&extract)?;
    let mut setup = Command::new(payload)
        .args([
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/SP-",
            "/NORESTART",
            "/LUMENARCSTAGE=1",
            "/NOICONS",
        ])
        .arg(format!("/DIR={}", extract.display()))
        .current_dir(stage)
        .spawn()?;
    let _job = crate::process_job::attach(&mut setup).inspect_err(|_| {
        let _ = stop_child(&mut setup);
    })?;
    let status = wait_child(&mut setup, Duration::from_secs(180))?;
    ensure!(status.success(), "安装程序失败");
    ensure!(
        !extract.join("unins000.exe").exists(),
        "安装包不支持分阶段更新"
    );
    Ok(extract)
}
fn remove_file_retry(path: &Path) -> Result<()> {
    let mut result = fs::remove_file(path);
    for _ in 0..20 {
        match &result {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => {
                thread::sleep(Duration::from_millis(100));
                result = fs::remove_file(path);
            }
        }
    }
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
fn replace(src: &Path, dest: &Path) -> Result<()> {
    let mut result = fs::rename(src, dest);
    for _ in 0..20 {
        if result.is_ok() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
        result = fs::rename(src, dest);
    }
    result?;
    Ok(())
}
struct Registration {
    key: RegKey,
    version: String,
    name: String,
}
impl Registration {
    fn open() -> Result<Self> {
        let key = registry()?
            .context("安装信息丢失")?
            .open_subkey_with_flags("", KEY_READ | KEY_WRITE | KEY_WOW64_64KEY)?;
        Ok(Self {
            version: key.get_value("DisplayVersion")?,
            name: key.get_value("DisplayName")?,
            key,
        })
    }
    fn set(&self, version: &str) -> Result<()> {
        self.key.set_value("DisplayVersion", &version)?;
        self.key
            .set_value("DisplayName", &self.name.replace(&self.version, version))?;
        Ok(())
    }
}
#[derive(Debug)]
struct RollbackIncomplete;
impl std::fmt::Display for RollbackIncomplete {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("回滚未完成，请从更新目录中的 backup 恢复")
    }
}
impl std::error::Error for RollbackIncomplete {}

fn transactional(
    stage: &Path,
    app: &Path,
    plan: &Plan,
    payload: &Path,
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let files = plan.files();
    let backup = stage.join("backup");
    let reg = plan.installed.then(Registration::open).transpose()?;
    fs::create_dir(&backup)?;
    for file in &files {
        let from = app.join(file);
        ensure!(from.symlink_metadata()?.is_file());
        copy_checked(&from, &backup.join(file))?;
    }
    // Reserve the marker before any mutation. If a restore fails, the worker
    // must keep the remaining backups even on a full disk.
    let marker = stage.join("restore-failed");
    write_new(&marker, b"1")?;
    let mut replaced = 0;
    let result = (|| {
        for file in &files {
            let name = if *file == plan.file { APP } else { file };
            replace(&payload.join(name), &app.join(file))?;
            replaced += 1;
        }
        ensure!(digest(&app.join(&plan.file))? == plan.app_hash);
        if let Some(r) = &reg {
            r.set(&plan.version)?;
        }
        check()
    })();
    if let Err(error) = result {
        let mut restored = true;
        for file in files[..replaced].iter().rev() {
            let from = backup.join(file);
            let dest = app.join(file);
            // Restore directly on the same volume, even if no space is left.
            if replace(&from, &dest).is_err() {
                restored = false;
            }
        }
        if let Some(r) = &reg {
            restored &= r.set(&r.version).is_ok();
        }
        if !restored {
            // Leave the recovery marker and remaining original files in place.
            return Err(RollbackIncomplete.into());
        }
        // Cleanup is independent from restoring files and registration.
        let _ = remove_file_retry(&marker);
        return Err(error);
    }
    let _ = remove_file_retry(&marker);
    Ok(())
}
fn apply(stage: &Path, exe: &Path, plan: &Plan) -> Result<()> {
    wait_idle()?;
    ensure!(installed(exe)? == plan.installed);
    let payload = unpack(stage, plan)?;
    ensure!(
        digest(&payload.join(APP))? == plan.app_hash,
        "主程序校验失败"
    );
    let parent = exe.parent().context("parent")?;
    transactional(stage, parent, plan, &payload, || {
        let mut host = Candidate::start(exe, "--update-host", &plan.version)?;
        let mut ui = Candidate::start(exe, "--update-ui", &plan.version)?;
        ensure!(host.0.try_wait()?.is_none() && ui.0.try_wait()?.is_none());
        // The host has no hardware workers until both startup checks pass.
        ui.commit()?;
        host.commit()?;
        ui.0.stdin.take();
        host.0.stdin.take();
        Ok(())
    })
}
fn perform(stage: &Path, exe: &Path, plan: &Plan) -> Result<()> {
    let lock = crate::instance_lock("Updater").context("已有更新任务")?;
    ensure!(newer(&plan.version) && installed(exe)? == plan.installed);
    ensure!(digest(exe)? == digest(&std::env::current_exe()?)?);
    ensure!(digest(&stage.join(plan.payload()))? == plan.payload_hash);
    let timeout = Instant::now();
    loop {
        // Only an explicit busy response permits another prepare. A transport
        // timeout may leave an unacknowledged request in the host queue.
        let view = call(Cmd::UpdateExit(exe.to_owned()))?;
        if view.msg == EXIT_OK {
            break;
        }
        ensure!(view.msg == BUSY, "后台拒绝退出");
        if timeout.elapsed() > Duration::from_secs(45) {
            signal("busy")?;
            bail!("后台忙或路径不匹配")
        }
        thread::sleep(Duration::from_millis(400));
    }
    // Once the host has accepted shutdown, even a broken UI pipe must
    // follow the same recovery path as a failed installation.
    let result = signal("ready").and_then(|_| apply(stage, exe, plan));
    let failed = result.as_ref().is_err_and(|e| e.is::<RollbackIncomplete>());
    let outcome = if failed {
        "回滚未完成，请检查程序目录下的更新备份"
    } else if result.is_err() {
        "更新失败，已保留或恢复旧版本"
    } else {
        "更新成功"
    };
    if result.is_err() || crate::sandbox() {
        let _ = crate::background::save("update-result.txt", outcome.as_bytes());
    }
    if result.is_err() && !failed {
        let deadline = Instant::now() + Duration::from_secs(10);
        while active("Host") && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        drop(lock);
        let mut command = restart(exe)?;
        if crate::sandbox() || active("UI") {
            command.arg("--background");
        }
        command.spawn().context("旧版重启失败")?;
    }
    result
}
pub fn worker() -> Result<()> {
    let me = std::env::current_exe()?;
    let stage = me.parent().context("stage")?;
    ensure!(
        me.ends_with("updater.exe")
            && stage
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with(".lumenarc-update-"))
    );
    let plan: Plan = serde_json::from_reader(std::io::stdin().take(4096))?;
    ensure!(
        !plan.file.contains(['\\', '/', ':']) && plan.file.to_ascii_lowercase().ends_with(".exe")
    );
    ensure!(newer(&plan.version));
    let exe = stage.parent().context("app")?.join(&plan.file);
    if crate::sandbox() {
        ensure!(exe.parent() == Some(crate::dir().join("app").as_path()))
    }
    let result = perform(stage, &exe, &plan);
    if let Err(e) = &result {
        if crate::sandbox() {
            let _ = fs::write(crate::dir().join("test-worker-error.txt"), format!("{e:#}"));
        }
        crate::background::log(&format!("更新进程未完成：{e:#}"));
    }
    if !result.as_ref().is_err_and(|e| e.is::<RollbackIncomplete>())
        && matches!(stage.join("restore-failed").try_exists(), Ok(false))
    {
        let _ = fs::remove_file(stage.join(plan.payload()));
        for dir in ["backup", "payload"] {
            let path = stage.join(dir);
            if path
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
            {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
    result
}
pub fn last_result() -> String {
    let path = crate::dir().join("update-result.txt");
    let result = fs::read_to_string(&path);
    if result.is_ok() && !crate::sandbox() {
        let _ = fs::remove_file(path);
    }
    result
        .ok()
        .filter(|s| {
            matches!(
                s.as_str(),
                "更新成功"
                    | "更新失败，已保留或恢复旧版本"
                    | "回滚未完成，请检查程序目录下的更新备份"
            )
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_downloads_match_release_assets() {
        let v = "999.0.0";
        assert!(
            browser_url(v, true)
                .unwrap()
                .ends_with("/v999.0.0/LumenArc-999.0.0-Setup-x64.exe")
        );
        assert!(
            browser_url(v, false)
                .unwrap()
                .ends_with("/v999.0.0/LumenArc-999.0.0-windows-x64.zip")
        );
        for invalid in ["1.2.3/other", "999.0.0+extra", "999.0.0?x", VERSION] {
            assert!(browser_url(invalid, true).is_err());
        }
    }
    #[test]
    fn unresponsive_child_is_reaped() {
        use std::os::windows::process::CommandExt;
        let mut child = Command::new("powershell.exe")
            .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 30"])
            .creation_flags(0x08000000)
            .spawn()
            .unwrap();
        assert!(wait_child(&mut child, Duration::from_millis(80)).is_err());
        assert!(child.try_wait().unwrap().is_some());
    }
    #[test]
    fn strictly_newer_stable_tag() {
        assert!(newer("9999.0.0"));
        for v in [
            VERSION,
            "0.0.1",
            "9999.0.0+build",
            "9999.0.0-rc.1",
            "v9999.0.0",
            "9999.0.0/x",
        ] {
            assert!(!newer(v))
        }
    }
    #[test]
    fn manifest_requires_exact_unique_hash() {
        let h = "AB".repeat(32);
        let line = format!("{h}  {APP}\r\n");
        assert_eq!(
            checksum(format!("\u{feff}{line}").as_bytes(), APP).unwrap(),
            h.to_lowercase()
        );
        for data in [
            line.repeat(2),
            line.replace(APP, "Other.exe"),
            line.replace("AB", "GG"),
            line.replace("AB", "A"),
        ] {
            assert!(checksum(data.as_bytes(), APP).is_err())
        }
    }
    #[test]
    fn rollback_after_replacement_preserves_portable_name() {
        let dir = std::env::temp_dir().join(format!(
            "lumenarc-transaction-{}-{}",
            std::process::id(),
            jiff::Timestamp::now().as_nanosecond()
        ));
        fs::create_dir(&dir).unwrap();
        let stage = dir.join("stage");
        fs::create_dir(&stage).unwrap();
        let old = dir.join("renamed.exe");
        fs::write(&old, b"old").unwrap();
        fs::write(stage.join(APP), b"new").unwrap();
        let plan = Plan {
            installed: false,
            version: "9999.0.0".into(),
            file: "renamed.exe".into(),
            app_hash: hex(&Sha256::digest(b"new")),
            payload_hash: String::new(),
        };
        let mut lock = None;
        let result = transactional(&stage, &dir, &plan, &stage, || {
            use std::os::windows::fs::OpenOptionsExt;
            lock = Some(
                File::options()
                    .read(true)
                    .share_mode(1)
                    .open(stage.join("restore-failed"))?,
            );
            assert_eq!(fs::read(&old).unwrap(), b"new");
            bail!("failed startup")
        });
        assert_eq!(result.unwrap_err().to_string(), "failed startup");
        assert_eq!(fs::read(old).unwrap(), b"old");
        assert!(stage.join("restore-failed").exists());
        drop(lock);
        fs::remove_dir_all(dir).unwrap();
    }
}
