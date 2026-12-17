//! File status supplied by the desktop host. Rendering never accesses the filesystem.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SnapshotState {
    #[default]
    Empty,
    Available {
        source: Option<String>,
        saved_at: u64,
    },
    Damaged,
    Unavailable {
        snapshot_present: bool,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryView {
    pub owned: bool,
    pub directory: Option<String>,
    pub state: SnapshotState,
    pub error: Option<String>,
}
impl RecoveryView {
    pub const FOREIGN_OWNER: &'static str = "Recovery copy is owned by another window.";

    pub fn can_clear(&self) -> bool {
        match self.state {
            SnapshotState::Available { .. } => self.owned,
            SnapshotState::Damaged => true,
            SnapshotState::Unavailable { snapshot_present } => snapshot_present,
            SnapshotState::Empty => false,
        }
    }
    /// Render through the frontend that owns the recovery panel.
    pub fn details<Backend>(&self, target: &mut impl RecoveryTarget<Backend>) {
        target.show_recovery(self);
    }
}

pub trait RecoveryTarget<Backend> {
    fn show_recovery(&mut self, view: &RecoveryView);
}

// Split full Gregorian 400-year cycles before formatting a Unix timestamp in UTC.
pub fn utc_time(seconds: u64) -> String {
    let days = seconds / 86400;
    let mut year = 1970 + 400 * (days / 146097);
    let mut day = days % 146097;
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    loop {
        let length = 365 + u64::from(leap(year));
        if day < length {
            break;
        }
        day -= length;
        year += 1;
    }
    let mut month = 1;
    for length in [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ] {
        if day < length {
            break;
        }
        month += 1;
        day -= length;
    }
    format!(
        "{year:04}-{month:02}-{:02} {:02}:{:02} UTC",
        day + 1,
        seconds / 3600 % 24,
        seconds / 60 % 60
    )
}
#[cfg(test)]
mod tests;
