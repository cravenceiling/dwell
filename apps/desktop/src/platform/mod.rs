//! The platform seam: the same plain functions on each OS, picked at compile time. No trait,
//! since a build never has more than one implementation.

mod migration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("Dwell desktop builds for macOS and Linux only");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pref {
    OnboardingDone,
    RecordSafariSites,
}

pub enum Instance {
    Primary(InstanceGuard),
    /// Another process owns the app; it got this launch's `show` and activation token. macOS
    /// leaves single instance to LaunchServices.
    #[cfg(target_os = "linux")]
    Forwarded,
}

/// Called with `(show, activation token)` when a later launch forwards to this one.
pub type OnActivate = Box<dyn Fn(bool, String) + Send + Sync>;
/// Called at most once, on any thread, when collection can't start.
pub type OnFatal = Box<dyn FnOnce(String) + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Present,
    Away,
    Paused,
}

pub type OnSeen = Box<dyn Fn(i64, Seen) + Send>;

/// What the devices say right now; `crate::busy` decides what it means for breaks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Signals {
    pub mic: Vec<MicUser>,
    pub camera: bool,
    /// The screen is captured.
    pub sharing: bool,
}

/// A process recording from a microphone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicUser {
    /// A macOS bundle ID, or the executable's name.
    pub id: String,
    pub name: String,
    pub pid: i32,
}
