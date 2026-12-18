//! Timings and limits of one connection (Env/SQLite.hs reconnect interval 2 s to 180 s).
use std::time::Duration;

use crate::encoding::{Version, VersionRange};

use super::clock::system_wall_clock;
use super::version::{MAX_VERSION, MIN_VERSION};

#[derive(Debug, Clone)]
pub struct ConnConfig {
    /// How long a command waits for its answer.
    pub command_timeout: Duration,
    /// Idle time between keepalive PINGs; zero turns them off.
    pub ping_interval: Duration,
    /// Bounds TCP, TLS and the SMP handshake together.
    pub connect_timeout: Duration,
    /// Consecutive silent timeouts that make the connection give up.
    pub max_timeouts: u32,
    /// A timeout this much later than scheduled means the process was suspended, so probe instead of judging.
    pub late_after: Duration,
    /// Commands waiting for an answer; more are refused.
    pub max_pending: usize,
    /// Commands queued for the writer; more are refused with `Busy`.
    pub queue_capacity: usize,
    pub reconnect_min: Duration,
    pub reconnect_max: Duration,
    pub versions: VersionRange,
    /// Send our DH key so blocks are sbc-chain encrypted, as the Haskell client does.
    pub block_encryption: bool,
    /// Seconds since the Unix epoch, which server certificates must be valid at.
    pub wall_clock: fn() -> i64,
}

/// The timings of a client's relay connections that a program may set for its link: a slow or
/// unreliable one (2G) wants longer timeouts, more patience before a connection is given up, and
/// fewer keepalives. Each `None` keeps [`ConnConfig`]'s default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RelayTimings {
    /// How long a relay command waits for its answer (15 s).
    pub command_timeout: Option<Duration>,
    /// TCP, TLS and the SMP handshake together (20 s).
    pub connect_timeout: Option<Duration>,
    /// Idle time between keepalive PINGs (30 s); zero turns them off.
    pub ping_interval: Option<Duration>,
    /// Silent timeouts in a row before a connection is given up (2); at least 1.
    pub max_timeouts: Option<u32>,
    /// The longest wait before dialling a relay again (180 s); never below the shortest (2 s).
    pub reconnect_max: Option<Duration>,
}

impl RelayTimings {
    /// `config` with these timings over it.
    pub fn apply(&self, config: &mut ConnConfig) {
        if let Some(t) = self.command_timeout {
            config.command_timeout = t;
        }
        if let Some(t) = self.connect_timeout {
            config.connect_timeout = t;
        }
        if let Some(t) = self.ping_interval {
            config.ping_interval = t;
        }
        if let Some(n) = self.max_timeouts {
            config.max_timeouts = n.max(1);
        }
        if let Some(t) = self.reconnect_max {
            config.reconnect_max = t.max(config.reconnect_min);
        }
    }
}

impl Default for ConnConfig {
    fn default() -> Self {
        Self {
            command_timeout: Duration::from_secs(15),
            ping_interval: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(20),
            max_timeouts: 2,
            late_after: Duration::from_secs(5),
            max_pending: 1024,
            queue_capacity: 256,
            reconnect_min: Duration::from_secs(2),
            reconnect_max: Duration::from_secs(180),
            versions: VersionRange::new(Version(MIN_VERSION), Version(MAX_VERSION))
                .unwrap_or_else(|| VersionRange::single(Version(MAX_VERSION))),
            block_encryption: true,
            wall_clock: system_wall_clock,
        }
    }
}

#[cfg(test)]
mod relay_timings_tests {
    use super::*;

    #[test]
    fn timings_given_replace_the_defaults_and_the_rest_stay() {
        let mut c = ConnConfig::default();
        RelayTimings {
            command_timeout: Some(Duration::from_secs(45)),
            max_timeouts: Some(4),
            ..RelayTimings::default()
        }
        .apply(&mut c);
        assert_eq!(c.command_timeout, Duration::from_secs(45));
        assert_eq!(c.max_timeouts, 4);
        let d = ConnConfig::default();
        assert_eq!(
            (c.connect_timeout, c.ping_interval, c.reconnect_max),
            (d.connect_timeout, d.ping_interval, d.reconnect_max)
        );
    }

    #[test]
    fn nonsense_is_held_to_the_least_that_works() {
        let mut c = ConnConfig::default();
        RelayTimings {
            max_timeouts: Some(0),
            reconnect_max: Some(Duration::from_millis(1)),
            ..RelayTimings::default()
        }
        .apply(&mut c);
        assert_eq!(c.max_timeouts, 1);
        assert_eq!(c.reconnect_max, c.reconnect_min);
    }
}
