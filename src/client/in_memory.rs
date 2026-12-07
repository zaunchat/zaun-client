//! A client on the in-memory SMP server of `agent::testing`, for end-to-end tests without a network (feature `testing`).

use std::sync::Arc;

use crossbeam_channel::unbounded;

use super::builder::ClientBuilder;
use super::error::Result;
use super::handle::Client;
use crate::agent::client::{AgentClient, SystemWallClock};
use crate::agent::testing::{FakeConnector, FakeSmp};
use crate::engine::{NativeAgent, SystemClock};

impl ClientBuilder {
    /// Starts on `server` alone, an in-memory SMP server the clients of a test share:
    /// connections, messages, groups and everything else but files (there is no XFTP
    /// server), with the real agent, engine and store and no network: relays are not
    /// checked, and no XFTP relay is used. The relays given before are replaced by `server`.
    pub fn start_in_memory(self, server: &Arc<FakeSmp>) -> Result<Client> {
        self.start_in_memory_with_file_servers(server, &[])
    }

    /// [`start_in_memory`](Self::start_in_memory) with the XFTP relays `file_servers` on the
    /// list too, for the file requests that touch only the store (`AdoptUpload`,
    /// `ReleaseUpload`); there is still no XFTP server, so any request that would reach one
    /// fails. Give addresses nothing answers (`127.0.0.1`), never a real server's.
    pub fn start_in_memory_with_file_servers(
        mut self,
        server: &Arc<FakeSmp>,
        file_servers: &[String],
    ) -> Result<Client> {
        self.config.relays = std::iter::once(server.address().to_string())
            .chain(file_servers.iter().cloned())
            .collect();
        let server = Arc::clone(server);
        self.start_with(Box::new(SystemClock), move |config, log| {
            let (tx, rx) = unbounded();
            let agent = NativeAgent::with_client(&config.relays, log.clone(), |cfg| {
                AgentClient::with_parts(
                    cfg,
                    tx,
                    Arc::new(FakeConnector(server)),
                    Arc::new(crate::smp::SystemClock::new()),
                    Arc::new(SystemWallClock),
                )
            });
            // A check would dial the server's made-up host over the network.
            (agent.without_relay_tests(), rx)
        })
    }
}
