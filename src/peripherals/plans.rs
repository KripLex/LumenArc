use super::{Device, Rule, verified_rates};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Profile {
    pub rule: Rule,
    pub enabled: bool,
    #[serde(default)]
    pub since: Option<i64>,
    pub hold: Option<(u16, i64)>,
}

impl Profile {
    pub fn disable(&mut self) {
        self.enabled = false;
        self.hold = None;
        self.since = None;
    }
    pub fn capture(d: &Device) -> Self {
        Self {
            rule: d.rule,
            enabled: d.armed,
            hold: d.hold,
            since: d.since,
        }
    }

    pub fn select(self, d: &mut Device) {
        d.rule = self.rule;
        d.armed = self.enabled;
        d.hold = self.hold;
        d.since = self.since;
        d.failed = false;
        d.next = None;
        d.target = None;
    }
}

pub const MAX_PROFILES: usize = 1024;
pub const OFFICIAL: [&str; 2] = ["cherry.mx83", "keychron.m6-1k"];
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Plans {
    // Preserve the four historical slots byte-for-byte in their original order.
    pub interfaces: [Profile; 4],
    #[serde(default)]
    pub profiles: std::collections::BTreeMap<String, [Profile; 2]>,
    #[serde(default)]
    pub v1_sources: std::collections::BTreeMap<String, String>,
    // Discovery and one-off commands may need per-connection defaults, but
    // must not allocate durable history for devices the user hasn't saved.
    #[serde(skip)]
    pub previews: std::collections::BTreeMap<(String, usize), Profile>,
    #[serde(skip)]
    pub defaults: std::collections::BTreeMap<String, [Profile; 2]>,
    #[serde(skip)]
    pub sources: std::collections::BTreeMap<String, String>,
}
impl Plans {
    pub fn profile(&mut self, id: &str, slot: usize) -> &mut Profile {
        if !self.previews.is_empty()
            && let Some(p) = self.previews.get_mut(&(id.to_owned(), slot))
        {
            return p;
        }
        if let Some(i) = OFFICIAL.iter().position(|s| *s == id) {
            &mut self.interfaces[2 * i + slot]
        } else {
            let pair = if let Some(pair) = self.profiles.get_mut(id) {
                pair
            } else {
                self.defaults.entry(id.into()).or_default()
            };
            &mut pair[slot]
        }
    }
    pub fn disable(&mut self, id: &str) {
        for slot in 0..2 {
            self.profile(id, slot).disable();
            if let Some(pair) = self.profiles.get_mut(id) {
                pair[slot].disable();
            }
        }
    }
    pub fn enroll(&mut self, id: &str) -> bool {
        if OFFICIAL.contains(&id) {
            return true;
        }
        if !self.profiles.contains_key(id) {
            if self.profiles.len() >= MAX_PROFILES {
                return false;
            }
            self.profiles
                .insert(id.to_owned(), self.defaults.remove(id).unwrap_or_default());
        }
        if let Some(hash) = self.sources.get(id) {
            self.v1_sources.insert(id.to_owned(), hash.clone());
        }
        true
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut plans = if let Ok(legacy) = serde_json::from_slice::<[Rule; 2]>(bytes) {
            let mut migrated = Self::default();
            for (n, profile) in migrated.interfaces.iter_mut().enumerate() {
                let rule = legacy[n / 2];
                if rule.valid_for(n) {
                    profile.rule = rule;
                }
            }
            migrated
        } else {
            serde_json::from_slice::<Self>(bytes).ok()?
        };
        for (n, p) in plans.interfaces.iter_mut().enumerate() {
            if !p.rule.valid_for(n) {
                return None;
            }
            p.enabled &= p.rule.plan.mode != 0;
            p.hold = p
                .hold
                .filter(|(hz, _)| p.enabled && verified_rates(n).contains(hz));
        }
        if plans.profiles.len() > MAX_PROFILES {
            return None;
        }
        Some(plans)
    }

    pub fn load() -> Option<Self> {
        match std::fs::read(crate::dir().join("peripherals.json")) {
            Ok(bytes) => Self::decode(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Self::default()),
            Err(_) => None,
        }
    }

    pub fn save(&self) -> bool {
        if self.profiles.len() > MAX_PROFILES {
            return false;
        }
        cfg!(test)
            || crate::background::save("peripherals.json", &serde_json::to_vec(self).unwrap())
                .is_ok()
    }
}
