//! Low brightness is verified per physical interface and hardware scale.
use super::*;
use crate::safety::{self, Decision};
use anyhow::{Context, Result, ensure};

const FILE: &str = "brightness-verified.json";
#[derive(Default, Serialize, Deserialize)]
struct Levels {
    range: [u32; 2],
    steps: Vec<u32>,
    verified: BTreeSet<u32>,
    // Also serves as a durable fence during a trial or after a rejection.
    rejected: BTreeSet<u32>,
}
impl Levels {
    fn matches(&self, d: &Device) -> bool {
        self.range == [d.min, d.max] && self.steps == d.levels
    }
}

#[derive(Default)]
pub(super) struct Registry {
    entries: BTreeMap<String, Levels>,
    pub policy: safety::Settings,
    invalid: bool,
    disk: bool,
}
impl Registry {
    pub fn load() -> Self {
        let data = load_file(FILE);
        Self {
            invalid: data.is_err(),
            entries: data.ok().flatten().unwrap_or_default(),
            disk: true,
            policy: safety::Settings::load(),
        }
    }
    fn save(&mut self) -> bool {
        if self.invalid {
            return false;
        }
        if !self.disk {
            return true;
        }
        let data = serde_json::to_vec(&self.entries).unwrap();
        self.invalid = data.len() > 65536 || crate::background::save(FILE, &data).is_err();
        !self.invalid
    }
    fn levels(&mut self, d: &Device) -> Option<&mut Levels> {
        if self.invalid || self.entries.len() >= MAX_ORIGINALS && !self.entries.contains_key(&d.id)
        {
            return None;
        }
        let entry = self.entries.entry(d.id.clone()).or_default();
        if !entry.matches(d) {
            *entry = Levels {
                range: [d.min, d.max],
                steps: d.levels.clone(),
                ..Default::default()
            };
        }
        Some(entry)
    }
    pub fn observe(&mut self, d: &Device) {
        if d.display_value(d.raw) <= safety::LOW
            && let Some(p) = self.levels(d)
            && !p.rejected.contains(&d.raw)
            && p.verified.insert(d.raw)
        {
            self.save();
        }
    }
    pub fn describe(&self, d: &Device) -> Vec<u32> {
        let Some(p) = self
            .entries
            .get(&d.id)
            .filter(|p| p.matches(d) && !self.invalid)
        else {
            return vec![];
        };
        (0..=safety::LOW)
            .filter(|&v| {
                p.verified.contains(&d.raw_brightness(v))
                    && d.display_value(d.raw_brightness(v)) <= safety::LOW
            })
            .collect()
    }
    pub fn forget(&mut self, d: &Device) -> bool {
        self.entries.remove(&d.id);
        self.observe(d);
        self.save()
    }
    pub fn decision(&self, d: &Device, value: u32, manual: bool) -> Decision {
        let percent = d.display_value(value);
        if percent > safety::LOW {
            return Decision::Direct;
        }
        if self.invalid {
            return Decision::Skip;
        }
        let p = self.entries.get(&d.id).filter(|p| p.matches(d));
        if !manual && p.is_some_and(|p| p.rejected.contains(&value)) {
            return Decision::Skip;
        }
        self.policy.brightness(
            percent,
            p.is_some_and(|p| p.verified.contains(&value)),
            manual,
        )
    }
    pub fn rejected(&self, d: &Device, value: u32) -> bool {
        self.entries
            .get(&d.id)
            .is_some_and(|p| p.matches(d) && p.rejected.contains(&value))
    }
    pub fn trial(
        &mut self,
        d: &Device,
        value: u32,
        started: &mut bool,
        permit: Option<(String, bool)>,
    ) -> Result<bool> {
        let p = self.levels(d).context("验证记录不可写")?;
        p.rejected.insert(value);
        ensure!(self.save());
        let request = Trial {
            permit,
            id: d.id.clone(),
            from: d.raw,
            to: value,
            range: [d.min, d.max],
            steps: d.levels.clone(),
        };
        let Some(keep) = safety::launch_tracked("--brightness-worker", &request, started)? else {
            // Revocation before the first write is not a rejected trial.
            self.levels(d)
                .context("验证记录不可写")?
                .rejected
                .remove(&value);
            ensure!(self.save());
            return Ok(false);
        };
        let actual = hardware::reread(d)?;
        ensure!(actual == if keep { value } else { d.raw });
        if keep {
            let p = self.levels(d).context("验证记录不可写")?;
            p.verified.insert(value);
            p.rejected.remove(&value);
            ensure!(self.save());
        }
        Ok(keep)
    }
}
#[derive(Serialize, Deserialize)]
struct Trial {
    permit: Option<(String, bool)>,
    id: String,
    from: u32,
    to: u32,
    range: [u32; 2],
    steps: Vec<u32>,
}

pub(crate) fn worker() -> Result<Option<bool>> {
    use std::io::Read;
    let trial: Trial = serde_json::from_reader(std::io::stdin().take(16384))?;
    ensure!(crate::single("BrightnessWorker"));
    let mut report = Report::default();
    let devices = hardware::read(&mut report, &Rules::default(), Action::VerifyRemoval);
    ensure!(!report.incomplete);
    let d = devices
        .iter()
        .find(|d| d.id == trial.id)
        .context("屏幕已断开")?;
    let (from, to) = (trial.from, trial.to);
    ensure!(d.raw == from && trial.range == [d.min, d.max] && trial.steps == d.levels);
    ensure!((d.min..=d.max).contains(&to) && d.display_value(to) <= safety::LOW);
    ensure!(d.levels.is_empty() || d.levels.contains(&to));
    // The WMI child only accepts advertised levels. Never begin a trial
    // if it would reject the command to restore the original brightness.
    if from != to && matches!(d.port, hardware::Port::Internal(_)) {
        ensure!(d.levels.contains(&from));
    }
    ensure!(hardware::reread(d)? == from);
    if from == to {
        let confirmed = if crate::sandbox() {
            crate::dir().join("mock-brightness-keep").exists()
        } else {
            safety::confirm("验证当前亮度（不更改）", d.format(from), d.format(to))
        };
        ensure!(hardware::reread(d)? == from);
        return Ok(Some(confirmed));
    }
    if !safety::authorized(trial.permit.as_ref(), hardware::supply) {
        return Ok(None);
    }
    let applied = matches!(hardware::write(d,to),Ok(v) if v==to)
        && matches!(hardware::reread(d),Ok(v) if v==to);
    if applied {
        let keep = if crate::sandbox() {
            crate::dir().join("mock-brightness-keep").exists()
        } else {
            safety::confirm("屏幕亮度", d.format(from), d.format(to))
        };
        if keep && matches!(hardware::reread(d),Ok(v) if v==to) {
            return Ok(Some(true));
        }
    }
    // A failed child may already have applied the trial. Re-discover once
    // for rollback only, never retry the trial or rely on a panel index.
    let rollback_devices;
    let mut actual = hardware::reread(d);
    let d = if actual.is_err() && matches!(d.port, hardware::Port::Internal(_)) {
        let mut recovery = Report::default();
        rollback_devices = hardware::read(&mut recovery, &Rules::default(), Action::VerifyRemoval);
        ensure!(!recovery.incomplete);
        let fresh = rollback_devices
            .iter()
            .find(|dev| {
                dev.id == trial.id
                    && matches!(dev.port, hardware::Port::Internal(_))
                    && [dev.min, dev.max] == trial.range
                    && dev.levels == trial.steps
            })
            .context("无法确认试用屏幕")?;
        actual = hardware::reread(fresh);
        ensure!(matches!(actual, Ok(v) if v == from || v == to));
        fresh
    } else {
        d
    };
    // Preserve a later manual adjustment when we can identify one.
    match actual {
        Ok(v) if v == from => {}
        Ok(v) if v != to && (applied || matches!(d.port, hardware::Port::Internal(_))) => {
            anyhow::bail!("亮度已被外部修改")
        }
        _ => {
            ensure!(hardware::write(d, from)? == from && hardware::reread(d)? == from);
        }
    }
    ensure!(applied);
    Ok(Some(false))
}
