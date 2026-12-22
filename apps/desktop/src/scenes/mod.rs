//! Every headless scene, per window. Names are fixed here; bodies live with their owners:
//! `dash.rs` (dashboard), `settings.rs` (settings overlay, panel, fatal).

mod dash;
mod settings;

use crate::ui::dash::Dash;
use crate::ui::fatal::Fatal;
use crate::ui::panel::Panel;

pub type Scenes<S> = &'static [(&'static str, fn(&mut S))];

pub const DASH: Scenes<Dash> = &[
    ("day", dash::day),
    ("hover", dash::hover),
    ("other-popover", dash::other_popover),
    ("device", dash::device),
    ("browser", dash::browser),
    ("site-popover", dash::site_popover),
    ("confirm-filter", dash::confirm_filter),
    ("empty", dash::empty),
    ("loading", dash::loading),
    ("error", dash::error),
    ("details", dash::details),
    ("reduced", dash::reduced),
    ("menu", dash::menu),
    ("about", dash::about),
    ("onboarding", dash::onboarding),
    ("week", dash::week),
    ("week-no-goals", dash::week_no_goals),
    ("week-loading", dash::week_loading),
    ("week-empty", dash::week_empty),
    ("goals", dash::goals),
    ("goals-empty", dash::goals_empty),
    ("settings-general", settings::general),
    ("settings-breaks", settings::breaks),
    ("settings-off", settings::off),
    ("settings-hidden-sites", settings::hidden_sites),
    ("settings-hidden-invalid", settings::hidden_invalid),
    ("settings-off-invalid", settings::off_invalid),
    ("settings-joining", settings::joining),
    ("settings-on", settings::on),
    ("settings-qr", settings::qr),
    ("settings-relay", settings::relay),
    ("settings-relay-unreachable", settings::relay_unreachable),
    ("settings-peer-error", settings::peer_error),
    ("settings-waiting", settings::waiting),
    ("settings-on-revealed", settings::on_revealed),
    ("settings-running", settings::running),
    ("settings-failed", settings::failed),
    ("settings-skipped", settings::skipped),
    ("settings-general-mac", settings::general_mac),
];

pub const PANEL: Scenes<Panel> = &[
    ("panel", settings::panel),
    ("panel-syncing", settings::panel_syncing),
    ("panel-no-breaks", settings::panel_no_breaks),
    ("panel-call", settings::panel_call),
    ("panel-sharing", settings::panel_sharing),
    ("panel-paused", settings::panel_paused),
    ("panel-unknown", settings::panel_unknown),
];

pub const FATAL: Scenes<Fatal> = &[
    ("db-error", settings::db_error),
    ("track-error", settings::track_error),
];

pub const LOOK_AWAY: Scenes<crate::ui::look_away::LookAway> = &[
    ("dark", look_away::dark),
    ("long", look_away::long),
    ("ten-minutes", look_away::ten_minutes),
    ("reduced", look_away::reduced),
    ("gnome", look_away::gnome),
];
mod look_away;
