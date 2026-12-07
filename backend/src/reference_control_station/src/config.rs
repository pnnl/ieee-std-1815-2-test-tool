//! Application configuration for the reference control station.

pub const DEFAULT_MIN_DELAY_MS: u64 = 1000;
pub const DEFAULT_MAX_DELAY_MS: u64 = 30000;

/// Top-level application config.
#[derive(Debug)]
pub(crate) struct AppConfig {
    /// DNP3 protocol settings.
    pub dnp3: Dnp3Config,
    /// Poll schedules.
    pub poll_schedules: Vec<PollSchedule>,
    /// Path to the DER profile JSON file. Empty means no profile.
    pub profile_path: String,
    /// In-memory database configuration.
    pub databases: DatabasesConfig,
    /// How often the profile-driven control loop runs (seconds).
    pub control_loop_interval_secs: u64,
}

/// DNP3 transport config.
#[derive(Debug)]
pub(crate) struct Dnp3Config {
    /// Control station DNP3 address.
    pub control_station_dnp3_address: u16,
    /// Remote outstation address.
    pub outstation_web_host: String,
}

/// A single poll schedule.
#[derive(Debug, Clone)]
pub(crate) struct PollSchedule {
    /// Classes to poll.
    pub classes: Vec<u8>,
    /// Interval in seconds.
    pub interval_secs: u64,
}

pub(crate) use common::profile::DatabasesConfig;
