//! What reaches the log sink names no connection, message or relay host: a host may pass every line on to a log others read.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use super::T;
use crate::agent::AgentError;
use crate::agent::client::{self, AgentEvent as Native};
use crate::engine::agent_map::{event, failure};
use crate::engine::agent_port::AgentEvent;
use crate::engine::log::Log;
use crate::net::NetError;
use crate::smp::{ErrorType, ProxyClientError, SmpError};

/// A sink whose lines the test reads back.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Capture {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

const HOST: &str = "relay.secret.example";

/// A relay that refused the connection, as the network layer reports it.
fn unreachable_relay() -> AgentError {
    let e = NetError::Connect {
        host: HOST.into(),
        port: 5223,
        source: io::ErrorKind::ConnectionRefused.into(),
    };
    AgentError::Smp(SmpError::Io(e.to_string()))
}

fn through_proxy() -> AgentError {
    AgentError::Smp(SmpError::Proxy {
        proxy: format!("smp://a2V5@proxy.{HOST}"),
        relay: format!("smp://a2V5@{HOST}:5223"),
        err: ProxyClientError::Protocol(ErrorType::Auth),
    })
}

fn assert_private(text: &str) {
    for secret in [HOST, "5223", "4242", "5151"] {
        assert!(!text.contains(secret), "{secret} in the log: {text}");
    }
}

#[test]
fn the_agents_warnings_name_no_connection_message_or_relay() {
    let sink = Capture::default();
    let log = Log::new(sink.clone());
    let conn = client::ConnId(4242);
    let mwarn = Native::Mwarn {
        conn,
        msg_id: client::AgentMsgId(5151),
        err: through_proxy(),
    };
    let ends = [true, false].map(|resubscribing| Native::End {
        conn,
        resubscribing,
    });
    for e in [mwarn, Native::Qcont { conn }].into_iter().chain(ends) {
        assert!(event(e, &log).is_none());
    }
    let text = sink.text();
    assert_eq!(text.lines().count(), 4, "{text}");
    assert!(
        text.contains("through a proxy: PROTOCOL AUTH"),
        "the kind stays: {text}"
    );
    assert_private(&text);
}

#[test]
fn a_relay_error_and_a_ratchet_sync_reach_the_log_without_ids_or_hosts() {
    let mut t = T::started();
    let (_, conn) = t.friend("bob");
    let sink = Capture::default();
    t.e.log = Log::new(sink.clone());
    t.agent(AgentEvent::Merr {
        conn,
        msg_id: 5151,
        err: failure(&unreachable_relay()),
    });
    t.agent(AgentEvent::RatchetSync {
        conn,
        state: crate::agent::resync::SyncState::Started,
    });
    let text = sink.text();
    assert!(
        text.contains("not delivered: smp: io: cannot connect to the server"),
        "the kind stays: {text}"
    );
    assert!(text.contains("ratchet sync"), "{text}");
    assert!(!text.contains(&format!(" {} ", conn.0)), "{text}");
    assert_private(&text);
}
