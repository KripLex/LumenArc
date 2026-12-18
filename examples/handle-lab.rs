//! Diagnostic control process: construct and drop WinRT objects without
//! requesting permission, subscribing to updates or obtaining coordinates.
#[path = "../src/diagnostics/resources.rs"]
mod resources;
use std::{thread, time::Duration};
use windows::{Devices::Geolocation::Geolocator, Win32::System::WinRT::*};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

fn sample(label: &str) {
    let mut handles = 0;
    assert_ne!(
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut handles) },
        0
    );
    println!(
        "{}",
        serde_json::json!({"stage":label,"handles":handles,"resources":resources::inspect()})
    );
}
fn apartment(count: usize) -> windows::core::Result<()> {
    // A single balanced apartment for the duration of each control.
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    let result = (0..count).try_for_each(|i| {
        let g = Geolocator::new()?;
        if i == 0 {
            sample("locator-live")
        }
        drop(g);
        Ok(())
    });
    unsafe { RoUninitialize() }
    result
}
fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--empty") {
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--once") {
        return Ok(apartment(1)?);
    }
    sample("start");
    for _ in 0..100 {
        std::hint::black_box(resources::inspect());
    }
    sample("snapshots-100");
    for _ in 0..20 {
        thread::spawn(|| {}).join().expect("thread");
    }
    thread::sleep(Duration::from_millis(300));
    sample("threads-20");
    for _ in 0..20 {
        thread::spawn(|| apartment(0)).join().expect("runtime")?;
    }
    sample("winrt-20");
    let empty = std::process::Command::new(std::env::current_exe()?)
        .arg("--empty")
        .output()?;
    anyhow::ensure!(empty.status.success());
    sample("empty-child");
    for i in 0..20 {
        let child = std::process::Command::new(std::env::current_exe()?)
            .arg("--once")
            .output()?;
        anyhow::ensure!(
            child.status.success(),
            "control child failed: {}",
            child.status
        );
        if i == 0 {
            sample("isolated-1");
        }
    }
    sample("isolated-20");
    thread::spawn(|| apartment(20))
        .join()
        .expect("one apartment")?;
    thread::sleep(Duration::from_millis(500));
    sample("locator-20");
    thread::sleep(Duration::from_secs(10));
    sample("settled");
    Ok(())
}
