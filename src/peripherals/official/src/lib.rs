//! Both devices speak the public v2 JSON Lines protocol. A single worker
//! retains its HID handle (including the M6 receiver listener) for this session.
mod protocol;
use protocol::*;
mod hid;
mod packets;
use anyhow::{Context, Result, ensure};
use hid::Report;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
enum Request {
    Status {
        #[serde(default)]
        refresh: bool,
    },
    SetPollingRate {
        slot: usize,
        session: u64,
        from: u16,
        to: u16,
    },
    Cancel,
}
fn reply(value: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()?;
    Ok(())
}
pub fn serve(model: usize) {
    if let Err(e) = run(model) {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
fn run(model: usize) -> Result<()> {
    let (requests, input) = mpsc::sync_channel(2);
    let token = Arc::new(Mutex::new(None::<Arc<()>>));
    let cancel = token.clone();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if line.len() > 8192 {
                break;
            }
            let Ok(req) = serde_json::from_str::<Request>(&line) else {
                break;
            };
            if matches!(req, Request::Cancel) {
                cancel.lock().unwrap().take();
                continue;
            }
            let ticket = if matches!(req, Request::SetPollingRate { .. }) {
                let arc = Arc::new(());
                let weak = Arc::downgrade(&arc);
                *cancel.lock().unwrap() = Some(arc);
                Some(weak)
            } else {
                None
            };
            if requests.send((req, ticket)).is_err() {
                break;
            }
        }
        cancel.lock().unwrap().take();
    });
    let mut latest = [Reading::default(); 2];
    let test =
        std::env::var_os("LUMENARC_TEST_DIR").or_else(|| std::env::var_os("SOLUME_TEST_DIR"));
    let simulated = test
        .as_ref()
        .is_some_and(|dir| std::path::Path::new(dir).join("mock-official").exists());
    let (tx, rx) = mpsc::channel();
    let mut worker = None;
    let delay = Duration::from_secs(13);
    for (req, ticket) in input {
        match req {
            Request::Status { refresh } => {
                if test.is_some() {
                    if simulated && !latest[0].present {
                        latest[0] = Reading {
                            session: 1,
                            present: true,
                            supported: true,
                            percent: Some([84, 99][model]),
                            flag: Some(true),
                            rates: [Some(1000); 2],
                            at: jiff::Timestamp::now().as_second(),
                            ..Default::default()
                        };
                    }
                } else {
                    let first = worker.is_none();
                    let wake = worker.get_or_insert_with(|| hid::start(tx.clone(), model));
                    if !first {
                        while let Ok(Report::Status(_, r)) = rx.try_recv() {
                            latest = r
                        }
                        if refresh {
                            wake.try_send(Work::Refresh).ok();
                        }
                    }
                    if first || refresh {
                        let Report::Status(id, r) = rx.recv_timeout(delay)? else {
                            anyhow::bail!("status")
                        };
                        ensure!(id == model);
                        latest = r;
                    }
                }
                reply(json!({"readings":latest}))?;
            }
            Request::SetPollingRate {
                slot,
                session,
                from,
                to,
            } => {
                ensure!(slot < 2 && session != 0 && verified_rates(model * 2 + slot).contains(&to));
                let status = latest[slot];
                if !status.supported
                    || status.waiting
                    || !status.present
                    || status.session != session
                    || status.rates[slot] != Some(from)
                {
                    reply(json!({"success":false,"deferred":true}))?;
                    continue;
                }
                if simulated {
                    latest[slot].rates =
                        packets::simulate(model, status.rates, to).context("simulation")?;
                    reply(json!({"success":true,"polling_rate":to}))?;
                    continue;
                }
                worker
                    .as_ref()
                    .context("status required")?
                    .send(Work::Write {
                        session,
                        from,
                        to,
                        automatic: ticket,
                    })
                    .map_err(|_| anyhow::anyhow!("worker"))?;
                // Slow MX transactions can require over 40 exchanges, plus
                // a full retry of the verification snapshot. Keep a single
                // deadline even when intermediate status reports arrive.
                let started = std::time::Instant::now();
                loop {
                    match rx.recv_timeout(WRITE_TIMEOUT.saturating_sub(started.elapsed()))? {
                        Report::Status(_, r) => latest = r,
                        Report::Deferred => {
                            reply(json!({"success":false,"deferred":true}))?;
                            break;
                        }
                        Report::Done(ok) => {
                            if ok {
                                if model == 1 {
                                    latest[slot].rates = [Some(to); 2]
                                } else {
                                    latest[slot].rates[slot] = Some(to)
                                }
                            }
                            let mut response = json!({"success":ok,"polling_rate":to});
                            if hid::config::ARCHIVE_WARNING
                                .swap(false, std::sync::atomic::Ordering::AcqRel)
                            {
                                response["archive_warning"] = json!(true);
                            }
                            reply(response)?;
                            break;
                        }
                    }
                }
            }
            Request::Cancel => unreachable!(),
        }
    }
    Ok(())
}
