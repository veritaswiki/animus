//! Core runtime primitives for Animus:
//! - FreeHand four-track context management and working context externalization
//! - Harness² CAS gene snapshots (`c1..c8`) and `<= 3 KB` always-on hot compiler
//! - Heterogeneous DAG orchestration (Agent + Code nodes) and evolution gates

use animus_protocol::{Channel, ChannelSpec, ProfileConfig, ProtocolError};

/// Runtime bootstrap container holding validated configuration and isolated channel paths.
#[derive(Debug, Clone)]
pub struct CoreRuntime {
    pub spec: ChannelSpec,
    pub config: ProfileConfig,
}

impl CoreRuntime {
    /// Initializes a validated [`CoreRuntime`] for the given channel and home directory.
    pub fn bootstrap(
        channel: Channel,
        home_dir: impl AsRef<std::path::Path>,
        config: ProfileConfig,
    ) -> Result<Self, ProtocolError> {
        config.validate()?;
        let spec = channel.spec(home_dir);
        Ok(Self { spec, config })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn bootstraps_isolated_runtime() {
        let rt = CoreRuntime::bootstrap(
            Channel::Dev,
            Path::new("/tmp/animus-core-test"),
            ProfileConfig::default(),
        )
        .expect("default config should bootstrap cleanly");
        assert_eq!(rt.spec.channel, Channel::Dev);
        assert_eq!(rt.spec.http_port, 17421);
    }
}
