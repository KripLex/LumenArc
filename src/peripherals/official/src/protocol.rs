use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reading {
    #[serde(default)]
    pub session: u64,
    #[serde(default)]
    pub supported: bool,
    #[serde(default)]
    pub waiting: bool,
    #[serde(default)]
    pub bluetooth: bool,
    pub other: bool,
    pub present: bool,
    pub ambiguous: bool,
    pub listening: bool,
    pub percent: Option<u8>,
    pub flag: Option<bool>,
    pub rates: [Option<u16>; 2],
    pub at: i64,
}

// These are the only configurations covered by reversible hardware trials.
// The HID layer must still check model, protocol, connection and readiness.
pub const MX: &[u16] = &[125, 250, 500, 1000, 2000, 4000, 8000];
pub const M6: &[u16] = &[125, 500, 1000];
pub fn verified_rates(interface: usize) -> &'static [u16] {
    match interface {
        0 => MX,
        1 => &[125, 250, 500, 1000],
        2 | 3 => M6,
        _ => &[],
    }
}

pub enum Work {
    Refresh,
    Write {
        session: u64,
        from: u16,
        to: u16,
        automatic: Option<std::sync::Weak<()>>,
    },
}

// Includes discovery, queued refresh, the full transaction and final readback.
pub const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

#[cfg(test)]
#[test]
fn transaction_budget_covers_slow_keyboard_with_readback_retry() {
    // Two snapshots before writing, two for verification, nine other
    // exchanges, and settling delays. One exchange can take one second.
    let slow = std::time::Duration::from_secs(4 * 11 + 9 + 2);
    assert!(WRITE_TIMEOUT > slow);
}
