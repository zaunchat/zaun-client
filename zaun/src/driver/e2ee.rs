//! Encrypted channels (zaun-community specification §8.18): keeping this member's MLS groups in
//! step with the host. Key packages go up when the community is ready and when the host runs
//! low; a roster that asks for changes becomes a commit; welcomes become groups; commits on the
//! channel stream are applied in order; sealed messages are opened as they arrive.

use zaun_community_protocol::client::{ReceivedEvent, Response};
use zaun_community_protocol::command::e2ee::{
    Committed, GroupGet, KeyPackagesPublish, Roster, RosterGet,
};
use zaun_community_protocol::command::{Body, e2ee};
use zaun_community_protocol::error_code::ErrorCode;
use zaun_community_protocol::event::Event as Catalogue;
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId};
use zaun_community_protocol::keys::PublicKey;

use super::run::Driver;
use super::state::Waiter;
use crate::e2ee::{E2eeError, Groups};
use crate::event::Event;

/// The private row holding a community's MLS state.
const STATE: &str = "mls.state";
/// The private row holding the plaintext of opened messages.
const PLAIN: &str = "mls.plain";
/// Marks that the first key packages went up.
const PUBLISHED: &str = "mls.published";
/// One-time key packages sent at a time (the most one publish takes).
const BATCH: usize = 3;
/// A group member that is not the first in leaf order waits this long, plus a second per
/// place, before committing a change itself: usually the first member has committed by then.
const FALLBACK_MS: u64 = 3_000;

/// What an `e2ee.*` request of the driver waits for.
pub(crate) enum E2eeWait {
    Publish,
    Roster,
    Create(ChannelId),
    Commit(ChannelId),
    /// A welcome's tree, page by page.
    Tree {
        channel: ChannelId,
        epoch: u64,
        welcome: Vec<u8>,
        tree: Vec<u8>,
    },
}

impl Driver {
    /// Loads `community`'s MLS state into the share if it is not there yet; `false` when the
    /// member key or the member id is not known.
    fn e2ee_load(&self, community: CommunityId) -> bool {
        if self.e2ee.with(|s| s.groups.contains_key(&community)) {
            return true;
        }
        let Some(me) = self
            .cache
            .lock()
            .ok()
            .and_then(|c| c.get(&community).map(|c| c.me))
        else {
            return false;
        };
        let Ok(key) = self.store.load_key(&community, "member.key") else {
            return false;
        };
        let saved = self.store.get_private(&community, STATE);
        let plain = self
            .store
            .get_private(&community, PLAIN)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        self.e2ee.with(|s| {
            s.groups
                .insert(community, Groups::load(me, key, saved.as_deref()));
            s.plain.insert(community, plain);
        });
        true
    }

    /// Saves `community`'s MLS state (after every change: a lost key cannot be recovered).
    fn e2ee_save(&self, community: CommunityId) {
        let (state, plain) = self.e2ee.with(|s| {
            (
                s.groups.get(&community).and_then(Groups::to_bytes),
                s.plain
                    .get(&community)
                    .and_then(|p| serde_json::to_vec(p).ok()),
            )
        });
        if let Some(bytes) = state
            && let Err(e) = self.store.put_private(&community, STATE, &bytes)
        {
            self.emit(Event::Warning(format!("encrypted channels: {e}")));
        }
        if let Some(bytes) = plain {
            let _ = self.store.put_private(&community, PLAIN, &bytes);
        }
    }

    fn e2ee_send<B: Body>(
        &mut self,
        friend: i64,
        channel: Option<ChannelId>,
        body: &B,
        wait: E2eeWait,
    ) {
        let now = self.now();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let Some(community) = link.community else {
            return;
        };
        if let Ok(id) = link.session.send(body, Some(community), channel, now) {
            link.waiters.insert(id, Waiter::E2ee(wait));
        }
    }

    fn community_of(&self, friend: i64) -> Option<CommunityId> {
        self.links.get(&friend).and_then(|l| l.community)
    }

    fn encrypted_channels(&self, community: CommunityId) -> Vec<ChannelId> {
        self.cache
            .lock()
            .ok()
            .and_then(|c| {
                c.get(&community).map(|c| {
                    c.channels
                        .values()
                        .filter(|ch| ch.encrypted)
                        .map(|ch| ch.channel_id)
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    fn publish(&mut self, friend: i64, last_resort: bool) {
        let Some(community) = self.community_of(friend) else {
            return;
        };
        if !self.e2ee_load(community) {
            return;
        }
        let made = self.e2ee.with(|s| {
            s.groups
                .get(&community)
                .map(|g| g.key_packages(BATCH, last_resort))
        });
        match made {
            Some(Ok((key_packages, last_resort))) => {
                self.e2ee_save(community);
                let body = KeyPackagesPublish {
                    key_packages,
                    last_resort,
                };
                self.e2ee_send(friend, None, &body, E2eeWait::Publish);
            }
            Some(Err(e)) => self.emit(Event::Warning(format!("key packages: {e}"))),
            None => {}
        }
    }

    /// The community is loaded: key packages go up once, and each encrypted channel's roster
    /// is read (what changed while this member was away).
    pub(crate) fn e2ee_ready(&mut self, friend: i64) {
        let Some(community) = self.community_of(friend) else {
            return;
        };
        let channels = self.encrypted_channels(community);
        if channels.is_empty() && self.store.get_private(&community, PUBLISHED).is_some() {
            return;
        }
        if !self.e2ee_load(community) {
            return;
        }
        if self.store.get_private(&community, PUBLISHED).is_none() {
            self.publish(friend, true);
        }
        for ch in channels {
            self.e2ee_send(
                friend,
                Some(ch),
                &RosterGet { channel_id: None },
                E2eeWait::Roster,
            );
        }
    }

    /// Fetches the rosters whose fallback time came.
    pub(crate) fn e2ee_tick(&mut self, now: u64) {
        let due: Vec<_> = self
            .e2ee_due
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(k, _)| *k)
            .collect();
        for (community, ch) in due {
            self.e2ee_due.remove(&(community, ch));
            let Some(friend) = self
                .links
                .values()
                .find(|l| l.community == Some(community))
                .map(|l| l.friend)
            else {
                continue;
            };
            self.e2ee_send(
                friend,
                Some(ch),
                &RosterGet { channel_id: None },
                E2eeWait::Roster,
            );
        }
    }

    /// A roster (asked for, or `e2ee.roster_due`): create the group, commit what is due, or
    /// leave it to the first member in leaf order for a moment.
    fn e2ee_roster(&mut self, friend: i64, roster: &Roster, asked: bool) {
        let Some(community) = self.community_of(friend) else {
            return;
        };
        if !self.e2ee_load(community) {
            return;
        }
        let ch = roster.channel_id;
        if !roster.has_group {
            let made = self
                .e2ee
                .with(|s| s.groups.get(&community).map(|g| g.create(ch)));
            if let Some(Ok(body)) = made {
                self.e2ee_save(community);
                self.e2ee_send(friend, Some(ch), &body, E2eeWait::Create(ch));
            }
            return;
        }
        if roster.add.is_empty() && roster.remove.is_empty() {
            return;
        }
        let me = self.e2ee.with(|s| s.groups.get(&community).map(Groups::me));
        let Some(me) = me else { return };
        let place = roster.members.iter().position(|m| *m == me);
        let Some(place) = place else { return };
        if place > 0 && !asked {
            // Another member is likelier to commit first; look again later.
            let at = self.now() + FALLBACK_MS + 1_000 * u64::try_from(place).unwrap_or(60);
            self.e2ee_due.entry((community, ch)).or_insert(at);
            return;
        }
        let made = self
            .e2ee
            .with(|s| s.groups.get(&community).map(|g| g.commit(roster)));
        match made {
            Some(Ok(Some(body))) => {
                self.e2ee_save(community);
                self.e2ee_send(friend, Some(ch), &body, E2eeWait::Commit(ch));
            }
            Some(Err(e)) => self.emit(Event::Warning(format!("encrypted channel: {e}"))),
            _ => {}
        }
    }

    /// An answer to an `e2ee.*` request of the driver.
    pub(crate) fn e2ee_answer(&mut self, friend: i64, wait: E2eeWait, r: &Response) {
        let Some(community) = self.community_of(friend) else {
            return;
        };
        match wait {
            E2eeWait::Publish => {
                if r.result.is_ok() {
                    let _ = self.store.put_private(&community, PUBLISHED, b"1");
                }
            }
            E2eeWait::Roster => {
                if let Ok(roster) = r.decode::<RosterGet>() {
                    // A member that asked after its fallback wait commits now.
                    self.e2ee_roster(friend, &roster, true);
                }
            }
            E2eeWait::Create(ch) => {
                if r.result.is_err() {
                    // Another member created the group first: this one waits for a welcome.
                    self.e2ee.with(|s| {
                        if let Some(g) = s.groups.get(&community) {
                            g.forget(ch);
                        }
                    });
                    self.e2ee_save(community);
                }
            }
            E2eeWait::Commit(ch) => {
                match r.decode::<e2ee::Commit>() {
                    Ok(Committed { epoch, .. }) => self.e2ee.with(|s| {
                        if let Some(g) = s.groups.get(&community) {
                            g.committed(ch, epoch);
                        }
                    }),
                    Err(_) => self.e2ee.with(|s| {
                        if let Some(g) = s.groups.get(&community) {
                            g.refused(ch);
                        }
                    }),
                }
                self.e2ee_save(community);
            }
            E2eeWait::Tree {
                channel,
                epoch,
                welcome,
                mut tree,
            } => {
                let Ok(page) = r.decode::<GroupGet>() else {
                    return self.emit(Event::Warning(format!(
                        "encrypted channel {channel}: the group's tree was refused"
                    )));
                };
                tree.extend_from_slice(&page.tree.0);
                if tree.len() < usize::try_from(page.tree_len).unwrap_or(usize::MAX)
                    && !page.tree.0.is_empty()
                {
                    let body = GroupGet {
                        channel_id: None,
                        tree_offset: u32::try_from(tree.len()).unwrap_or(u32::MAX),
                        epoch: Some(epoch),
                    };
                    let wait = E2eeWait::Tree {
                        channel,
                        epoch,
                        welcome,
                        tree,
                    };
                    return self.e2ee_send(friend, Some(channel), &body, wait);
                }
                let joined = self.e2ee.with(|s| {
                    s.groups
                        .get(&community)
                        .map(|g| g.join(&welcome, &tree))
                });
                if let Some(Err(e)) = joined {
                    self.emit(Event::Warning(format!(
                        "encrypted channel {channel}: could not join: {e}"
                    )));
                }
                self.e2ee_save(community);
                // More may be due (more joiners than one commit takes).
                self.e2ee_send(
                    friend,
                    Some(channel),
                    &RosterGet { channel_id: None },
                    E2eeWait::Roster,
                );
            }
        }
    }

    /// A host event, before it reaches the cache and the application: `e2ee.*` events move
    /// the groups along, and a sealed message is opened in place (its `content` and `embeds`
    /// filled in; left empty when this member cannot open it).
    pub(crate) fn e2ee_inbound(&mut self, friend: i64, received: &mut ReceivedEvent) {
        let community = received.envelope.community_id;
        let channel = received.envelope.channel_id;
        match &mut received.event {
            Catalogue::E2eeRosterDue(roster) => {
                let roster = (**roster).clone();
                self.e2ee_roster(friend, &roster, false);
            }
            Catalogue::E2eeKeyPackagesLow(_) => self.publish(friend, false),
            Catalogue::E2eeWelcome(w) => {
                if !self.e2ee_load(community) {
                    return;
                }
                let body = GroupGet {
                    channel_id: None,
                    tree_offset: 0,
                    epoch: Some(w.epoch),
                };
                let wait = E2eeWait::Tree {
                    channel: w.channel_id,
                    epoch: w.epoch,
                    welcome: w.welcome.0.clone(),
                    tree: Vec::new(),
                };
                let ch = w.channel_id;
                self.e2ee_send(friend, Some(ch), &body, wait);
            }
            Catalogue::E2eeCommitted(c) => {
                let Some(ch) = channel else { return };
                if !self.e2ee_load(community) {
                    return;
                }
                let applied = self.e2ee.with(|s| {
                    s.groups
                        .get(&community)
                        .map(|g| g.apply(ch, c.epoch, c.committer, &c.commit.0))
                });
                self.e2ee_save(community);
                match applied {
                    Some(Ok(applied)) => self.check_keys(community, &applied.added),
                    // Not a member of this group (yet): nothing to apply.
                    Some(Err(E2eeError::NoGroup)) | None => {}
                    Some(Err(e)) => {
                        self.emit(Event::Warning(format!("encrypted channel {ch}: {e}")));
                    }
                }
            }
            Catalogue::MessageCreated(m) => {
                if let (Some(sealed), Some(ch)) = (&m.sealed, channel)
                    && let Some((content, embeds)) =
                        self.e2ee_open(community, ch, m.message_id, m.author_id, &sealed.0)
                {
                    m.content = content;
                    m.embeds = embeds;
                }
            }
            Catalogue::MessageUpdated(m) => {
                if let (Some(sealed), Some(ch)) = (m.sealed.clone(), channel) {
                    let author = received.envelope.actor_id;
                    if let Some(author) = author
                        && let Some((content, embeds)) =
                            self.e2ee_open(community, ch, m.message_id, author, &sealed.0)
                    {
                        m.content = content;
                        m.embeds = Some(embeds);
                    }
                }
            }
            _ => {}
        }
    }

    /// Opens a sealed message and keeps its plaintext; `None` when it does not open here
    /// (sent before this member was added) or names another author than the host says.
    fn e2ee_open(
        &mut self,
        community: CommunityId,
        ch: ChannelId,
        message: zaun_community_protocol::ids::MessageId,
        author: MemberId,
        sealed: &[u8],
    ) -> Option<(String, Vec<zaun_community_protocol::command::object::Embed>)> {
        if !self.e2ee_load(community) {
            return None;
        }
        let opened = self.e2ee.with(|s| {
            let g = s.groups.get(&community)?;
            match g.open(ch, sealed) {
                Ok((sender, body)) if sender == author => {
                    let out = (body.content.clone(), body.embeds.clone());
                    s.plain.entry(community).or_default().keep(message, body);
                    Some(Ok(out))
                }
                Ok(_) => Some(Err("the sealed author is not the message's author".to_owned())),
                // Its key was used already: what this member read before.
                Err(_) => s
                    .plain
                    .get(&community)
                    .and_then(|p| p.get(&message))
                    .map(|b| Ok((b.content.clone(), b.embeds.clone()))),
            }
        });
        self.e2ee_save(community);
        match opened {
            Some(Ok(out)) => Some(out),
            Some(Err(why)) => {
                self.emit(Event::Warning(format!("encrypted channel {ch}: {why}")));
                None
            }
            None => None,
        }
    }

    /// A member added to a group with another key than the one pinned for it is reported:
    /// the host may have given someone else that member's place.
    fn check_keys(&self, community: CommunityId, added: &[(MemberId, Vec<u8>)]) {
        let Ok(book) = self.pins.lock() else { return };
        let Some(pins) = book.get(&community) else {
            return;
        };
        for (member, key) in added {
            let Ok(key) = PublicKey::from_bytes(key) else {
                continue;
            };
            let hash = crate::pins::key_hash(&key);
            if crate::pins::seen(pins, member, &hash) == crate::pins::Seen::Changed {
                self.emit(Event::Warning(format!(
                    "member {member} was given an encrypted channel's keys with a key that is \
                     not the one pinned for it (fingerprint {})",
                    crate::pins::fingerprint(&hash)
                )));
            }
        }
    }

    /// Whether `code` asks for a post to be sealed again (another epoch, or a removal first).
    pub(crate) const fn reseal(code: ErrorCode) -> bool {
        matches!(code, ErrorCode::EpochStale | ErrorCode::CommitRequired)
    }
}

impl Driver {
    /// Seals outbox item `i` for its encrypted channel's current epoch if it is not sealed for
    /// it yet. `false` holds the item: the member has no group for the channel yet (it was just
    /// created, or the welcome is on its way). Items of other channels pass.
    pub(crate) fn outbox_seal(&mut self, i: usize) -> bool {
        let Some(item) = self.outbox.items.get(i) else {
            return false;
        };
        let (community, ch) = (item.entry.community, item.entry.channel);
        let encrypted = self
            .cache
            .lock()
            .ok()
            .and_then(|c| {
                c.get(&community)
                    .and_then(|c| c.channels.get(&ch).map(|ch| ch.encrypted))
            })
            .unwrap_or(false);
        if !encrypted {
            return true;
        }
        if !self.e2ee_load(community) {
            return false;
        }
        let Some(epoch) = self
            .e2ee
            .with(|s| s.groups.get(&community).and_then(|g| g.epoch(ch)))
        else {
            return false;
        };
        if item.sealed_epoch == Some(epoch) {
            return true;
        }
        let body = zaun_community_protocol::crypto::mls::SealedBody {
            v: zaun_community_protocol::crypto::mls::SEALED_BODY_V1,
            content: item.entry.content.clone(),
            embeds: item.embeds.clone(),
            files: Vec::new(),
        };
        let sealed = self
            .e2ee
            .with(|s| s.groups.get(&community).map(|g| g.seal(ch, &body)));
        let Some(Ok(sealed)) = sealed else {
            return false;
        };
        self.e2ee_save(community);
        let item = &self.outbox.items[i];
        let send = zaun_community_protocol::command::message::Send {
            content: String::new(),
            embeds: Vec::new(),
            reply_to: item.entry.reply_to,
            mentions: Some(item.entry.mentions.clone()),
            attachments: Vec::new(),
            sticker_ids: item.entry.stickers.clone(),
            components: Vec::new(),
            flags: None,
            sealed: Some(sealed),
        };
        let Ok(prepared) =
            zaun_community_protocol::client::Prepared::new(&send, Some(community), Some(ch))
        else {
            return false;
        };
        let item = &mut self.outbox.items[i];
        item.text = prepared.text.to_string();
        item.sealed_epoch = Some(epoch);
        self.outbox_save(community);
        true
    }
}
