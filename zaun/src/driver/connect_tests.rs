//! Every session keeps itself alive (§10.5: an ack after 4 min of silence, a resume after more
//! than 5) and frames with the SimpleX budget the host uses.

use zaun_community_protocol::client::{DEFAULT_TEXT_BUDGET, ExpectedHost};
use zaun_community_protocol::ids::HostId;

use super::connect::session_config;

#[test]
fn every_session_keeps_alive_with_the_hosts_budget() {
    let c = session_config(ExpectedHost::Id(HostId::from_bytes([7; 32])), |_| {});
    assert!(
        c.keep_alive,
        "the driver polls timeouts and never sends acks itself"
    );
    assert_eq!(c.text_budget, DEFAULT_TEXT_BUDGET);
}
