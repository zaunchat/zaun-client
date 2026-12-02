//! Which relay a new queue or a proxy goes on (Agent/Client.hs `getNextServer`, `getNextServer_`, `usedOperatorsHosts`, `pickServer`, AGPL-3.0-only): at random among the enabled relays, first those of operators the relays already in use do not belong to, then those that share no host with them.
//!
//! A relay's operator is the preset operator its domain names (the apps' `ServerOperator` domains); other relays have none, as the apps' custom servers. Before the choice, two relays per operator are drawn ahead and opened (`open_drawn`), so a first queue does not wait for TCP, TLS and the SMP handshake; taking a drawn relay when the rule allows one, else another at random among those it allows, keeps every allowed relay equally likely.
use std::collections::HashMap;

use crate::crypto::random_array;
use crate::smp::SmpServer;

use super::{AgentClient, AgentConfig};
use crate::agent::error::{AgentError, Result};

/// The preset operators by domain.
const OPERATORS: [(&str, u8); 2] = [("simplex.im", 1), ("simplexonflux.com", 2)];

/// The operator of a relay: the preset operator one of its hosts belongs to.
pub(crate) fn operator(s: &SmpServer) -> Option<u8> {
    s.hosts.iter().find_map(|h| {
        OPERATORS
            .iter()
            .find(|(domain, _)| {
                h.strip_suffix(domain)
                    .is_some_and(|rest| rest.ends_with('.'))
            })
            .map(|(_, op)| *op)
    })
}

/// The relays to choose from: the enabled ones, or all of them when the user turned every one off.
pub(crate) fn pool(cfg: &AgentConfig) -> Vec<&SmpServer> {
    let enabled: Vec<&SmpServer> = cfg
        .servers
        .iter()
        .filter(|s| !cfg.disabled.contains(s))
        .collect();
    if enabled.is_empty() {
        cfg.servers.iter().collect()
    } else {
        enabled
    }
}

/// `getNextServer_`: the relays of `pool` the rule allows next to `used`, never empty while `pool` is not.
pub(crate) fn allowed<'a>(pool: &[&'a SmpServer], used: &[&SmpServer]) -> Vec<&'a SmpServer> {
    let shares_host = |s: &SmpServer| {
        s.hosts
            .iter()
            .any(|h| used.iter().any(|u| u.hosts.contains(h)))
    };
    // `usedOperatorsHosts`: the operators of the relays in `pool` that share a host with one in use.
    let used_ops: Vec<Option<u8>> = pool
        .iter()
        .filter(|s| shares_host(s))
        .map(|s| operator(s))
        .collect();
    let other_ops = filter_or_all(pool.to_vec(), |s| !used_ops.contains(&operator(s)));
    filter_or_all(other_ops, |s| !shares_host(s))
}

fn filter_or_all(all: Vec<&SmpServer>, keep: impl Fn(&SmpServer) -> bool) -> Vec<&SmpServer> {
    let kept: Vec<&SmpServer> = all.iter().copied().filter(|s| keep(s)).collect();
    if kept.is_empty() { all } else { kept }
}

/// `pickServer`: one at random.
pub(crate) fn pick<'a>(from: &[&'a SmpServer]) -> Option<&'a SmpServer> {
    let r = u64::from_le_bytes(random_array().ok()?);
    let n = u64::try_from(from.len()).ok()?;
    if n == 0 {
        return None;
    }
    from.get(usize::try_from(r % n).ok()?).copied()
}

/// Relays drawn ahead per operator: two, so that whichever relay a connection's other side is
/// on, one that shares no host with it is usually open already.
const DRAWN_PER_OPERATOR: usize = 2;

impl AgentClient {
    /// The relay a new receive queue goes on, given the relays the connection already uses (the
    /// other side's queue; none for a new address or invitation), as `getNextSMPServer`.
    pub(crate) fn queue_server(&mut self, used: &[&SmpServer]) -> Result<SmpServer> {
        let none = || AgentError::Prohibited("no SMP server configured");
        let pool = pool(&self.cfg);
        let allowed = allowed(&pool, used);
        let chosen = pick(&allowed).ok_or_else(none)?.clone();
        // Among the relays drawn ahead for the chosen one's operator, one the rule allows too.
        // The drawn ones are a random set, so this keeps every allowed relay equally likely.
        let op = operator(&chosen);
        let open: Vec<&SmpServer> = self
            .drawn
            .get(&op)
            .map(|d| d.iter().filter(|s| allowed.contains(s)).collect())
            .unwrap_or_default();
        let server = pick(&open).cloned().unwrap_or(chosen);
        if self.drawn.get(&op).is_some_and(|d| d.contains(&server)) {
            // A fresh set, so the next choice does not depend on this one.
            self.drawn.remove(&op);
            self.open_drawn();
        }
        Ok(server)
    }

    /// Draws relays ahead for each operator that has none and opens them, so the next queue made
    /// there does not wait for the connection.
    pub(crate) fn open_drawn(&mut self) {
        let pool = pool(&self.cfg);
        let mut groups: HashMap<Option<u8>, Vec<&SmpServer>> = HashMap::new();
        for s in &pool {
            groups.entry(operator(s)).or_default().push(s);
        }
        // A set with a relay no longer in the pool is drawn again.
        self.drawn
            .retain(|_, set| set.iter().all(|s| pool.contains(&s)));
        for (op, mut members) in groups {
            if self.drawn.contains_key(&op) {
                continue;
            }
            let mut set = Vec::new();
            while set.len() < DRAWN_PER_OPERATOR {
                let Some(s) = pick(&members).cloned() else {
                    break;
                };
                members.retain(|m| **m != s);
                set.push(s);
            }
            self.drawn.insert(op, set);
        }
        #[cfg(feature = "native")]
        for s in self.drawn.values().flatten().cloned().collect::<Vec<_>>() {
            let _ = self.servers.ensure(&s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srv(host: &str) -> SmpServer {
        format!("smp://AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=@{host}")
            .parse()
            .unwrap()
    }

    #[test]
    fn operators_come_from_the_preset_domains() {
        assert_eq!(operator(&srv("smp11.simplex.im")), Some(1));
        assert_eq!(operator(&srv("smp2.simplexonflux.com")), Some(2));
        assert_eq!(operator(&srv("relay.example.org")), None);
        assert_eq!(operator(&srv("notsimplex.im")), None);
    }

    #[test]
    fn another_operator_is_preferred_then_another_host() {
        let (a1, a2, b1, c) = (
            srv("smp1.simplex.im"),
            srv("smp2.simplex.im"),
            srv("smp1.simplexonflux.com"),
            srv("relay.example.org"),
        );
        let pool = [&a1, &a2, &b1, &c];
        // The other operators' relays, the operatorless one among them.
        assert_eq!(allowed(&pool, &[&a1]), vec![&b1, &c]);
        // A relay outside the pool names no operator: only its host is avoided.
        let outside = srv("elsewhere.net");
        assert_eq!(allowed(&pool, &[&outside]).len(), 4);
        // One relay: it, whatever is in use.
        assert_eq!(allowed(&[&a1], &[&a1]), vec![&a1]);
        // Same operator only: another host.
        assert_eq!(allowed(&[&a1, &a2], &[&a1]), vec![&a2]);
        // Nothing in use: all.
        assert_eq!(allowed(&pool, &[]).len(), 4);
    }
}
