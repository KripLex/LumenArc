//! No hardware access. A file simulates the mouse, initially at 1000 Hz.
use std::{env, fs, io, process::ExitCode};

fn simulate() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let current = match fs::read_to_string("simulated-rate.txt") {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => "1000".into(),
        Err(e) => return Err(e),
    };
    let valid = |s: &str| matches!(s, "125" | "250" | "500" | "1000");
    if !valid(&current) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let target = match args.as_slice() {
        [cmd] if cmd == "status" => {
            println!(
                r#"{{"connected":true,"connection":"2.4G","battery":85,"charging":false,"polling_rate":{current}}}"#
            );
            return Ok(());
        }
        [cmd, hz] if cmd == "set-polling-rate" && valid(hz) => {
            if !fs::exists("original-rate.txt")? {
                fs::File::create_new("original-rate.txt")
                    .and_then(|mut f| io::Write::write_all(&mut f, current.as_bytes()))?;
            }
            hz.clone()
        }
        [cmd] if cmd == "restore" => fs::read_to_string("original-rate.txt")?,
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    if !valid(&target) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    fs::write("simulated-rate.tmp", &target)?;
    fs::rename("simulated-rate.tmp", "simulated-rate.txt")?;
    println!(r#"{{"success":true,"polling_rate":{target}}}"#);
    Ok(())
}

fn main() -> ExitCode {
    if simulate().is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
