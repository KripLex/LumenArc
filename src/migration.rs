//! Copy known data once, before either process can log or open the config.
//! Old data remains untouched. An interrupted attempt leaves no partial files
//! at their final paths, and the next launch only fills missing entries.
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

const FILES: &[(&str, &str)] = &[
    ("host.previous.jsonl", "host.previous.jsonl"),
    ("ui.previous.jsonl", "ui.previous.jsonl"),
    ("host.jsonl", "host.jsonl"),
    ("ui.jsonl", "ui.jsonl"),
    ("previous.log", "previous.log"),
    ("solume.log", "lumenarc.log"),
    ("before-import.toml", "before-import.toml"),
    ("state.json", "state.json"),
    ("config.toml", "config.toml"),
];

pub fn prepare() -> io::Result<()> {
    let dst = crate::dir();
    let src = if crate::sandbox() {
        dst.join("legacy-solume")
    } else {
        dst.with_file_name("Solume")
    };
    if import(&src, &dst)? {
        crate::background::log("已从 Solume 迁移本机数据，旧目录已保留")
    }
    Ok(())
}

fn import(src: &Path, dst: &Path) -> io::Result<bool> {
    fs::create_dir_all(dst)?;
    let marker = dst.join(".solume-migration-v1");
    if marker.metadata().is_ok_and(|m| m.is_file() && m.len() == 1) {
        return Ok(false);
    }
    // Serialize concurrent foreground and background launches, including
    // other sessions of this Windows account. Closing the file releases it.
    let mut lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(marker)?;
    lock.lock()?;
    if lock.metadata()?.len() == 1 {
        return Ok(false);
    }
    let existing = dst.join("config.toml").try_exists()?;
    let mut copied = false;
    for &(old, new) in FILES {
        let from = src.join(old);
        let to = dst.join(new);
        if (existing && old == "state.json") || to.try_exists()? || !from.try_exists()? {
            continue;
        }
        let mut input = fs::File::open(from)?;
        let tmp = dst.join(".solume-migration.tmp");
        let mut output = fs::File::create(&tmp)?;
        io::copy(&mut input, &mut output)?;
        output.sync_all()?;
        drop(output);
        fs::rename(&tmp, &to)?;
        copied = true;
    }
    lock.write_all(b"1")?;
    lock.sync_all()?;
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    fn fixture(name: &str) -> (PathBuf, PathBuf) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "upgrade-{name}-{}-{}",
                std::process::id(),
                jiff::Timestamp::now().as_microsecond()
            ));
        let src = root.join("Solume");
        fs::create_dir_all(&src).unwrap();
        (src, root.join("LumenArc"))
    }
    #[test]
    fn concurrent_launch_and_no_resurrection() {
        let (src, dst) = fixture("concurrent");
        for &(name, _) in FILES {
            fs::write(src.join(name), name).unwrap();
        }
        fs::write(src.join("unrelated.txt"), "ignore").unwrap();
        let wins = std::thread::scope(|s| {
            let jobs: Vec<_> = (0..8)
                .map(|_| s.spawn(|| import(&src, &dst).unwrap()))
                .collect();
            jobs.into_iter()
                .map(|job| job.join().unwrap())
                .filter(|v| *v)
                .count()
        });
        assert_eq!(wins, 1);
        for &(old, new) in FILES {
            assert_eq!(
                fs::read(src.join(old)).unwrap(),
                fs::read(dst.join(new)).unwrap()
            );
        }
        assert!(!dst.join("unrelated.txt").exists());
        fs::remove_file(dst.join("host.jsonl")).unwrap();
        assert!(!import(&src, &dst).unwrap());
        assert!(!dst.join("host.jsonl").exists());
    }
    #[test]
    fn protect_existing_config_and_history() {
        let (src, dst) = fixture("existing");
        fs::create_dir_all(&dst).unwrap();
        for name in ["config.toml", "state.json", "ui.jsonl", "host.jsonl"] {
            fs::write(src.join(name), "old").unwrap();
        }
        for name in ["config.toml", "ui.jsonl"] {
            fs::write(dst.join(name), "new").unwrap();
        }
        assert!(import(&src, &dst).unwrap());
        assert!(!dst.join("state.json").exists());
        assert_eq!(fs::read(dst.join("host.jsonl")).unwrap(), b"old");
        for name in ["config.toml", "ui.jsonl"] {
            assert_eq!(fs::read(dst.join(name)).unwrap(), b"new");
        }
    }
    #[test]
    fn failed_copy_retries_without_committing_defaults() {
        let (src, dst) = fixture("retry");
        fs::write(src.join("host.jsonl"), b"original").unwrap();
        fs::create_dir(src.join("ui.jsonl")).unwrap();
        fs::write(src.join("config.toml"), b"saved").unwrap();
        assert!(import(&src, &dst).is_err());
        assert!(!dst.join("config.toml").exists());
        fs::rename(src.join("ui.jsonl"), src.join("blocked")).unwrap();
        fs::write(src.join("ui.jsonl"), b"recovered").unwrap();
        assert!(import(&src, &dst).unwrap());
        assert_eq!(fs::read(dst.join("ui.jsonl")).unwrap(), b"recovered");
        assert_eq!(fs::read(dst.join("config.toml")).unwrap(), b"saved");
    }
}
