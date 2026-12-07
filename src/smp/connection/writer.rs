//! The writer thread of one session: sends queued commands in batches, expires waiting ones, pings, and ends the session on silence.
use std::sync::atomic::Ordering;
use std::time::Duration;

use crossbeam_channel::{Receiver, select};

use crate::crypto::{PublicKey, random_vec};
use crate::smp::auth::Authorizer;
use crate::smp::auth_secrets::AuthSecrets;
use crate::smp::block::{SndBlocks, max_payload};
use crate::smp::commands::Command;
use crate::smp::error::SmpError;
use crate::smp::transmission::{encode_transmission, pack};
use crate::smp::transport::Writer;

use super::queue::{Ctl, Outgoing, Reply};
use super::shared::{Shared, lock};
use crate::smp::flow::Entry;
use crate::smp::flow::Request;
use crate::smp::flow::{Liveness, Verdict};

/// Commands taken from the queue for one round of batching.
const DRAIN: usize = 64;

pub struct Out {
    pub writer: Box<dyn Writer>,
    pub snd: SndBlocks,
    pub version: u16,
    pub session_id: Vec<u8>,
    pub server_key: PublicKey,
    pub auth: AuthSecrets,
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Runs until the session must end and returns why.
pub fn run(
    sh: &Shared,
    cmd_rx: &Receiver<Outgoing>,
    ctl_rx: &Receiver<Ctl>,
    epoch: u64,
    out: &mut Out,
) -> SmpError {
    let ping_every = ms(sh.cfg.ping_interval);
    let start = sh.clock.now_ms();
    let mut live = Liveness::new(sh.cfg.max_timeouts, ms(sh.cfg.late_after), start);
    let mut next_ping = start + ping_every;
    loop {
        if sh.is_closed() {
            return SmpError::Closed;
        }
        let now = sh.clock.now_ms();
        live.observe_rx(sh.last_rx.load(Ordering::Acquire));
        let mut probe = false;
        let expired = lock(&sh.pending).expire(now);
        for e in expired {
            sh.answer(&e.reply, Err(SmpError::Timeout));
            match live.on_timeout(e.sent_at, e.deadline, now) {
                Verdict::Dead => return SmpError::Unresponsive,
                Verdict::Probe => probe = true,
                Verdict::Alive => {}
            }
        }
        let ping_due = ping_every > 0 && now >= next_ping;
        if (ping_due || probe)
            && !lock(&sh.pending).has_ping()
            && let Err(e) = send(sh, out, vec![ping()])
        {
            return e;
        }
        if ping_due {
            next_ping = now + ping_every;
        }
        let next = [
            lock(&sh.pending).next_deadline(),
            (ping_every > 0).then_some(next_ping),
        ]
        .into_iter()
        .flatten()
        .min();
        let wait = next.map_or(Duration::from_secs(3600), |t| {
            Duration::from_millis(t.saturating_sub(now).max(1))
        });
        select! {
            recv(cmd_rx) -> first => {
                let Ok(first) = first else { return SmpError::Closed };
                let mut batch: Vec<Prepared> = first.all().map(to_prepared).collect();
                batch.extend(cmd_rx.try_iter().take(DRAIN - 1).flat_map(Outgoing::all).map(to_prepared));
                for part in apart(batch) {
                    if let Err(e) = send(sh, out, part) {
                        return e;
                    }
                }
            }
            recv(ctl_rx) -> c => match c {
                Ok(Ctl::ReaderDone { epoch: g, err }) if g == epoch => return err,
                Ok(Ctl::ReaderDone { .. }) => {}
                Ok(Ctl::Wake) => return SmpError::NotConnected,
                Ok(Ctl::Close) | Err(_) => return SmpError::Closed,
            },
            default(wait) => {}
        }
    }
}

/// Splits `batch`, in order, so that no part names the same queue twice. A server runs the
/// commands of one block last-first and checks them all before running any (`Server.hs`
/// `client`, `foldrM`), so two commands on one queue, such as an ACK and a DEL, keep their order
/// only in separate blocks. Commands without a queue (NEW, PING, PRXY) never conflict.
fn apart(batch: Vec<Prepared>) -> Vec<Vec<Prepared>> {
    let ids: Vec<&[u8]> = batch
        .iter()
        .map(|p| p.request.entity_id.as_slice())
        .collect();
    let starts = part_starts(&ids);
    let mut parts: Vec<Vec<Prepared>> = Vec::with_capacity(starts.len());
    for (i, p) in batch.into_iter().enumerate() {
        match parts.last_mut() {
            Some(part) if !starts.contains(&i) => part.push(p),
            _ => parts.push(vec![p]),
        }
    }
    parts
}

/// Where each part of `apart` starts: at 0, and at every entity already named in the current part.
fn part_starts(ids: &[&[u8]]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut seen: Vec<&[u8]> = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        if i == 0 || (!id.is_empty() && seen.contains(id)) {
            starts.push(i);
            seen.clear();
        }
        if !id.is_empty() {
            seen.push(id);
        }
    }
    starts
}

struct Prepared {
    request: Request,
    reply: Reply,
    is_ping: bool,
}

fn to_prepared((request, reply): (Request, Reply)) -> Prepared {
    Prepared {
        request,
        reply,
        is_ping: false,
    }
}

fn ping() -> Prepared {
    let (reply, _rx) = crossbeam_channel::bounded(1); // nobody waits for a keepalive answer; only its arrival counts
    Prepared {
        request: Request::new(Command::Ping, Vec::new(), None),
        reply: Reply::Channel(reply),
        is_ping: true,
    }
}

/// Authorises, registers and writes `batch`; per-command failures go to that command's caller, a write failure ends the session.
fn send(sh: &Shared, out: &mut Out, batch: Vec<Prepared>) -> Result<(), SmpError> {
    let (mut ts, mut corrs) = (Vec::new(), Vec::new());
    for p in batch {
        match prepare(sh, out, &p) {
            Ok((corr, t)) => {
                corrs.push(corr);
                ts.push(t);
            }
            Err(e) => sh.answer(&p.reply, Err(e)),
        }
    }
    let (payloads, too_large) = pack(&ts, max_payload(out.snd.encrypted()));
    for i in too_large {
        let entry = corrs.get(i).and_then(|c| lock(&sh.pending).take(c));
        if let Some(e) = entry {
            sh.answer(&e.reply, Err(SmpError::LargeMsg));
        }
    }
    payloads
        .iter()
        .try_for_each(|p| out.snd.write(&mut *out.writer, p))
}

fn prepare(sh: &Shared, out: &mut Out, p: &Prepared) -> Result<(Vec<u8>, Vec<u8>), SmpError> {
    let r = &p.request;
    let corr = match &r.corr_id {
        Some(c) => c.clone(),
        None => random_vec(24)?,
    };
    let command = r.command.encode(out.version)?;
    let auth = Authorizer {
        session_id: &out.session_id,
        server_key: &out.server_key,
    };
    let authenticator = auth.authenticate_with(
        Some(&mut out.auth),
        r.auth_key.as_ref(),
        &corr,
        &r.entity_id,
        &command,
    )?;
    let t = encode_transmission(out.version, &authenticator, &corr, &r.entity_id, &command)?;
    let now = sh.clock.now_ms();
    let entry = Entry {
        reply: p.reply.clone(),
        entity_id: r.entity_id.clone(),
        sent_at: now,
        deadline: now + ms(r.timeout.unwrap_or(sh.cfg.command_timeout)),
        is_ping: p.is_ping,
    };
    lock(&sh.pending).insert(corr.clone(), entry)?;
    Ok((corr, t))
}
