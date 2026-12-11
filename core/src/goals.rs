use crate::{DwellError, Millis};

/// What a goal limits. Goals stay on the device that set them; they never sync.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum GoalTarget {
    /// Screen time across all devices, overlapping time counted once (`DayDetail::wall_ms`).
    Total,
    /// One canonical app (`DayItem::app_key`) on every device. A browser's sites don't count.
    /// Sums device time, including overlaps, to match the app totals shown in reports.
    App { app_key: String, name: String },
    /// One domain across every browser and device.
    Site { domain: String },
}

/// A daily limit: a day meets it when its time stays at or under `daily_limit_ms`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record, serde::Serialize, serde::Deserialize)]
pub struct Goal {
    pub target: GoalTarget,
    pub daily_limit_ms: Millis,
}

pub(crate) const META_KEY: &str = "goals";
pub const MAX_GOALS: usize = 50;
pub const MIN_GOAL_LIMIT_MS: Millis = 300_000;
const DAY_MS: Millis = 86_400_000;

pub(crate) fn check(goals: &[Goal]) -> Result<(), DwellError> {
    let bad = |m: &str| Err(DwellError::InvalidArgument(m.into()));
    if goals.len() > MAX_GOALS {
        return bad("at most 50 goals");
    }
    for (i, goal) in goals.iter().enumerate() {
        if !(MIN_GOAL_LIMIT_MS..=DAY_MS).contains(&goal.daily_limit_ms) {
            return bad("a daily limit must be between 5 minutes and 24 hours");
        }
        let same = |g: &Goal| match (&g.target, &goal.target) {
            (GoalTarget::App { app_key: a, .. }, GoalTarget::App { app_key: b, .. }) => a == b,
            (a, b) => a == b,
        };
        if goals[..i].iter().any(same) {
            return bad("two goals share a target");
        }
        let empty = match &goal.target {
            GoalTarget::Total => false,
            GoalTarget::App { app_key, .. } => app_key.is_empty(),
            GoalTarget::Site { domain } => domain.is_empty(),
        };
        if empty {
            return bad("a goal needs an app or a site");
        }
    }
    Ok(())
}

/// A value this build can't parse reads as no goals, so a downgrade never blocks the app.
pub(crate) fn parse(value: Option<String>) -> Vec<Goal> {
    value
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}
