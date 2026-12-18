//! `AgentPort` over the native agent client: ids, errors and events mapped, nothing else.

#[cfg(feature = "native")]
use crossbeam_channel::{Receiver, unbounded};

use super::agent_map::{conn_id, event, failure, native_conn, native_msg};
use super::agent_port::{AgentEvent, AgentFailure, AgentMsgId, AgentPort, ConnId};
use super::log::Log;
use super::presets;
use super::relays::RelayTester;
use crate::agent::AgentError;
use crate::agent::client::{AgentClient, AgentConfig};
use crate::agent::links::ConnectionLink;
use crate::ratchet::PqEncryption;
use crate::smp::{RelayTimings, SmpEvent, SmpServer};
use crate::store::Store;
use crate::types::{ProxyFallback, ProxyMode};

pub struct NativeAgent {
    client: AgentClient,
    log: Log,
    /// The relays as configured, in order; `cfg.servers` is this with the disabled ones last.
    configured: Vec<SmpServer>,
    /// Whether the engine checks the relays over the network (`relay_tester`).
    relay_tests: bool,
}

impl NativeAgent {
    /// `relays` are the config's relays; the `smp://` ones are used, or the presets when none is.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn new(relays: &[String], log: Log) -> (Self, Receiver<SmpEvent>) {
        Self::new_timed(relays, log, RelayTimings::default())
    }

    /// `new`, with the relay connections' `timings` over the defaults.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn new_timed(
        relays: &[String],
        log: Log,
        timings: RelayTimings,
    ) -> (Self, Receiver<SmpEvent>) {
        let (tx, rx) = unbounded();
        (
            Self::with_client_timed(relays, log, timings, |cfg| AgentClient::new(cfg, tx)),
            rx,
        )
    }

    /// Like `new`, with the agent client `make` builds from the config: how it reaches relays,
    /// and where its SMP events go, are up to the caller.
    #[must_use]
    pub fn with_client(
        relays: &[String],
        log: Log,
        make: impl FnOnce(AgentConfig) -> AgentClient,
    ) -> Self {
        Self::with_client_timed(relays, log, RelayTimings::default(), make)
    }

    /// `with_client`, with the relay connections' `timings` over the defaults (in the config
    /// `make` gets: a pool it builds itself takes them from `cfg.smp`).
    #[must_use]
    pub fn with_client_timed(
        relays: &[String],
        log: Log,
        timings: RelayTimings,
        make: impl FnOnce(AgentConfig) -> AgentClient,
    ) -> Self {
        let named = relays.iter().filter(|r| r.starts_with("smp://"));
        let any_named = named.clone().next().is_some();
        let mut servers: Vec<SmpServer> = named.filter_map(|r| r.parse().ok()).collect();
        // Relays the user named but that do not parse leave none: queues fail rather than
        // reach the presets the user did not choose.
        if servers.is_empty() && !any_named {
            servers = presets::defaults();
        }
        let configured = servers.clone();
        let mut cfg = AgentConfig::new(servers);
        cfg.presets = presets::all();
        timings.apply(&mut cfg.smp);
        Self {
            client: make(cfg),
            log,
            configured,
            relay_tests: true,
        }
    }

    /// The engine does not check the relays: for relays that are not on the network, which
    /// a check would only dial in vain.
    #[must_use]
    pub const fn without_relay_tests(mut self) -> Self {
        self.relay_tests = false;
        self
    }
}

fn failed(e: AgentError) -> AgentFailure {
    failure(&e)
}

impl AgentPort for NativeAgent {
    type Smp = SmpEvent;

    fn create_invitation(
        &mut self,
        store: &mut Store,
        pq: bool,
        short: bool,
        user_data: Vec<u8>,
    ) -> Result<ConnId, AgentFailure> {
        let id = self
            .client
            .create_invitation_with(store, pq, short, user_data)
            .map_err(failed)?;
        Ok(conn_id(id))
    }

    fn join(
        &mut self,
        store: &mut Store,
        link: &ConnectionLink,
        conn_info: Vec<u8>,
        pq: bool,
    ) -> Result<ConnId, AgentFailure> {
        let id = self
            .client
            .join(store, link, conn_info, pq)
            .map_err(failed)?;
        Ok(conn_id(id))
    }

    fn allow(
        &mut self,
        store: &mut Store,
        conn: &ConnId,
        conn_info: Vec<u8>,
    ) -> Result<(), AgentFailure> {
        self.client
            .allow(store, native_conn(conn), conn_info)
            .map_err(failed)
    }

    fn send(
        &mut self,
        store: &mut Store,
        conn: &ConnId,
        pq: bool,
        body: Vec<u8>,
    ) -> Result<AgentMsgId, AgentFailure> {
        let id = self
            .client
            .send(store, native_conn(conn), PqEncryption(pq), body)
            .map_err(failed)?;
        Ok(id.0)
    }

    fn ack(
        &mut self,
        store: &mut Store,
        conn: &ConnId,
        msg_id: AgentMsgId,
        receipt: Option<Vec<u8>>,
    ) -> Result<(), AgentFailure> {
        self.client
            .ack(store, native_conn(conn), native_msg(msg_id), receipt)
            .map_err(failed)
    }

    fn create_address(
        &mut self,
        store: &mut Store,
        short: bool,
        user_data: Vec<u8>,
    ) -> Result<ConnId, AgentFailure> {
        let id = self
            .client
            .create_address(store, short, user_data)
            .map_err(failed)?;
        Ok(conn_id(id))
    }

    fn create_group_address(
        &mut self,
        store: &mut Store,
        user_data: Vec<u8>,
        client_data: String,
    ) -> Result<ConnId, AgentFailure> {
        let id = self
            .client
            .create_address_with(store, true, user_data, Some(client_data))
            .map_err(failed)?;
        Ok(conn_id(id))
    }

    fn create_channel_link(
        &mut self,
        store: &mut Store,
        root: &crate::crypto::PrivateKey,
        entity_id: Vec<u8>,
        owners: Vec<crate::agent::short_link::OwnerAuth>,
        user_data: crate::engine::agent_port::LinkUserData,
        client_data: String,
    ) -> Result<ConnId, AgentFailure> {
        let id = self
            .client
            .create_channel_link(store, root, entity_id, owners, user_data, client_data)
            .map_err(failed)?;
        Ok(conn_id(id))
    }

    fn set_link_data(
        &mut self,
        store: &mut Store,
        conn: &ConnId,
        owners: Vec<crate::agent::short_link::OwnerAuth>,
        relays: Vec<crate::agent::links::ConnShortLink>,
        user_data: Vec<u8>,
    ) -> Result<(), AgentFailure> {
        self.client
            .set_link_data(store, native_conn(conn), owners, relays, user_data)
            .map_err(failed)
    }

    fn lookup_link(
        &mut self,
        store: &mut Store,
        link: &crate::agent::links::ConnShortLink,
    ) -> Result<ConnId, AgentFailure> {
        let id = self.client.lookup_link(store, link).map_err(failed)?;
        Ok(conn_id(id))
    }

    fn accept_request(
        &mut self,
        store: &mut Store,
        invitation: &[u8],
        conn_info: Vec<u8>,
        pq: bool,
    ) -> Result<ConnId, AgentFailure> {
        let id = self
            .client
            .accept_contact(store, invitation, conn_info, pq)
            .map_err(failed)?;
        Ok(conn_id(id))
    }

    fn reject_request(&mut self, store: &mut Store, invitation: &[u8]) -> Result<(), AgentFailure> {
        self.client
            .reject_contact(store, invitation)
            .map_err(failed)
    }

    fn delete(&mut self, store: &mut Store, conn: &ConnId, wait: bool) -> Result<(), AgentFailure> {
        self.client
            .delete(store, native_conn(conn), wait)
            .map_err(failed)
    }

    fn subscribe_all(&mut self, store: &mut Store) -> Result<(), AgentFailure> {
        self.client.subscribe_all(store).map_err(failed)
    }

    fn on_smp(&mut self, store: &mut Store, ev: SmpEvent) {
        self.client.on_smp(store, ev);
    }

    fn on_tick(&mut self, store: &mut Store, now_ms: i64) {
        self.client.on_tick(store, now_ms);
    }

    fn next_wake(&self) -> Option<i64> {
        self.client.next_wake()
    }

    fn cork(&mut self) {
        self.client.cork();
    }

    fn flush(&mut self) {
        self.client.flush();
    }

    fn seal(&mut self, turn: u64) {
        self.client.seal(turn);
    }

    fn release(&mut self, upto: u64) {
        self.client.release(upto);
    }

    fn discard(&mut self) {
        self.client.discard();
    }

    fn reconnect_all(&mut self) {
        self.client.reconnect_all();
    }

    fn close(&mut self) {
        self.client.close();
    }

    fn pq_on(&self, conn: &ConnId) -> bool {
        self.client.pq_on(native_conn(conn))
    }

    fn sync_state(&self, conn: &ConnId) -> Option<crate::agent::resync::SyncState> {
        let c = self.client.conn(native_conn(conn)).ok()?;
        Some(c.rec.sync_state())
    }

    fn ratchet_ad(&mut self, _: &mut Store, conn: &ConnId) -> Result<Vec<u8>, AgentFailure> {
        let c = self.client.conn(native_conn(conn)).map_err(failed)?;
        let ratchet = c.ratchet.as_ref();
        ratchet
            .map(|r| r.associated_data().to_vec())
            .ok_or_else(|| AgentFailure::Other("the connection has no ratchet yet".into()))
    }

    fn synchronize_ratchet(
        &mut self,
        store: &mut Store,
        conn: &ConnId,
        force: bool,
    ) -> Result<(), AgentFailure> {
        self.client
            .synchronize_ratchet(store, native_conn(conn), force)
            .map_err(failed)
    }

    fn relay_tester(&self) -> Option<Box<dyn RelayTester>> {
        #[cfg(feature = "native")]
        return self
            .relay_tests
            .then(|| Box::new(super::relays::SmpTester) as Box<dyn RelayTester>);
        #[cfg(not(feature = "native"))]
        None
    }

    fn set_disabled_relays(&mut self, disabled: &[String]) {
        let down: Vec<SmpServer> = disabled.iter().filter_map(|r| r.parse().ok()).collect();
        let (off, on): (Vec<_>, Vec<_>) = self
            .configured
            .iter()
            .cloned()
            .partition(|s| down.contains(s));
        // Queues go on the first server: the working ones lead, and every server stays listed
        // for its password and so its connection is kept.
        self.client.cfg.servers = on.into_iter().chain(off.iter().cloned()).collect();
        self.client.cfg.disabled = off;
    }

    fn set_routing(&mut self, mode: ProxyMode, fallback: ProxyFallback) {
        self.client.cfg.proxy_mode = mode;
        self.client.cfg.proxy_fallback = fallback;
    }

    fn drain_events(&mut self) -> Vec<AgentEvent> {
        self.client
            .drain_events()
            .into_iter()
            .filter_map(|e| event(e, &self.log))
            .collect()
    }
}

#[cfg(test)]
#[cfg(feature = "native")]
mod tests {
    use super::*;

    const A: &str = "smp://jZxOZYTgS4Q3Mp5r4wJW5ruxuQAPb8y5pa4a1DI2l6Y=@127.0.0.1:5223";
    const B: &str = "smp://jZxOZYTgS4Q3Mp5r4wJW5ruxuQAPb8y5pa4a1DI2l6Y=@127.0.0.2:5999";

    fn agent(relays: &[&str]) -> NativeAgent {
        let relays: Vec<String> = relays.iter().map(|r| (*r).to_owned()).collect();
        NativeAgent::new(&relays, Log::discard()).0
    }

    fn first(a: &NativeAgent) -> Option<String> {
        a.client.cfg.servers.first().map(|s| s.hosts[0].clone())
    }

    #[test]
    fn a_preset_disabled_by_its_address_goes_last() {
        let mut a = agent(&[]);
        let first = presets::default_addresses().next().unwrap();
        let before = a.client.cfg.servers.first().cloned();
        a.set_disabled_relays(&[first.to_owned()]);
        assert_ne!(a.client.cfg.servers.first().cloned(), before);
        assert_eq!(a.client.cfg.servers.last(), before.as_ref());
    }

    #[test]
    fn custom_relays_are_the_agents_servers_and_the_presets_only_when_none_is_named() {
        let a = agent(&[A, B]);
        assert_eq!(a.client.cfg.servers.len(), 2);
        assert_eq!(first(&a).as_deref(), Some("127.0.0.1"));
        assert_eq!(agent(&[]).client.cfg.servers, presets::defaults());
    }

    #[test]
    fn rejected_custom_relays_never_fall_back_to_the_presets() {
        let a = agent(&["smp://bad"]);
        assert!(a.client.cfg.servers.is_empty());
    }

    #[test]
    fn routing_settings_and_disabled_relays_reach_the_agents_config() {
        let mut a = agent(&[A, B]);
        assert_eq!(
            a.client.cfg.proxy_mode,
            ProxyMode::Never,
            "the agent's own default"
        );
        a.set_routing(ProxyMode::Always, ProxyFallback::Prohibit);
        let cfg = &a.client.cfg;
        assert_eq!(
            (cfg.proxy_mode, cfg.proxy_fallback),
            (ProxyMode::Always, ProxyFallback::Prohibit)
        );
        a.set_disabled_relays(&[A.to_owned()]);
        assert_eq!(a.client.cfg.disabled, vec![A.parse::<SmpServer>().unwrap()]);
        a.set_disabled_relays(&[]);
        assert!(a.client.cfg.disabled.is_empty());
    }

    #[test]
    fn disabled_relays_come_last_and_enabling_restores_the_order() {
        let mut a = agent(&[A, B]);
        a.set_disabled_relays(&[A.to_owned()]);
        assert_eq!(first(&a).as_deref(), Some("127.0.0.2"));
        assert_eq!(
            a.client.cfg.servers.len(),
            2,
            "still listed for its password"
        );
        a.set_disabled_relays(&[]);
        assert_eq!(first(&a).as_deref(), Some("127.0.0.1"));
    }
}
