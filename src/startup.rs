//! HKCU Run and its file-backed test double. Never infer consent from a
//! config alone: an external removal must survive the next launch.
use crate::{background::log, dir, sandbox};
use anyhow::{Result, ensure};
use std::{fs, io, path::Path};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const LEGACY: &str = "Solume";
const CURRENT: &str = "LumenArc";

fn optional<T>(value: io::Result<T>) -> io::Result<Option<T>> {
    match value {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn mock(name: &str) -> std::path::PathBuf {
    dir().join(if name == LEGACY {
        "mock-run-solume"
    } else {
        "mock-run"
    })
}
fn read(name: &str) -> io::Result<Option<String>> {
    optional(if sandbox() {
        fs::read_to_string(mock(name))
    } else {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN)
            .and_then(|k| k.get_value(name))
    })
}
fn change(name: &str, value: Option<&str>) -> Result<()> {
    if sandbox() {
        if let Some(v) = value {
            ensure!(!dir().join("fail-run-write").exists());
            fs::write(mock(name), v)?;
        } else {
            ensure!(name != LEGACY || !dir().join("fail-run-delete").exists());
            fs::remove_file(mock(name))?;
        }
    } else {
        let hk = RegKey::predef(HKEY_CURRENT_USER);
        if let Some(v) = value {
            hk.create_subkey_with_flags(RUN, KEY_SET_VALUE)?
                .0
                .set_value(name, &v)?;
        } else {
            hk.open_subkey_with_flags(RUN, KEY_SET_VALUE)?
                .delete_value(name)?;
        }
    }
    ensure!(read(name)?.as_deref() == value);
    Ok(())
}

// A disabled or unrecognized approval state is not permission to enable
// a fresh Run name. Never modify the system's approval records.
fn can_rename() -> io::Result<bool> {
    if sandbox() {
        return Ok(!dir().join("mock-disabled-solume").try_exists()?);
    }
    let approved = optional(
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run")
            .and_then(|k| k.get_raw_value(LEGACY)),
    )?;
    Ok(approved.is_none_or(|v| v.bytes.starts_with(&[2, 0, 0, 0])))
}

fn owned(value: &str, name: &str) -> bool {
    let Some(exe) = value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix("\" --background"))
    else {
        return false;
    };
    let path = Path::new(exe);
    !exe.contains('"')
        && path.is_absolute()
        && path
            .file_name()
            .is_some_and(|f| f.eq_ignore_ascii_case(std::ffi::OsStr::new(name)))
}
pub fn startup(set: Option<bool>, migrate: bool) -> Result<bool> {
    let exe = std::env::current_exe()?;
    let path = format!("\"{}\" --background", exe.display());
    let current = read(CURRENT)?;
    let active = current.as_ref() == Some(&path);
    if set.is_none() && !migrate {
        return Ok(active);
    }
    let legacy = read(LEGACY)?.filter(|v| owned(v, "Solume.exe"));
    let enable = match set {
        Some(v) => v,
        None if current.is_none() && (legacy.is_none() || !can_rename()?) => return Ok(false),
        None => true,
    };
    // Refuse to replace a foreign command even if its Run name collides.
    if let Some(old) = &current {
        ensure!(
            active
                || owned(old, "LumenArc.exe")
                || exe
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| owned(old, s))
        );
    }
    let target = enable.then_some(path.as_str());
    let changed = current.as_deref() != target;
    let result = (|| -> Result<()> {
        if changed {
            change(CURRENT, target)?;
        }
        if let Some(old) = &legacy {
            ensure!(read(CURRENT)?.as_deref() == target && read(LEGACY)?.as_ref() == Some(old));
            change(LEGACY, None)?;
            log(if enable {
                "已迁移 Solume 登录启动项"
            } else {
                "已关闭旧版登录启动项"
            });
        }
        Ok(())
    })();
    if let Err(error) = result {
        if changed && read(CURRENT).is_ok_and(|v| v.as_deref() == target) {
            let _ = change(CURRENT, current.as_deref());
        }
        return Err(error);
    }
    Ok(enable)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognize_only_the_legacy_command() {
        assert!(owned(
            r#""D:\便携 应用\soLume.exe" --background"#,
            "Solume.exe"
        ));
        for s in [
            r#""Solume.exe" --background"#,
            r#""D:\notSolume.exe" --background"#,
            r#""D:\Solume.exe" --other"#,
            r#""D:\foo" "D:\Solume.exe" --background"#,
        ] {
            assert!(!owned(s, "Solume.exe"));
        }
    }
}
