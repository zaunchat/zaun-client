//! A real `zaun-host` and two `zaun-client`s over a local `smp-server`: create, invite, join,
//! post, roles and permissions, restart and kick.
//!
//! ```sh
//! export ZAUN_LIVE_SMP=smp://<fingerprint>@127.0.0.1:<port>   # a LOCAL relay only
//! cargo test -p zaun-client --test live -- --ignored --nocapture
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![allow(
    clippy::disallowed_methods,
    reason = "the step timings and log stamps read the real clock"
)]

use std::path::Path;
use std::time::Duration;

use zaun_client::protocol::bits::Permissions;
use zaun_client::protocol::crypto::SecretKey;
use zaun_client::protocol::model::ChannelKind;
use zaun_client::{Client, Community, Event};
use zaun_community_engine::CreationPolicy;
use zaun_host::{Host, HostConfig, Passphrase};

/// `ZAUN_LIVE_SMP`: one local relay, or several separated by commas (each on a loopback
/// address, `127.0.0.x`, so that relays on different hosts can be told apart).
fn local_smp() -> Option<String> {
    let smp = std::env::var("ZAUN_LIVE_SMP").ok()?;
    for relay in smp.split(',') {
        let host = relay.rsplit_once('@').map(|(_, h)| h).unwrap_or_default();
        assert!(
            host.starts_with("127."),
            "live tests only use a local relay, got {host}"
        );
    }
    Some(smp)
}

fn relays(smp: &str) -> Vec<String> {
    smp.split(',').map(str::to_owned).collect()
}

fn client(dir: &Path, name: &str, smp: &str) -> Client {
    let mut b = Client::builder(dir.join(name))
        .name(name)
        .key("zaun-client-live-test-only");
    for relay in relays(smp) {
        b = b.relay(&relay);
    }
    b.log(timed_log(name)).all_channels(true).start().unwrap()
}

/// With `ZAUN_LIVE_TIMING` and `LIVE_DIR` set, the SimpleX log of client `name` goes to
/// `$LIVE_DIR/<name>.<n>.log`, each line stamped with the ms since the epoch; else nowhere.
fn timed_log(name: &str) -> Box<dyn std::io::Write + Send> {
    struct Stamped(std::fs::File, bool);
    impl std::io::Write for Stamped {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            for line in buf.split_inclusive(|b| *b == b'\n') {
                if self.1 {
                    let ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis());
                    write!(self.0, "{ms} ")?;
                }
                self.0.write_all(line)?;
                self.1 = line.ends_with(b"\n");
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }
    let (Some(_), Some(dir)) = (
        std::env::var_os("ZAUN_LIVE_TIMING"),
        std::env::var_os("LIVE_DIR"),
    ) else {
        return Box::new(std::io::sink());
    };
    let mut n = 0;
    let path = loop {
        let p = Path::new(&dir).join(format!("{name}.{n}.log"));
        if !p.exists() {
            break p;
        }
        n += 1;
    };
    Box::new(Stamped(std::fs::File::create(path).unwrap(), true))
}

/// Waits up to `secs` for an event `pick` accepts, skipping others.
fn wait<T>(c: &Client, secs: u64, what: &str, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    let deadline = c.now_ms() + secs * 1000;
    while c.now_ms() < deadline {
        if let Some(found) = c.next_event(Duration::from_millis(200)).and_then(&mut pick) {
            return found;
        }
    }
    panic!("no {what} within {secs} s");
}

/// Step timings for the slow-relay runner: `ZAUN_LIVE_TIMING=1` prints each step's wall time.
struct Laps {
    on: bool,
    start: std::time::Instant,
    last: std::time::Instant,
}

impl Laps {
    fn new() -> Self {
        let now = std::time::Instant::now();
        Self {
            on: std::env::var_os("ZAUN_LIVE_TIMING").is_some(),
            start: now,
            last: now,
        }
    }

    fn lap(&mut self, what: &str) {
        let now = std::time::Instant::now();
        if self.on {
            let epoch = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            eprintln!(
                "TIMING {what:<28} {:>7} ms (total {:>7} ms) at {epoch}",
                (now - self.last).as_millis(),
                (now - self.start).as_millis()
            );
        }
        self.last = now;
    }
}

fn ready(c: &Client, community: &Community) {
    wait(c, 60, "Ready", |e| {
        matches!(e, Event::Ready(r) if r == *community).then_some(())
    });
}

#[test]
#[ignore = "needs a local smp-server: set ZAUN_LIVE_SMP"]
fn an_owner_and_a_member_use_a_community_through_a_real_host() {
    let Some(smp) = local_smp() else { return };
    let dir = tempfile::tempdir().unwrap();
    let host_key = SecretKey::generate().unwrap();
    let host_public = host_key.public_key();
    let passphrase = Passphrase::new("zaun-client-live-test-only".to_owned().into()).unwrap();
    let mut config = HostConfig::new(dir.path().join("host"), host_key, passphrase, relays(&smp));
    config.creation = CreationPolicy::Open;
    if std::env::var_os("ZAUN_LIVE_HOST_DEBUG").is_some() {
        config.log_level = zaun_host::log::Level::Debug;
    }
    let host = Host::start(config).unwrap();
    let mut t = Laps::new();

    // The owner creates the community; it comes back loaded.
    let owner = client(dir.path(), "owner", &smp);
    t.lap("owner start");
    let community = owner
        .create_community(host.address(), host_public.clone(), "Live", "Owner")
        .unwrap();
    t.lap("create_community");
    assert_eq!(community.name(), "Live");
    assert!(community.is_owner());
    let general = community.channels()[0].clone();

    // A member joins with an invitation.
    let link = community.create_invite(0, None).unwrap();
    t.lap("create_invite");
    let member = client(dir.path(), "member", &smp);
    t.lap("member start");
    let joined = member.join(&link, "Member").unwrap();
    t.lap("join");
    assert_eq!(joined, community);
    assert_eq!(
        joined.channel_by_name(&general.name()),
        Some(joined.channel(general.id()))
    );
    let me = joined.me().unwrap();

    // A post reaches the owner as an event, and a reply comes back.
    let sent = joined
        .channel(general.id())
        .send("hello from the member")
        .unwrap();
    t.lap("member send");
    let m = wait(&owner, 30, "the member's post", |e| match e {
        Event::MessageCreate(m) if m.id() == sent.id() => Some(m),
        _ => None,
    });
    assert_eq!(
        (m.author().id(), m.content()),
        (me.id(), "hello from the member")
    );
    t.lap("owner sees post");
    assert_eq!(m.author().display_name(), "Member");
    m.reply("welcome").unwrap();
    t.lap("owner reply");
    wait(&member, 30, "the owner's reply", |e| match e {
        Event::MessageCreate(r) if r.reply_to() == Some(m.id()) => Some(()),
        _ => None,
    });
    t.lap("member sees reply");
    let history = joined.channel(general.id()).messages(None, 10).unwrap();
    t.lap("history");
    assert!(history.iter().any(|h| h.content() == "welcome"));

    // A pending post is shown at once and confirmed by an event; two keep their order.
    let channel = joined.channel(general.id());
    let first = channel.send_pending("pending one").unwrap();
    let second = channel.send_pending("pending two").unwrap();
    t.lap("send_pending returns");
    assert_eq!(
        (first.content.as_str(), first.author),
        ("pending one", me.id())
    );
    let mut confirmed = Vec::new();
    while confirmed.len() < 2 {
        confirmed.push(wait(&member, 30, "a pending post's outcome", |e| match e {
            Event::MessageSent { pending, message } => Some((pending, message)),
            Event::MessageSendFailed { error, .. } => panic!("a pending post failed: {error}"),
            _ => None,
        }));
    }
    t.lap("pending posts confirmed");
    assert_eq!(confirmed[0].0, first.pending);
    assert_eq!(confirmed[1].0, second.pending);
    assert_eq!(confirmed[0].1.content(), "pending one");
    assert!(confirmed[0].1.sequence() < confirmed[1].1.sequence());
    wait(&owner, 30, "the second pending post", |e| match e {
        Event::MessageCreate(m) if m.id() == confirmed[1].1.id() => Some(()),
        _ => None,
    });

    // Roles: the cache's permission view follows the host's events.
    assert_eq!(community.fetch_members().unwrap().len(), 2);
    t.lap("fetch_members");
    let mods = community
        .create_role("mods", Permissions::KICK_MEMBERS)
        .unwrap();
    t.lap("create_role");
    assert!(!me.can(Permissions::KICK_MEMBERS, None));
    community.member(me.id()).add_role(&mods).unwrap();
    t.lap("add_role");
    wait(&member, 30, "the role update", |e| match e {
        Event::MemberUpdate(m) if m == me => me.can(Permissions::KICK_MEMBERS, None).then_some(()),
        _ => None,
    });
    t.lap("member sees role");
    assert_eq!(me.roles().iter().filter(|r| r.name() == "mods").count(), 1);
    let news = community
        .create_channel("news", ChannelKind::Announcement)
        .unwrap();
    t.lap("create_channel");
    assert_eq!(news.name(), "news");

    // The member restarts and reconnects from its saved state.
    member.close();
    drop((member, joined, me));
    t.lap("member close");
    let member = client(dir.path(), "member", &smp);
    t.lap("member restart");
    ready(&member, &community);
    t.lap("member ready after restart");
    assert_eq!(member.communities(), vec![member.community(community.id())]);
    let back = member.community(community.id());
    let me = back.me().unwrap();
    back.channel(general.id()).send("back again").unwrap();
    t.lap("send after restart");

    // A second community on the same host: both clients already know the host's address, and
    // each community still gets its own connection.
    let other = owner
        .create_community(host.address(), host_public, "Second", "Owner")
        .unwrap();
    t.lap("second create_community");
    let other_link = other.create_invite(0, None).unwrap();
    let other_joined = member.join(&other_link, "Member").unwrap();
    t.lap("second join");
    assert_eq!(other_joined, other);
    let other_general = other.channels()[0].clone();
    let sent = other_joined
        .channel(other_general.id())
        .send("hello in the second")
        .unwrap();
    wait(&owner, 30, "the second post", |e| match e {
        Event::MessageCreate(m) if m.id() == sent.id() => Some(()),
        _ => None,
    });
    t.lap("second post seen");

    // The owner kicks the member from the first, which the member forgets; the second stays.
    community.member(me.id()).kick(Some("test over")).unwrap();
    t.lap("kick");
    wait(&member, 30, "the removal", |e| {
        matches!(e, Event::CommunityDelete { community: c, .. } if c == back).then_some(())
    });
    t.lap("member sees removal");
    assert_eq!(member.communities(), vec![other_joined.clone()]);
    let still = other_joined
        .channel(other_general.id())
        .send("still here")
        .unwrap();
    wait(&owner, 30, "a post after the kick", |e| match e {
        Event::MessageCreate(m) if m.id() == still.id() => Some(()),
        _ => None,
    });
    owner.close();
    member.close();
    t.lap("clients close");
    host.stop();
}

fn local_xftp() -> Option<String> {
    let xftp = std::env::var("ZAUN_LIVE_XFTP").ok()?;
    let host = xftp.rsplit_once('@').map(|(_, h)| h).unwrap_or_default();
    assert!(
        host.starts_with("127.0.0.1:"),
        "live tests only use a local file server, got {host}"
    );
    Some(xftp)
}

fn files_client(dir: &Path, name: &str, smp: &str, xftp: &str) -> Client {
    Client::builder(dir.join(name))
        .name(name)
        .key("zaun-client-live-test-only")
        .relay(smp)
        .relay(xftp)
        .log(std::io::sink())
        .transfer_timeout(Duration::from_secs(120))
        .all_channels(true)
        .start()
        .unwrap()
}

#[test]
#[ignore = "needs a local smp-server and xftp-server: set ZAUN_LIVE_SMP and ZAUN_LIVE_XFTP"]
fn an_attachment_is_uploaded_posted_and_downloaded_through_a_real_host() {
    let (Some(smp), Some(xftp)) = (local_smp(), local_xftp()) else {
        return;
    };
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
    config.xftp_servers = vec![xftp.clone()];
    config.creation = CreationPolicy::Open;
    let host = Host::start(config).unwrap();

    let owner = files_client(dir.path(), "owner", &smp, &xftp);
    let community = owner
        .create_community(host.address(), host_public, "Files", "Owner")
        .unwrap();
    let general = community.channels()[0].clone();
    let link = community.create_invite(0, None).unwrap();
    let member = files_client(dir.path(), "member", &smp, &xftp);
    let theirs = member.join(&link, "Member").unwrap();
    // The welcome named the host's one file server; a client uploading elsewhere is
    // refused before anything is declared or sent.
    let offer = theirs.data().unwrap().attachments.unwrap();
    assert_eq!(offer.file_servers.len(), 1);
    let elsewhere = "xftp://LcJUMfVhwD8yxjAiSaDzzGF3-kLG4Uh0Fl_ZIjrRwjI=@127.0.0.1:1";
    let stranger = files_client(dir.path(), "stranger", &smp, elsewhere);
    let strangers = stranger
        .join(&community.create_invite(0, None).unwrap(), "Stranger")
        .unwrap();
    let tiny = dir.path().join("tiny.txt");
    std::fs::write(&tiny, b"hi").unwrap();
    let refused = strangers.channel(general.id()).send_files("hi", &[&tiny]);
    assert!(
        matches!(refused, Err(zaun_client::Error::Transfer(_))),
        "{refused:?}"
    );
    stranger.close();

    // 300 KiB of bytes that are not all alike, so a mixed-up chunk would show.
    let bytes: Vec<u8> = (0..300 * 1024u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let src = dir.path().join("photo.png");
    std::fs::write(&src, &bytes).unwrap();
    let started = owner.now_ms();
    let sent = general.send_files("a photo", &[&src]).unwrap();
    let upload_ms = owner.now_ms() - started;

    let m = wait(&member, 30, "the post with the photo", |e| match e {
        Event::MessageCreate(m) if m.id() == sent.id() => Some(m),
        _ => None,
    });
    let files = m.attachments();
    assert_eq!(files.len(), 1);
    let a = &files[0];
    assert_eq!((a.name(), a.content_type()), ("photo.png", "image/png"));
    assert_eq!(a.size(), bytes.len() as u64);

    let out = dir.path().join("downloads");
    let started = member.now_ms();
    let saved = a.download(&out).unwrap();
    let download_ms = member.now_ms() - started;
    assert_eq!(saved, out.join("photo.png"));
    assert_eq!(std::fs::read(&saved).unwrap(), bytes);
    eprintln!("300 KiB: upload and post {upload_ms} ms, download {download_ms} ms");
    // Relay-only by default: the host holds its description until the servers drop it.
    assert_eq!(a.availability(), zaun_client::Availability::Relay);
    assert!(a.expires_at().is_some() && !a.is_expired());

    // A kept post: the bytes go to the host, which keeps them for good.
    let kept = general
        .send(
            zaun_client::MessageOptions::new()
                .content("kept")
                .file_bytes("kept.txt", b"kept for good".to_vec())
                .keep_files(true),
        )
        .unwrap();
    let km = wait(&member, 30, "the kept post", |e| match e {
        Event::MessageCreate(m) if m.id() == kept.id() => Some(m),
        _ => None,
    });
    let k = &km.attachments()[0];
    assert_eq!(
        (k.availability(), k.expires_at()),
        (zaun_client::Availability::Stored, None)
    );
    let saved = k.download(dir.path().join("kept")).unwrap();
    assert_eq!(std::fs::read(saved).unwrap(), b"kept for good");

    // Keeping the relay-only photo later (the owner has KEEP_FILES): readers hear it stored.
    let mine = community.channel(general.id()).messages(None, 10).unwrap();
    let photo = mine.iter().find(|h| h.id() == sent.id()).unwrap();
    let keeping = photo.attachments()[0].keep().unwrap();
    assert_eq!(keeping.attachment_id, a.id());
    let stored = wait(&member, 60, "the kept photo", |e| match e {
        Event::AttachmentUpdate { attachment, .. } if attachment.attachment_id == a.id() => {
            Some(attachment)
        }
        _ => None,
    });
    assert_eq!(stored.availability, zaun_client::Availability::Stored);
    let mut shown = m.clone();
    assert!(shown.apply_attachment(&stored));
    assert_eq!(shown.attachments()[0].expires_at(), None);

    // History carries it too; deleting the message removes it at the host.
    let history = theirs.channel(general.id()).messages(None, 10).unwrap();
    let posted = history.iter().find(|h| h.id() == sent.id()).unwrap();
    assert_eq!(posted.attachments()[0].id(), a.id());
    sent.delete().unwrap();
    let gone = a.download(&out);
    assert!(
        matches!(&gone, Err(zaun_client::Error::Refused { code, .. }) if code == "NOT_FOUND"),
        "{gone:?}"
    );

    owner.close();
    member.close();
    drop(host);
}

#[test]
#[ignore = "needs a local smp-server and xftp-server: set ZAUN_LIVE_SMP and ZAUN_LIVE_XFTP"]
fn an_embed_with_pictures_is_posted_edited_and_read_back_through_a_real_host() {
    use zaun_client::{EditMessage, EmbedBuilder, MessageOptions, Picture};

    let (Some(smp), Some(xftp)) = (local_smp(), local_xftp()) else {
        return;
    };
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
    config.xftp_servers = vec![xftp.clone()];
    config.creation = CreationPolicy::Open;
    let host = Host::start(config).unwrap();

    let owner = files_client(dir.path(), "owner", &smp, &xftp);
    let community = owner
        .create_community(host.address(), host_public, "Embeds", "Owner")
        .unwrap();
    let general = community.channels()[0].clone();
    let member = files_client(dir.path(), "member", &smp, &xftp);
    let theirs = member
        .join(&community.create_invite(0, None).unwrap(), "Member")
        .unwrap();
    // The hello offered `embeds` and the host's welcome agreed.
    assert!(theirs.data().unwrap().supports("embeds"));

    // A member (with @everyone's EMBED_LINKS and ATTACH_FILES) posts an embed with no text:
    // its pictures go up as attachments, the map once though it is shown twice.
    let map: Vec<u8> = (0..20 * 1024u32).map(|i| (i % 251) as u8).collect();
    let map_path = dir.path().join("map.png");
    std::fs::write(&map_path, &map).unwrap();
    let embed = EmbedBuilder::new()
        .title("Weather")
        .url("https://example.com/weather")
        .description("Sunny all day")
        .color(0x3366ff)
        .timestamp(1_700_000_000_000)
        .author(
            "Forecast bot",
            None,
            Some(Picture::bytes("bot.webp", vec![7; 512])),
        )
        .field("High", "24", true)
        .field("Low", "13", true)
        .image(Picture::file(&map_path))
        .footer("zaun", Some(Picture::file(&map_path)));
    let sent = theirs
        .channel(general.id())
        .send(MessageOptions::new().embed(embed))
        .unwrap();
    assert_eq!(sent.content(), "");
    let image = sent.embeds()[0].image.unwrap();

    let m = wait(&owner, 60, "the post with the embed", |e| match e {
        Event::MessageCreate(m) if m.id() == sent.id() => Some(m),
        _ => None,
    });
    assert_eq!(m.content(), "");
    let [e] = m.embeds() else {
        panic!("one embed, got {:?}", m.embeds())
    };
    assert_eq!(e.title.as_deref(), Some("Weather"));
    assert_eq!(e.url.as_deref(), Some("https://example.com/weather"));
    assert_eq!(
        (e.color, e.timestamp),
        (Some(0x3366ff), Some(1_700_000_000_000))
    );
    assert_eq!(e.fields.len(), 2);
    assert_eq!(e.image, Some(image));
    assert_eq!(e.footer.as_ref().unwrap().icon, Some(image));
    assert_eq!(m.attachments().len(), 2, "the map and the bot's icon");
    let picture = m.attachment(image).unwrap();
    assert_eq!(
        (picture.name(), picture.content_type()),
        ("map.png", "image/png")
    );
    let icon = m
        .attachment(e.author.as_ref().unwrap().icon.unwrap())
        .unwrap();
    assert_eq!(icon.content_type(), "image/webp");
    let saved = picture.download(dir.path().join("downloads")).unwrap();
    assert_eq!(std::fs::read(saved).unwrap(), map);

    // History has the embeds too.
    let history = community.channel(general.id()).messages(None, 10).unwrap();
    let posted = history.iter().find(|h| h.id() == sent.id()).unwrap();
    assert_eq!(posted.embeds(), m.embeds());

    // The author edits the embeds (the pictures must be the message's own), then removes
    // them, keeping the text; each edit's event says what became of them.
    let mut mine = sent.clone();
    mine.edit(
        EditMessage::new()
            .content("see the map")
            .embed(EmbedBuilder::new().title("Updated").image(image)),
    )
    .unwrap();
    let (content, embeds) = wait(&owner, 30, "the embed edit", |e| match e {
        Event::MessageUpdate {
            message,
            content,
            embeds,
            ..
        } if message.id() == sent.id() => Some((content, embeds)),
        _ => None,
    });
    assert_eq!(content, "see the map");
    let embeds = embeds.unwrap();
    assert_eq!(embeds[0].title.as_deref(), Some("Updated"));
    assert_eq!(embeds[0].image, Some(image));
    let new_picture = mine.edit(
        EditMessage::new().embed(
            EmbedBuilder::new()
                .title("x")
                .image(Picture::file(&map_path)),
        ),
    );
    assert!(
        matches!(new_picture, Err(zaun_client::Error::Protocol(_))),
        "{new_picture:?}"
    );
    mine.edit(EditMessage::new().clear_embeds()).unwrap();
    let (content, embeds) = wait(&owner, 30, "the embeds' removal", |e| match e {
        Event::MessageUpdate {
            message,
            content,
            embeds,
            ..
        } if message.id() == sent.id() => Some((content, embeds)),
        _ => None,
    });
    assert_eq!(
        (content.as_str(), embeds),
        ("see the map", Some(Vec::new()))
    );
    assert!(mine.embeds().is_empty());

    owner.close();
    member.close();
    drop(host);
}
