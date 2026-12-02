//! Whether a command goes through a proxy, which one, and whether it may go directly after all (Agent/Client.hs `shouldUseProxy`, `directAllowed`, `getNextServer`).
use crate::agent::client::{AgentClient, AgentConfig};
use crate::smp::SmpServer;
use crate::types::{ProxyFallback, ProxyMode};

/// `ipAddressProtected`: only a SOCKS proxy or onion hosts hide the address, and this client
/// has neither.
const fn ip_address_protected(_: &SmpServer) -> bool {
    false
}

/// `chooseTransportHost` under the default host mode without SOCKS: the first public host, or
/// the first host when all are onion.
fn transport_host(s: &SmpServer) -> Option<&str> {
    let public = s.hosts.iter().find(|h| !h.ends_with(".onion"));
    public.or_else(|| s.hosts.first()).map(String::as_str)
}

impl AgentClient {
    pub(crate) fn should_proxy(&self, dest: &SmpServer) -> bool {
        match self.cfg.proxy_mode {
            ProxyMode::Always => true,
            ProxyMode::Unknown => !self.known(dest),
            ProxyMode::Unprotected => !ip_address_protected(dest) && !self.known(dest),
            ProxyMode::Never => false,
        }
    }

    /// May a command the proxy could not forward go to `dest` directly?
    pub(crate) fn direct_allowed(&self, dest: &SmpServer) -> bool {
        match self.cfg.proxy_fallback {
            ProxyFallback::Allow => true,
            ProxyFallback::AllowProtected => ip_address_protected(dest),
            ProxyFallback::Prohibit => false,
        }
    }

    /// `knownHosts`: the user's servers, which in the chat keep every preset, disabled ones too.
    fn known(&self, dest: &SmpServer) -> bool {
        let Some(host) = transport_host(dest) else {
            return false;
        };
        let mut ours = self.cfg.servers.iter().chain(&self.cfg.presets);
        ours.any(|s| s.hosts.iter().any(|h| h == host))
    }

    /// The proxy `dest` goes through: the one chosen before, or a new pick.
    pub(crate) fn proxy_for(&mut self, dest: &SmpServer) -> Option<SmpServer> {
        if let Some(p) = self.proxies.chosen.get(dest) {
            return Some(p.clone());
        }
        let p = pick(&self.cfg, dest)?;
        self.proxies.chosen.insert(dest.clone(), p.clone());
        Some(p)
    }
}

/// `getNextServer` over the enabled servers (all of them when none is), with `dest` in use: another
/// operator's relay when there is one, then one sharing no host with `dest`, at random (`choice.rs`).
fn pick(cfg: &AgentConfig, dest: &SmpServer) -> Option<SmpServer> {
    let pool = crate::agent::client::pool(cfg);
    crate::agent::client::pick(&crate::agent::client::allowed(&pool, &[dest])).cloned()
}
