//! Direct messages between people (ADR-0025) through a real `zaun-host` over a local
//! `smp-server`: a member asks the owner, the owner accepts, and the two become a SimpleX
//! contact that talks both ways while the community keeps working.
//!
//! ```sh
//! export ZAUN_LIVE_SMP=smp://<fingerprint>@127.0.0.1:<port>   # a LOCAL relay only
//! cargo test -p zaun-client --test live_dm -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::time::Duration;

use simplex_client::ChatRef;
use simplex_client::types::model::{MessageBody, Persona};
use zaun_client::protocol::crypto::SecretKey;
use zaun_client::{Client, ContactOrigin, Event};
use zaun_community_engine::CreationPolicy;
use zaun_host::{Host, HostConfig, Passphrase};

fn local_smp() -> Option<String> {
    let smp = std::env::var("ZAUN_LIVE_SMP").ok()?;
    assert!(smp.contains("@127."), "live tests only use a local relay");
    Some(smp)
}

fn client(dir: &Path, name: &str, smp: &str) -> Client {
    Client::builder(dir.join(name))
        .name(name)
        .key("zaun-client-live-test-only")
        .relay(smp)
        .all_channels(true)
        .start()
        .unwrap()
}

fn wait<T>(c: &Client, secs: u64, what: &str, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    let deadline = c.now_ms() + secs * 1000;
    while c.now_ms() < deadline {
        if let Some(found) = c.next_event(Duration::from_millis(200)).and_then(&mut pick) {
            return found;
        }
    }
    panic!("no {what} within {secs} s");
}

fn persona(name: &str) -> Persona {
    Persona {
        name: name.to_owned(),
        picture: None,
        label: None,
    }
}

#[test]
#[ignore = "needs a local smp-server: set ZAUN_LIVE_SMP"]
fn a_member_asks_the_owner_and_they_become_a_simplex_contact() {
    let Some(smp) = local_smp() else { return };
    let dir = tempfile::tempdir().unwrap();
    let host_key = SecretKey::generate().unwrap();
    let host_public = host_key.public_key();
    let passphrase = Passphrase::new("zaun-client-live-test-only".to_owned().into()).unwrap();
    let mut config = HostConfig::new(
        dir.path().join("host"),
        host_key,
        passphrase,
        vec![smp.clone()],
    );
    config.creation = CreationPolicy::Open;
    let host = Host::start(config).unwrap();

    let owner = client(dir.path(), "owner", &smp);
    let community = owner
        .create_community(host.address(), host_public, "Live DMs", "Ada")
        .unwrap();
    let link = community.create_invite(0, None).unwrap();
    let member = client(dir.path(), "member", &smp);
    let joined = member.join(&link, "Grace").unwrap();
    let c = joined.id();
    let owner_id = community.me().unwrap().id();
    let member_id = joined.me().unwrap().id();

    // The member asks; the owner hears the request, with the member's key.
    let sent = member
        .send_dm_request(c, owner_id, Some("hi from Grace".into()), persona("Grace"))
        .unwrap();
    assert_eq!(sent.to, owner_id);
    let request = wait(&owner, 30, "the request", |e| match e {
        Event::DmRequestAdd { request, .. } if request.from == member_id => Some(*request),
        _ => None,
    });
    assert_eq!(request.note.as_deref(), Some("hi from Grace"));
    let pending = owner.dm_requests(c).unwrap();
    assert_eq!(pending.incoming.len(), 1);

    // The owner accepts by a persona of its own; the member's client joins the answer.
    owner
        .accept_dm_request(c, &request, persona("Ada"))
        .unwrap();
    wait(&member, 30, "the acceptance", |e| match e {
        Event::DmRequestAccept { request: r, .. } if r == request.request_id => Some(()),
        Event::DmRequestFail { detail, .. } => panic!("the answer failed: {detail}"),
        _ => None,
    });
    let theirs = wait(&member, 60, "the contact", |e| match e {
        Event::ContactChange(f) if f.ready => Some(*f),
        _ => None,
    });
    assert_eq!(
        theirs.name, "Ada",
        "the owner's persona, not its community connection"
    );
    assert_eq!(
        theirs.label.as_deref().and_then(ContactOrigin::of_label),
        Some(ContactOrigin::Request {
            community: c,
            member: owner_id
        })
    );
    let mine = wait(&owner, 60, "the owner's contact", |e| match e {
        Event::ContactChange(f) if f.ready => Some(*f),
        _ => None,
    });
    assert_eq!(mine.name, "Grace");
    assert_eq!(member.contacts().len(), 1);

    // A message each way, as ordinary SimpleX chat messages.
    member
        .simplex()
        .send(ChatRef::Direct(theirs.id), "hello Ada")
        .unwrap();
    let got = wait(&owner, 30, "the member's message", |e| match e {
        Event::ContactMessage {
            message,
            update: false,
        } if !message.mine() => Some(*message),
        _ => None,
    });
    assert_eq!(got.body, MessageBody::Text("hello Ada".into()));
    owner
        .simplex()
        .send(ChatRef::Direct(mine.id), "hello Grace")
        .unwrap();
    wait(&member, 30, "the owner's message", |e| match e {
        Event::ContactMessage { message, .. }
            if !message.mine() && message.body == MessageBody::Text("hello Grace".into()) =>
        {
            Some(())
        }
        _ => None,
    });

    // The community still works on both: the contact was never taken for a host.
    let general = joined.channels()[0].clone();
    let post = general.send("still here").unwrap();
    wait(&owner, 30, "the member's post", |e| match e {
        Event::MessageCreate(m) if m.id() == post.id() => Some(()),
        _ => None,
    });
    // The request is gone from both lists.
    assert!(owner.dm_requests(c).unwrap().incoming.is_empty());
    assert!(member.dm_requests(c).unwrap().outgoing.is_empty());
}

#[test]
#[ignore = "needs a local smp-server: set ZAUN_LIVE_SMP"]
fn two_clients_connect_through_a_one_time_link_without_a_community() {
    let Some(smp) = local_smp() else { return };
    let dir = tempfile::tempdir().unwrap();
    let a = client(dir.path(), "a", &smp);
    let b = client(dir.path(), "b", &smp);
    let link = a.contact_link(persona("Ada")).unwrap();
    b.open_contact_link(&link, persona("Grace")).unwrap();
    let on_a = wait(&a, 60, "a's contact", |e| match e {
        Event::ContactChange(f) if f.ready => Some(*f),
        _ => None,
    });
    assert_eq!(on_a.name, "Grace");
    assert_eq!(
        on_a.label.as_deref().and_then(ContactOrigin::of_label),
        Some(ContactOrigin::Link)
    );
    let on_b = wait(&b, 60, "b's contact", |e| match e {
        Event::ContactChange(f) if f.ready => Some(*f),
        _ => None,
    });
    assert_eq!(on_b.name, "Ada");
}
