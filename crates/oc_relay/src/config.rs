use std::{net::IpAddr, path::PathBuf, time::Duration};

use clap::Parser;
use serde::Deserialize;

/// Command line: settings as options, or from a TOML file
#[derive(Parser, Debug)]
#[command(version, about = "Open Combat relay server", long_about = None)]
pub struct Cli {
    /// TOML file of settings (its values replace command line ones; missing ones are defaults)
    #[arg(long)]
    pub config: Option<PathBuf>,
    #[command(flatten)]
    pub settings: Config,
}

impl Cli {
    pub fn into_config(self) -> anyhow::Result<Config> {
        let Some(path) = self.config else {
            return Ok(self.settings);
        };
        let content = std::fs::read_to_string(&path)
            .map_err(|e| anyhow::anyhow!("Read {}: {e}", path.display()))?;
        toml::from_str(&content).map_err(|e| anyhow::anyhow!("Parse {}: {e}", path.display()))
    }
}

#[derive(clap::Args, Deserialize, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    #[arg(long, default_value = "0.0.0.0")]
    pub address: IpAddr,
    #[arg(long, default_value_t = 7100)]
    pub port: u16,
    /// Maximum size of a message (bytes)
    #[arg(long, default_value_t = 64 * 1024 * 1024)]
    pub max_message_size: usize,
    #[arg(long, default_value_t = 1024)]
    pub max_rooms: usize,
    /// Maximum players by room, host included (a battle room: world server and both battle guis)
    #[arg(long, default_value_t = 3)]
    pub max_players: usize,
    #[arg(long, default_value_t = 10_000)]
    pub max_connections: usize,
    /// Bytes per second a connection can send (averaged over the burst)
    #[arg(long, default_value_t = 16 * 1024 * 1024)]
    pub rate: u64,
    /// Bytes a connection can send at once
    #[arg(long, default_value_t = 128 * 1024 * 1024)]
    pub rate_burst: u64,
    /// Bytes kept for a reconnecting player while it waits for the game state
    #[arg(long, default_value_t = 64 * 1024 * 1024)]
    pub resync_buffer: usize,
    /// Seconds a disconnected player has to come back
    #[arg(long, default_value_t = 60)]
    pub grace: u64,
    /// Seconds the host has to send the game state to a reconnected player
    #[arg(long, default_value_t = 20)]
    pub snapshot_timeout: u64,
    /// Seconds a new connection has to send its first request
    #[arg(long, default_value_t = 10)]
    pub handshake_timeout: u64,
    /// Seconds between pings
    #[arg(long, default_value_t = 1)]
    pub ping_interval: u64,
    /// Seconds without anything received before a connection is considered dead
    #[arg(long, default_value_t = 15)]
    pub ping_timeout: u64,
    /// Seconds between metrics logs
    #[arg(long, default_value_t = 60)]
    pub metrics_interval: u64,
}

impl Default for Config {
    fn default() -> Self {
        Cli::parse_from(["oc_relay"]).settings
    }
}

impl Config {
    pub fn grace(&self) -> Duration {
        Duration::from_secs(self.grace)
    }

    pub fn snapshot_timeout(&self) -> Duration {
        Duration::from_secs(self.snapshot_timeout)
    }

    pub fn handshake_timeout(&self) -> Duration {
        Duration::from_secs(self.handshake_timeout)
    }

    pub fn ping_interval(&self) -> Duration {
        Duration::from_secs(self.ping_interval)
    }

    pub fn ping_timeout(&self) -> Duration {
        Duration::from_secs(self.ping_timeout)
    }

    pub fn metrics_interval(&self) -> Duration {
        Duration::from_secs(self.metrics_interval)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_toml_missing_values_are_defaults() {
        let config: Config = toml::from_str("port = 9000\ngrace = 30").unwrap();

        assert_eq!(config.port, 9000);
        assert_eq!(config.grace, 30);
        assert_eq!(config.max_players, Config::default().max_players);
    }
}
