# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project aims to follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

The root crate is simplex-client 0.7.0 plus the changes below: see [0.7.0] for the rest.

### simplex-client (unreleased: the root crate, since 0.7.0)

#### Added

- **`RelayTimings`, for a slow or unreliable link (2G)**: a relay command's timeout (15 s),
  the connect timeout (20 s), the keepalive interval (30 s), the silent timeouts in a row
  before a connection is given up (2) and the longest reconnect back-off (180 s), each
  optional over its default. `ClientBuilder::relay_timings`; `NativeAgent::new_timed` and
  `with_client_timed`. In WebAssembly through the start options `relayCommandTimeout`,
  `relayConnectTimeout`, `relayPingInterval`, `relayReconnectMax` (milliseconds) and
  `relayMaxTimeouts`; before, a browser's connections always took the defaults.
- **Tunnel worker**: `HELLO_TIMEOUT_SECONDS` is 30 by default (was 10), so a ClientHello over
  a slow, lossy link isn't cut off.
- **Personas** (`Persona { name, picture, label }`): `Request::CreateInviteAs`,
  `ConnectNewAs { link, persona }` and `AcceptAs { request, persona }` (`Client::create_invite_as`,
  `connect_new_as`, `accept_as`; JS `createInviteAs`, `connectNewAs`, `acceptAs`). The friend
  made that way knows the user only by that name and picture, as an incognito friend knows a
  random name: the user's own profile, line, address and preferences never reach them. The
  official CLI 7.1.4 shows exactly the persona (`live_persona`). `label` is the application's
  own tag for that friend, kept on it (`Friend::label`) and never sent.
- WebAssembly layers hear `Heard::Request`, `Heard::Invite` and `Heard::Address`.

- **`Client::reconnect()` (`Request::Reconnect`)**: the network changed, so every relay
  connection is dropped and dialled again now, and a back-off (which grows to 180 s) ends at
  once; queues are subscribed again as after any reconnect (upstream `reconnectAllServers`).
  In WebAssembly through `request({ t: "reconnect" })`.

- **`Request::ReleaseUpload { name }`** forgets an upload made with `UploadFile` without
  taking it off the file servers. A ready one is told as `Event::Upload` with the new
  `UploadState::Released { sender, expires }`: `sender` is a `SenderDescription`, the
  upload's sender file description, whose keys add recipients and delete the file, so
  whoever holds it now owns the upload. `Client::release_upload`.
- **`Request::AdoptUpload { name, sender, file_name, size, expires }`** takes over a file
  another client put up, from its sender description: `SendUploaded` then sends it (adding
  recipients on the servers) and `DeleteUpload` deletes it, as for an upload made here.
  Every server it names must be one of the client's own. `Client::adopt_upload`.
- **`SenderDescription`** is never printed (`Debug` shows no keys) and is wiped when
  dropped; `expose()` gives its YAML.
- **A stopped client's uploads**: `ClientBuilder::stored_uploads` lists the uploads a store
  holds and `ClientBuilder::release_stored_uploads` forgets some of them as `ReleaseUpload`
  would, both straight from the store under the folder's lock, without starting the client
  (no network, no events); for a host that purges a community while it is stopped.
  `ClientBuilder::start_in_memory_with_file_servers` (feature `testing`) lists XFTP relays
  beside the in-memory SMP server, for tests of the requests that touch only the store.
- **WebAssembly: `Heard::Upload { name, state }`** tells a layer (zaun-client's) what became
  of an upload. A released upload's keys never reach JS: its raw event is not handed to
  JS handlers.
- **`Event::UploadProgress { name, sent, total }`** tells how far an upload made with
  `UploadFile` got: `sent` of its `total` encrypted bytes (the file, its header and the
  padding to whole chunks). It comes first with `sent: 0` before any byte, then each time 1%
  more went out, and `sent == total` once, when the last chunk is on the servers, just
  before `Event::Upload` (`Ready`). A chunk counts as its bytes are handed to the HTTP/2
  stream, as far as flow control lets them (in WebAssembly also at most 768 KiB the server
  has not acknowledged), so a single-chunk file moves too. WebAssembly:
  `Heard::UploadProgress`, and a `raw` event. Such progress used to be looked up as a
  message's file, not found, and dropped.
- **`Request::UploadPlanned { name, path, plan }`** (`Client::upload_file_planned`) is
  `UploadFile` with its chunks cut by a `ChunkPlan`. `ChunkPlan::Streaming`, for audio and
  video read while they download: a reader has no byte of a chunk before the whole chunk
  arrived and its digest checked, and the apps' plan (`Default`) puts a 3–4 MB file in one
  4 MiB chunk. Streaming cuts 256 KiB first, then 1 MiB chunks to 8 MiB into the file, then
  4 MiB ones, and a tail of at most 1 MiB in the fewest chunks that hold it exactly (where a
  player looks for an MP4's index). Its total is the payload rounded up to 64 KiB, never more
  than the apps' plan, so a host's `AdoptUpload` size check takes it. Encrypted bytes, old →
  new: 200 KB `[256K]` → `[256K]`; 1 MB `[1M]` → `[256K ×4]`; 3.5 MB `[4M]` →
  `[256K, 1M ×3, 64K ×2]`; 10 MB `[4M ×2, 1M ×2]` → `[256K, 1M ×9, 256K, 64K]`; 100 MB
  `[4M ×24]` → `[256K, 1M ×8, 4M ×21, 1M ×3, 64K ×2]`. A 1 GiB file's description
  grows from 257 to 269 chunks, about 7%. `UploadFile`, `SendFile` and `MemUpload::new` keep
  the apps' plan; `MemUpload::planned` and `UploadParams::plan` choose.

#### Changed

- **Several messages of one connection in flight** (`delivery/worker.rs`): a message queued
  behind another goes before the relay answers that one, up to 8 per connection (and 256
  behind another, all connections together), on a direct route to an active connection that is
  not between queues and has no retry pending. simplexmq sends one and waits for its answer,
  so a message right behind another waited a relay round trip on the sender's side however
  near the recipient was: a post right after a typing signal from a phone or a browser tab,
  whose way to the relay is long, waited for the typing signal's answer. The relay takes one
  client's commands in order on one connection, so a message goes behind others only on the
  connection they took (not while the server's SEND connection comes up or goes down), and the
  queue still gets them in order; a failure sends the failed message and those behind it
  again, in order, after one wait, not one per refusal (the recipient drops a copy it already
  has). Through a proxy, which forwards each command on its
  own, a connection still sends one at a time.
- **A friend's application data takes fewer messages** (`SendDataBatch`): a run of items
  that does not fit one message plain now goes as one compressed `X` body when that fits
  (up to 64 KiB of JSON per message, simplex-chat's `compressedBatchMsgBody_`), and plain as
  before when it does not compress. Each message costs a relay round trip to send and one
  to take, so a large frame in parts or a burst of frames arrives sooner: a zaun-host's
  50-message history page (two 13 KB parts) went from two messages to one, and from 196 to
  109 ms over a 50 ms relay round trip. Small batches are unchanged.
- **Relay connections acknowledge at once** (`TCP_QUICKACK` on Linux and Android, asked for
  again after every block read and written). A relay writes each answer without
  `TCP_NODELAY`, so a delayed ACK here held its next small answer (a message delivered
  right after an `OK`) for up to 40 ms.
- **`Client::reconnect()` works in WebAssembly too**: every tunnelled relay is dropped and
  dialled again now, and its back-off starts over.
- **Reconnect waits are spread** at random over the upper half of their back-off, so the
  clients of a relay that comes back do not all dial it in the same moment.
- **A file's progress reaches 100% only once its last chunk is on the servers**, not when
  its last byte went out; a message's file still moves in steps of 5%.
- **Files move faster without threads (WebAssembly in browsers, Node.js and Bun).** The
  transfer runner moved one chunk at a time, and as each chunk sits on a random server, it
  dialled a fresh connection (tunnel, TLS, XFTP handshake) for almost every chunk; one
  connection gets what one TCP flow gets, far below the link. Now an upload, a download or a
  stream has up to three chunks out at once (`CHUNKS_AT_ONCE`), each on its own connection; a
  download asks first for chunks on servers it is connected to, and a stream fetches chunk 0
  alone first. Connections are kept 30 s after their command and reused by the next chunk or
  file on that server: at most four besides each transfer's first, and through a tunnel at
  most 20 new ones a minute (the tunnel refuses past 30 a minute, with a 30 s wait). The
  tunnel's 8 connections are per address, shared with other tabs and devices behind it: when
  it refuses one for that, the command waits for one of its transfer's own connections, with
  no failed try and no wait, and the runner keeps to what the tunnel took for a minute.
  Measured through the public tunnel: a 25 MB download from 17–20 s to about 11 s, a 5 MB one
  from 6.5–7.5 s to about 3 s, a 25 MB upload from 44–52 s to 27 s.
  `MemDownload` and `MemUpload` gain `next_call`, `answer(chunk, …)`, `complete` and
  `finish` beside the one-at-a-time `next_step`/`on_answer`; `MemStream::next_call` returns
  the chunk's index with the call, and `on_answer` takes it.

#### Fixed

- **A connection whose messages all fail to decrypt mends itself.** A peer restored from an
  older copy of its store (a browser tab that closed before its last save) sends with a
  ratchet behind the one it already used: its friend fails every message with an earlier-message
  error (`Allowed`) while the restored side decrypts its friend's messages and notices nothing.
  simplex-chat leaves `Allowed` to a "fix connection" button, so a host (and any client without
  that button) stayed broken for good. The engine now starts the re-sync itself on the second
  failure in a row with nothing decrypted between (`ALLOWED_STRIKES`).
- **A re-sync that does not complete is asked again.** A connection left in `Started` or
  `Agreed` (a lost key, a peer that never answered) is offered new keys after 60 s, then after
  a wait that doubles up to 30 minutes; one a restart left mid re-sync is watched again. The
  engine used to wait for ever. `AgentPort::sync_state` reads a connection's state.
- **Post-quantum comes back after a re-sync without the application's messages.** A new
  ratchet turns the KEM on both ways only after several steps, while a re-sync exchanges one or
  two ratchet messages; an application that sends nothing until post-quantum is back (Zaun,
  both sides) could wait until it closed the connection. On a connection that has re-synced, a
  message received while the KEM is not on both ways is answered with a content-free `EREADY`
  (at most 8 until it is on). A peer without this change gets it back from ours; against such a
  peer, a re-sync we start leaves only our receiving side without the KEM until its next message.
- **A stale copy of a message no longer breaks the ratchet.** A connection keeps the hashes of
  the last 128 encrypted messages it decrypted (`encrypted_rcv_message_hashes`); a copy that
  arrives again after the ratchet moved on (a SEND a relay read late from a dropped connection,
  a redelivery) is acked as received, as upstream's `checkRcvMsgHashExists` does. It used to
  fail with `HeaderKey`, start a ratchet re-sync (`Required`) and turn post-quantum off until
  the re-sync completed. Seen on bad networks: loss, delay and outages.
- **A file read while it downloads waits for its reader** (`FileRunner::stream`,
  `Client::file_stream` in WebAssembly). A stream ended as soon as its whole-file checks were
  done if no handle to it was held, and a reader can only take one by looking it up after the
  runner started it. A file of one chunk (up to 64 KiB, or about 192–256 KiB, 768 KiB–1 MiB
  or 3–4 MiB) has its first chunk as its last, so its checks finished, and its stream ended,
  in the same step that fetched it, before any reader could look: the stream was never found. Files of more chunks lost the same race when every chunk arrived before the reader's
  first look. A stream now waits until a reader took it (`FileStream::take`), however late;
  from then on it ends once its checks are done and every handle is dropped.

### zaun-client (unreleased: the `zaun` crate and its JS package, since zaun-v0.16.0)

Needs zaun-host 0.15.0 for direct-message requests (`dms.members`, offered in every hello);
with an older host the request calls are refused and nothing else changes.

#### Added

- **Direct messages between people** (zaun-community ADR-0025). `Client::send_dm_request`,
  `accept_dm_request`, `decline_dm_request`, `cancel_dm_request`, `dm_requests`, `dm_blocks`,
  `unblock_dm`, `set_dm_requests` (JS `sendDmRequest`, `acceptDmRequest`; the rest through
  `command`). A request carries a one-time X-Wing key signed by the member key; accepting it
  makes a one-time SimpleX invitation by a persona for that person only, sealed to that key and
  signed, and the requester's client joins it by its own persona. Both keys are checked against
  the ones this client saw first. The result is an ordinary SimpleX contact, end-to-end
  encrypted and outside the community, compatible with any SimpleX chat client.
- **Contacts without a community**: `Client::contact_link(persona)` (a one-time link and QR
  for anyone, the official SimpleX app included), `open_contact_link(link, persona)`,
  `accept_contact_request(id, persona)`, `contacts()`; JS `contactLink`, `openContactLink`,
  `acceptContactRequest`. Contacts carry a `zaun:` label (`ContactOrigin`).
- Events: `DmRequestAdd`, `DmRequestClose`, `DmRequestAccept`, `DmRequestFail`,
  `ContactChange`, `ContactRemove`, `ContactMessage`, `ContactRequest` (JS `dmRequestAdded`,
  `dmRequestClosed`, `dmRequestAccepted`, `dmRequestFailed`, `contactChanged`,
  `contactRemoved`, `contactMessage`, `contactMessageUpdated`, `contactRequest`). A contact's
  chat is read and written with `Client::simplex()` (`ChatRef::Direct`).

#### Fixed

- A contact connecting while a join was under way is no longer taken for the host's
  connection, nor removed for lacking post-quantum: Zaun's contacts are told apart by label.

### zaun-client (unreleased: the `zaun` crate and its JS package, since zaun-v0.14.2)

Needs zaun-host 0.13.0 for the new calls (`profiles.extended`, `interaction.options`, both
offered in every hello); with an older host everything works as before and the new fields are
absent.

#### Added

- **`ClientBuilder::relay_timings`** passes [`RelayTimings`] to the SimpleX client, and the JS
  start options take `relayCommandTimeout`, `relayConnectTimeout`, `relayPingInterval`,
  `relayReconnectMax` and `relayMaxTimeouts` (`index.d.ts`), for a slow link.

- **Bios and banners.** The member record (`Member` data, JS `member.data`) gains `bio` (plain
  text, 1–190 characters, at most 8 line breaks), `banner` (a picture object like `avatar`:
  `{hash, mime, animated, width, height, size}`, 3:1) and `banner_focus` (0–100, the part of
  the banner a wider strip shows; absent = 50). `Community::set_bio`, `set_banner(image,
  focus)`, `set_banner_focus` (JS `community.setBio`, `setBanner(file, {focus})`,
  `setBannerFocus`; raw `setBio`, `setBanner`, `setBannerFocus`), `Member::bio`, `banner`,
  `banner_focus`, `banner_bytes` (JS `member.bio`, `banner`, `bannerFocus`, `bannerBytes()`,
  `bannerUrl()`), and the moderator's `Member::reset_profile(bio, banner, reason)` (JS
  `member.resetProfile({bio, banner, reason})`). `expressions::prepare_banner` (raw
  `prepareBannerImage`) strips and checks a banner as the host will: still WebP/PNG/JPEG
  300–1500 px wide ≤ 512 KiB, animated WebP/GIF 300–960 px wide ≤ 1 MiB, width = 3 × height.
- **A community's own icon and banner.** The community profile (`CommunityData::profile`,
  `Community::profile`) gains `icon`, `banner` and `banner_focus`, set by members with
  Manage Community: `Community::set_community_icon` (an avatar's limits),
  `set_community_banner(image, focus)`, `set_community_banner_focus` (JS and raw
  `setCommunityIcon`, `setCommunityBanner`, `setCommunityBannerFocus`). Show the profile's
  icon where there is one, else the descriptor's. `Community::picture_bytes` (JS
  `pictureBytes`, `pictureUrl`) fetches any of these pictures by hash, checked by size and
  SHA3-256, through the image cache, big ones as files as for avatars.
- **The options of a used slash command** (`interaction.options`): a bot's answer's
  `interaction` (`Message::interaction()` and `event::Message::interaction`, an `InteractionMetadata`; JS `message.interaction`) carries `options`, the
  options the invoker gave (subcommands nested, attachment options left out), so a reader can
  run the same command again.

### zaun-client (unreleased: the `zaun` crate and its JS package, since zaun-v0.14.1)

Built on zaun-community `main` at 92ae382 (zaun-host 0.12.0) and zaun-registry 80a01ba. The
new capabilities need zaun-host 0.12.0 or later; with an older host everything works as before.

#### Added

- **Unread posts and mentions without fetching (`activity.counts`, offered in every hello).**
  A host that lists it counts, in each `channel.activity` digest, the posts by other members
  and the mentions of this member it did not push. `Channel::unread_posts` /
  `Channel::unread_mentions` (JS `channel.unreadPosts` / `channel.unreadMentions`,
  `CommunityData::unread_posts` / `unread_mentions`) add them up until the channel is read:
  a badge can count messages instead of events (`Channel::unread` also counts edits,
  reactions and deletions), and a client no longer needs to load a channel's newest page to
  know how much is new. Mentions still come at once as messages, so notify from those.

#### Changed

- **A busy channel costs fewer messages (`push.hold`, offered in every hello).** A host that
  lists it holds a busy connection's pushes for 200 ms up to 1 s and sends them together, one
  SimpleX message (one padded block) for many events, instead of one message each; a quiet
  connection is pushed at once, and answers, a member's own events, voice and interactions
  never wait. A member reading a channel with 50 posts 100 ms apart got 10 messages instead
  of 50. Nothing changes in how events arrive: the session already took batches in order.

### zaun-client (unreleased: the `zaun` crate and its JS package, since zaun-v0.13.0)

Built on zaun-community `main` at 0016c48 and zaun-registry 7c2752c. The new calls need
zaun-host 0.11.0's `members.lazy`; with an older host everything works as before.

#### Added

- **Encrypted channels.** A channel created with `encrypted: true` (zaun-community ADR-0023)
  is end-to-end encrypted with MLS between the members who may view it; its host stores only
  ciphertext. The client keeps each community's MLS state in its store, publishes key
  packages, commits the additions and removals the host asks for, joins from welcomes, and
  seals and opens messages on its own: `channel.send`, the outbox, edits and history work as
  in any channel. `Channel::is_encrypted()`. An added member whose key differs from the one
  pinned for it raises a warning. Files are refused in encrypted channels for now. Needs a
  zaun-host with encrypted channels.
- **Voice channel bitrate.** A voice channel carries the Opus bitrate everyone in it encodes
  at (8 000–128 000 bits per second, default 64 000): `Channel::bitrate()` reads it and
  `Channel::set_bitrate(Some(bps) | None)` sets it (`MANAGE_CHANNELS`; JS `channel.bitrate`,
  `channel.setBitrate(bps | null)`). A `VoiceSession` follows it from `voice.join` and each
  `channel.updated`: `VoiceSession::bitrate()`, `VoiceEvent::BitrateChanged`, and
  `VoiceSession::ffmpeg_options()` for an `AudioPlayer` that transcodes at it. In a browser
  the stay encodes its track at it itself (the audio sender's `maxBitrate`, changed live,
  and `maxaveragebitrate` asked of peers); JS `voice.bitrate` and the `bitrate` event. Needs
  a zaun-community with voice channel bitrates (`voice.join`'s `bitrate`).

- **Connection problems are told and repaired.** A saved community whose host's welcome has
  not come for a minute while relays are reachable (`WELCOME_WAIT_MS`), whose host's messages
  fail to decrypt, or whose post-quantum did not come back after a re-sync is reported once
  (`Event::ConnectionProblem`, JS `connectionProblem` with `{ kind: "no_welcome" |
  "undecryptable" | "no_post_quantum" | "refused" }`), then repaired: a forced ratchet re-sync
  with the host (SimpleX's "fix connection") and a new hello once it is through
  (`ConnectionRepairing`), again after 2 minutes, doubling up to an hour (`ConnectionBroken`
  before each), until the welcome verifies (`ConnectionRepaired`). Before, a member whose
  browser restored an older copy of its store sat on "Connecting…" for good: every hello died
  in the host's ratchet and nothing said so.
- `Client::repair_connection(community)` / `Community::repair_connection()` (JS
  `community.repairConnection()`, raw `repairConnection(id)`): a repair now.
  `connection_details` / `community.connectionDetails()` (raw `connectionDetails(id)`): the
  session state, since when it waits for its welcome, when the host was last heard,
  post-quantum, offline, the ratchet re-sync state, decryption failures, repairs and the last
  refusal, for a "connection details" view. `client.connectionRepair` is `true`.
- SimpleX's refusals of the client's requests (a send refused while a ratchet re-syncs, …) are
  told as `warning` events (`Heard::Failed` in the WebAssembly layer) instead of dropped.

- **Members of a large community without loading them all** (`members.lazy`, offered in every
  hello). Once a community is ready the client pages `presence.list` 200 at a time with the
  listed members' objects, so the members online have names without `fetchMembers`; older
  hosts answer the whole list as before. `memberCount` and `onlineCount` (Rust
  `Community::member_count`, cache `member_count` / `online_count`) say how many there are.
- `community.members.fetchById(ids)` (raw `fetchMembersById`, Rust
  `Community::fetch_members_by_id`): the members of `ids` the cache lacks, 100 per
  `member.get_many`; for the authors and mentions on screen.
- `community.members.search(query, { limit })` (raw `searchMembers`, Rust
  `Community::search_members`): members by the start of their name, found by the host.
- Raw `communityInfo(id)` (the cache without `members` and `presences`), `members(id, ids)`
  (chosen members) and `presences(id)`: reads that do not copy every member.
- **Smart rate limits.** A `RATE_LIMITED` or `SLOWMODE_ACTIVE` refusal becomes a hold, keyed
  by community, scope, channel (channel scope and slowmode) and budget, until the host's
  `retry_after_ms`; a command it covers is not sent but waits in the client and goes, in the
  order asked, once it passes (the refused request itself is resent by the session with the
  same `request_id`, so nothing is lost or sent twice). The welcome's new `limits.rate`
  budgets are mirrored (GCRA, at 90 % of the burst, content budgets scaled by `scale_pct`), so
  what the host would refuse waits instead of being sent; a host that advertises none is
  learned from its refusals (one command per the wait it says, for a minute). A channel's
  `slowmode_s` paces new messages there unless the member bypasses it. Background reading
  (history, member and presence lists, sync, expression and attachment fetches) goes behind
  user actions and leaves a quarter of the `commands` budget to them; what waited goes out
  spread at random after a hold or a reconnect (user actions within 250 ms, reading after
  0.5 to 3 s). A command that would wait more than 30 s is answered at once with the hold's
  refusal (with `retry_after_ms` and `reason`) instead; outbox posts always wait. Works with
  any host: the new `reason` (`duplicate`, `cooldown`, `overload`) is read from the error's
  existing field, and older hosts are paced by `retry_after_ms` alone.
- `rateLimited` / `rateLimitCleared` events with a `RateHold` (`community`, `channel`,
  `scope`, `category`, `reason`, `until`, `command`, `pending`) for each user action held
  (Rust `Event::RateLimited` / `RateLimitCleared`); `client.rateLimits(community?)` (Rust
  `Client::rate_limits`) lists the holds in force; an outbox entry's `state.sending` gains
  `hold` (its other fields unchanged).

#### Changed

- **Acks the host promptly where it asks (`ack.prompt`, offered in every hello).** With a host
  that lists it (zaun-community after zaun-host 0.11.0), a session also acks every 4 messages
  and 2 s after an event, counted from its last ack or command, and the host sends it at most
  8 messages past that; so a client that was closed finds at most 8 stale messages ahead of its
  next welcome instead of up to 48, each a relay round trip. Over a 50 ms relay round trip,
  app start to ready went from 1.3 s to 0.69 s with 20 posts missed, and from 2.6 s to 0.69 s
  with 100. A member that only reads sends more acks (one every 4 messages instead of 16).
- **Commands made together leave together.** The native driver handles every request and
  SimpleX event already waiting before it sends (the WebAssembly one already did), so frames
  made at once go in one batch, in as few SimpleX messages as fit (specification §5.4). A host
  takes a connection's messages one relay round trip at a time, so this is what lets a burst
  arrive at once: over a 50 ms relay round trip, 30 posts sent at once all reached another
  member within 325 ms (1.8 s before), and a post sent right after a typing signal in 109 ms
  (207 ms).
- **A saved community's connection is never deleted for want of post-quantum.** One whose
  post-quantum did not come back within a minute after a re-sync was removed (the member's only
  connection to the host); it is now kept, held as before, reported and repaired. A join or a
  move still closes.
- Commands no longer go out while a rate limit the host gave holds them: they wait in the
  client (see above) instead of being refused again. The raw client's `ZaunEvent` names
  `messageSent` and `messageSendFailed`, which it already emitted.
- **Reading a large community no longer copies every member.** `Community.data` copies
  `members` and `presences` only when they are read, `Member.data` copies that member alone,
  and an event forgets the copies of its own community only (a store write, `change`, none):
  before, every event made the next read serialize the whole community, members included.

### zaun-client 0.17.2 (zaun-v0.17.2, 2026-12-19: the `zaun` crate and its JS package, since zaun-v0.17.1)

zaun-client 0.17.2 fixes encrypted channels' history in the browser. It works with zaun-host 0.8.0 or later.

#### Fixed

- **WebAssembly: an encrypted channel's history reads back with its text.** The host keeps only the ciphertext of a sealed message, and MLS opens it once, so history pages are filled in from the plaintext this member kept when it read them. The native client did; `history` and `historyAround` in WebAssembly returned the host's pages as they came, so after a reload every message there showed as one this member couldn't open. Both now fill them in (`e2ee::Shared::open_history`, one place for both builds).

### zaun-client 0.17.1 (zaun-v0.17.1, 2026-12-19: the `zaun` crate and its JS package, since zaun-v0.17.0)

zaun-client 0.17.1 fixes this member's own messages in end-to-end encrypted channels, which came back with no text. It works with zaun-host 0.8.0 or later.

#### Fixed

- **This member's own messages in an encrypted channel read back with their text.** MLS never opens what its sender sealed, and nothing kept it, so the host's echo of a post or an edit arrived with an empty `content` (applications showed it as sent before the member had the keys), and so did the history. What this member seals is now kept until its echo comes back (by its sealed bytes, and only for an echo naming this member as author), the echo keeps its text for the history like any opened message, and a post's text is kept by its id when the host accepts it. A post still in the outbox across a restart is read the same way.

### zaun-client 0.17.0 (zaun-v0.17.0, 2026-12-18: the `zaun` crate and its JS package, since zaun-v0.16.0)

zaun-client 0.17.0 adds direct messages between people as ordinary SimpleX contacts, personas that show one friend only a name and picture, and relay timing controls for slow or unreliable links. It works with zaun-host 0.8.0 or later.

#### Breaking changes

- **Direct-message requests need zaun-host 0.15.0** (`dms.members`, offered in every hello). With an older host the request calls are refused and nothing else changes.

#### Added

- **Direct messages between people** (zaun-community ADR-0025). `Client::send_dm_request`, `accept_dm_request`, `decline_dm_request`, `cancel_dm_request`, `dm_requests`, `dm_blocks`, `unblock_dm`, `set_dm_requests` (JS `sendDmRequest`, `acceptDmRequest`; the rest through `command`). A request carries a one-time X-Wing key signed by the member key; accepting it makes a one-time SimpleX invitation by a persona for that person only, sealed to that key and signed, and the requester's client joins it by its own persona. Both keys are checked against the ones this client saw first. The result is an ordinary SimpleX contact, end-to-end encrypted and outside the community, compatible with any SimpleX chat client.
- **Contacts without a community**: `Client::contact_link(persona)` (a one-time link and QR for anyone, the official SimpleX app included), `open_contact_link(link, persona)`, `accept_contact_request(id, persona)`, `contacts()`; JS `contactLink`, `openContactLink`, `acceptContactRequest`. Contacts carry a `zaun:` label (`ContactOrigin`).
- Events: `DmRequestAdd`, `DmRequestClose`, `DmRequestAccept`, `DmRequestFail`, `ContactChange`, `ContactRemove`, `ContactMessage`, `ContactRequest` (JS `dmRequestAdded`, `dmRequestClosed`, `dmRequestAccepted`, `dmRequestFailed`, `contactChanged`, `contactRemoved`, `contactMessage`, `contactMessageUpdated`, `contactRequest`). A contact's chat is read and written with `Client::simplex()` (`ChatRef::Direct`).
- **Personas** (`Persona { name, picture, label }`): `Request::CreateInviteAs`, `ConnectNewAs { link, persona }` and `AcceptAs { request, persona }` (`Client::create_invite_as`, `connect_new_as`, `accept_as`; JS `createInviteAs`, `connectNewAs`, `acceptAs`). The friend made that way knows the user only by that name and picture, as an incognito friend knows a random name: the user's own profile, line, address and preferences never reach them. The official CLI 7.1.4 shows exactly the persona (`live_persona`). `label` is the application's own tag for that friend, kept on it (`Friend::label`) and never sent.
- **`RelayTimings`, for a slow or unreliable link (2G)**: a relay command's timeout (15 s), the connect timeout (20 s), the keepalive interval (30 s), the silent timeouts in a row before a connection is given up (2) and the longest reconnect back-off (180 s), each optional over its default. `ClientBuilder::relay_timings`; `NativeAgent::new_timed` and `with_client_timed`. In WebAssembly through the start options `relayCommandTimeout`, `relayConnectTimeout`, `relayPingInterval`, `relayReconnectMax` (milliseconds) and `relayMaxTimeouts`; before, a browser's connections always took the defaults.
- `simplex_client` and `RelayTimings` are re-exported, so a program that depends on zaun-client alone can name the timings it passes and reach a contact's chat and personas.
- WebAssembly layers hear `Heard::Request`, `Heard::Invite` and `Heard::Address`.

#### Changed

- **Tunnel worker**: `HELLO_TIMEOUT_SECONDS` is 30 by default (was 10), so a ClientHello over a slow, lossy link isn't cut off.

#### Fixed

- A contact connecting while a join was under way is no longer taken for the host's connection, nor removed for lacking post-quantum: Zaun's contacts are told apart by label.

### zaun-client 0.16.0 (zaun-v0.16.0, 2026-12-15: the `zaun` crate and its JS package, since zaun-v0.15.0)

This release adds end-to-end encrypted channels and a per-channel voice bitrate to zaun-client. Both need matching server-side support, so check the requirements below before upgrading.

#### Breaking changes

- zaun-client 0.16.0 requires **zaun-host 0.8.0 or later**.
- Encrypted channels and voice channel bitrates need a **zaun-community** build that provides them (including `bitrate` in `voice.join`). Against an older host, neither feature is available.

#### Added

- **Encrypted channels.** A channel created with `encrypted: true` (zaun-community ADR-0023) is end-to-end encrypted with MLS between the members who may view it; the host stores only ciphertext. The client keeps each community's MLS state in its store, publishes key packages, commits the additions and removals the host asks for, joins from welcomes, and seals and opens messages on its own: `channel.send`, the outbox, edits and history work as in any channel. Use `Channel::is_encrypted()` to check a channel. An added member whose key differs from the one pinned for it raises a warning. Files are refused in encrypted channels for now.
- **Voice channel bitrate.** A voice channel carries the Opus bitrate everyone in it encodes at (8 000–128 000 bits per second, default 64 000). Read it with `Channel::bitrate()` and set it with `Channel::set_bitrate(Some(bps) | None)` (requires `MANAGE_CHANNELS`); in JS, `channel.bitrate` and `channel.setBitrate(bps | null)`. A `VoiceSession` follows the bitrate from `voice.join` and each `channel.updated`: `VoiceSession::bitrate()`, `VoiceEvent::BitrateChanged`, and `VoiceSession::ffmpeg_options()` for an `AudioPlayer` that transcodes at it. In a browser the stay encodes its track at the channel's bitrate itself (the audio sender's `maxBitrate`, changed live, and `maxaveragebitrate` asked of peers); in JS, `voice.bitrate` and the `bitrate` event.

### zaun-client 0.15.0 (zaun-v0.15.0, 2026-12-15: the `zaun` crate and its JS package, since zaun-v0.14.2)

zaun-client 0.15.0 adds member bios and banners, a community's own icon and banner, and the options a slash command was invoked with. It works with zaun-host 0.8.0 or later; the new calls need zaun-host 0.13.0, and against an older host everything works as before with the new fields absent.

#### Added

- **Member bios and banners.** The member record (`Member` data, JS `member.data`) gains `bio` (plain text, 1–190 characters, at most 8 line breaks), `banner` (a picture object like `avatar`: `{hash, mime, animated, width, height, size}`, 3:1) and `banner_focus` (0–100, the part of the banner a wider strip shows; absent means 50). Set them with `Community::set_bio`, `set_banner(image, focus)` and `set_banner_focus` (JS `community.setBio`, `setBanner(file, {focus})`, `setBannerFocus`; raw `setBio`, `setBanner`, `setBannerFocus`), and read them with `Member::bio`, `banner`, `banner_focus` and `banner_bytes` (JS `member.bio`, `banner`, `bannerFocus`, `bannerBytes()`, `bannerUrl()`). Moderators can reset a profile with `Member::reset_profile(bio, banner, reason)` (JS `member.resetProfile({bio, banner, reason})`).
- **Banner checking before upload.** `expressions::prepare_banner` (raw `prepareBannerImage`) strips and checks a banner the way the host will: still WebP/PNG/JPEG 300–1500 px wide and at most 512 KiB, animated WebP/GIF 300–960 px wide and at most 1 MiB, width 3 × height.
- **A community's own icon and banner.** The community profile (`CommunityData::profile`, `Community::profile`) gains `icon`, `banner` and `banner_focus`. Members with Manage Community set them with `Community::set_community_icon` (an avatar's limits), `set_community_banner(image, focus)` and `set_community_banner_focus` (JS and raw `setCommunityIcon`, `setCommunityBanner`, `setCommunityBannerFocus`). Show the profile's icon where there is one, otherwise the descriptor's.
- **Fetching pictures by hash.** `Community::picture_bytes` (JS `pictureBytes`, `pictureUrl`) fetches any of these pictures by hash, checked by size and SHA3-256, through the image cache; large ones come as files, as for avatars.
- **Slash command options in interaction metadata.** A bot answer's `interaction` (`Message::interaction()`, `event::Message::interaction`, an `InteractionMetadata`; JS `message.interaction`) now carries `options`, the options the invoker gave, with subcommands nested and attachment options left out, so a reader can run the same command again.

### zaun-client 0.14.2 (zaun-v0.14.2, 2026-12-14: the `zaun` crate and its JS package, since zaun-v0.14.1)

This release adds unread post and mention counts that arrive without fetching, and lets a busy host batch pushes into fewer SimpleX messages. It works with zaun-host 0.8.0 or later; the new capabilities need zaun-host 0.12.0 or later, and with an older host everything works as before.

#### Added

- **Unread posts and mentions without fetching (`activity.counts`, offered in every hello).** A host that lists it counts, in each `channel.activity` digest, the posts by other members and the mentions of this member it did not push. `Channel::unread_posts` / `Channel::unread_mentions` (JS `channel.unreadPosts` / `channel.unreadMentions`, `CommunityData::unread_posts` / `unread_mentions`) add them up until the channel is read: a badge can count messages instead of events (`Channel::unread` also counts edits, reactions and deletions), and a client no longer needs to load a channel's newest page to know how much is new. The counts go back to 0 once the channel is read, leave with the channel, and are 0 from an older host. Mentions still come at once as messages, so notify from those.

#### Changed

- **A busy channel costs fewer messages (`push.hold`, offered in every hello).** A host that lists it holds a busy connection's pushes for 200 ms up to 1 s and sends them together, one SimpleX message (one padded block) for many events, instead of one message each; a quiet connection is pushed at once, and answers, a member's own events, voice and interactions never wait. A member reading a channel with 50 posts 100 ms apart got 10 messages instead of 50. Nothing changes in how events arrive: the session already took batches in order.

### zaun-client 0.14.1 (zaun-v0.14.1, 2026-12-14: the `zaun` crate and its JS package, since zaun-v0.14.0)

zaun-client 0.14.1 keeps a voice channel's list of people when the channel is edited, and gets messages out sooner. Works with zaun-host 0.8.0 or later; built on zaun-community `main` at 0016c48 and zaun-registry 7c2752c.

#### Fixed

- **Editing a voice channel no longer empties its list of people for other members.** The host sends who is in a voice channel (`voice_participants`) and its `head_seq` only in `sync.snapshot`, and a `channel.updated` (or a `channel.created` for a channel seen again) replaced the cached channel whole, so a rename or any other edit showed the channel empty until someone joined, and then held only the joiner. A channel object without them now keeps the cached ones; joins and leaves change the kept list, and a snapshot still replaces it.

#### Changed

- **Acks the host promptly where it asks (`ack.prompt`, offered in every hello).** With a host that lists it (zaun-community after zaun-host 0.11.0), a session also acks every 4 messages and 2 s after an event, so a client that was closed finds at most 8 stale messages ahead of its next welcome instead of up to 48: over a 50 ms relay round trip, app start to ready went from 2.6 s to 0.69 s with 100 posts missed.
- **Commands made together leave together.** The native driver handles every request and SimpleX event already waiting before it sends, so frames made at once go in one batch: over a 50 ms relay round trip, 30 posts sent at once all reached another member within 325 ms (1.8 s before), and a post sent right after a typing signal in 109 ms (207 ms).
- **Several messages of one connection in flight**: a message queued behind another goes before the relay answers that one (up to 8 per connection), so a post right after a typing signal no longer waits a relay round trip on the sender's side.

### zaun-client 0.14.0 (zaun-v0.14.0, 2026-12-11: the `zaun` crate and its JS package, since zaun-v0.13.0)

zaun-client 0.14.0 makes a broken community connection report itself and repair itself, adds client-side rate-limit holds and pacing, loads a large community's members lazily, and sends batched application data in fewer messages. Works with zaun-host 0.8.0 or later; built on zaun-community `main` at 08a8514 and zaun-registry bd3a449.

#### Added

- **Connection problems are reported and repaired.** A saved community whose host's welcome has not come for a minute while relays are reachable (`WELCOME_WAIT_MS`), whose host's messages fail to decrypt, or whose post-quantum did not come back after a re-sync is reported once as `Event::ConnectionProblem` (JS `connectionProblem` with `{ kind: "no_welcome" | "undecryptable" | "no_post_quantum" | "refused" }`), then repaired: a forced ratchet re-sync with the host and a new hello once it is through (`ConnectionRepairing`), again after 2 minutes and doubling up to an hour (`ConnectionBroken` before each), until the welcome verifies (`ConnectionRepaired`).
- `Client::repair_connection(community)` / `Community::repair_connection()` (JS `community.repairConnection()`, raw `repairConnection(id)`) starts a repair now. `connection_details` / `community.connectionDetails()` (raw `connectionDetails(id)`) returns the session state: since when it waits for its welcome, when the host was last heard, post-quantum, offline, the ratchet re-sync state, decryption failures, repairs and the last refusal. `client.connectionRepair` is `true`.
- **Members of a large community without loading them all** (`members.lazy`, offered in every hello; needs zaun-host 0.11.0, and an older host answers the whole list as before). Once a community is ready the client pages `presence.list` 200 at a time with the listed members' objects, so the members online have names without `fetchMembers`. `memberCount` and `onlineCount` (Rust `Community::member_count`, cache `member_count` / `online_count`) say how many there are.
- `community.members.fetchById(ids)` (raw `fetchMembersById`, Rust `Community::fetch_members_by_id`) fetches the members of `ids` the cache lacks, 100 per `member.get_many`; `community.members.search(query, { limit })` (raw `searchMembers`, Rust `Community::search_members`) finds members by the start of their name on the host.
- Raw `communityInfo(id)` (the cache without `members` and `presences`), `members(id, ids)` and `presences(id)` read without copying every member.
- **Smart rate limits.** A `RATE_LIMITED` or `SLOWMODE_ACTIVE` refusal becomes a hold keyed by community, scope, channel and budget until the host's `retry_after_ms`; a command it covers waits in the client and goes, in the order asked, once it passes (the refused request is resent with the same `request_id`). The welcome's `limits.rate` budgets are mirrored (GCRA at 90 % of the burst, content budgets scaled by `scale_pct`); a host that advertises none is learned from its refusals. A channel's `slowmode_s` paces new messages unless the member bypasses it. Background reading goes behind user actions and leaves a quarter of the `commands` budget to them; what waited goes out spread at random after a hold or a reconnect. A command that would wait more than 30 s is answered at once with the hold's refusal (`retry_after_ms` and `reason`); outbox posts always wait. The new `reason` (`duplicate`, `cooldown`, `overload`) is read from the error's existing field, so older hosts are paced by `retry_after_ms` alone.
- `rateLimited` / `rateLimitCleared` events with a `RateHold` (`community`, `channel`, `scope`, `category`, `reason`, `until`, `command`, `pending`) for each held user action (Rust `Event::RateLimited` / `RateLimitCleared`); `client.rateLimits(community?)` (Rust `Client::rate_limits`) lists the holds in force; an outbox entry's `state.sending` gains `hold`.
- **Message search** (needs a host with `message.search`): `Community::search`, and `search::parse`, which reads a search bar's filter syntax (`from:`, `mentions:`, `has:`, `before:`).

#### Changed

- **A friend's application data takes fewer messages** (`SendDataBatch`): a run of items that does not fit one message plain now goes as one compressed `X` body when that fits (up to 64 KiB of JSON per message, simplex-chat's `compressedBatchMsgBody_`), and plain as before when it does not compress. Small batches are unchanged.
- **Relay connections acknowledge at once** (`TCP_QUICKACK` on Linux and Android, asked for again after every block read and written), so a relay's next small answer is not held by a delayed ACK for up to 40 ms.
- Commands no longer go out while a rate limit the host gave holds them: they wait in the client instead of being refused again.
- **Reading a large community no longer copies every member.** `Community.data` copies `members` and `presences` only when they are read, `Member.data` copies that member alone, and an event forgets the copies of its own community only.
- SimpleX's refusals of the client's requests (a send refused while a ratchet re-syncs, for example) are told as `warning` events (`Heard::Failed` in the WebAssembly layer) instead of being dropped.

#### Fixed

- **A connection whose messages all fail to decrypt mends itself.** A peer restored from an older copy of its store sends with a ratchet behind the one it already used, and its friend fails every message with an earlier-message error (`Allowed`) while the restored side notices nothing. The engine now starts the re-sync itself on the second failure in a row with nothing decrypted between (`ALLOWED_STRIKES`), instead of waiting for a "fix connection" button.
- **A re-sync that does not complete is asked again.** A connection left in `Started` or `Agreed` is offered new keys after 60 s, then after a wait that doubles up to 30 minutes; one a restart left mid re-sync is watched again. `AgentPort::sync_state` reads a connection's state.
- **Post-quantum comes back after a re-sync without the application's messages.** On a connection that has re-synced, a message received while the KEM is not on both ways is answered with a content-free `EREADY` (at most 8 until it is on), so an application that sends nothing until post-quantum is back does not wait until it closes the connection.
- **`Client::reconnect()` works in WebAssembly too**: every tunnelled relay is dropped and dialled again, and its back-off starts over.
- **A saved community's connection is never deleted for want of post-quantum.** One whose post-quantum did not come back within a minute after a re-sync is kept, held as before, reported and repaired; a join or a move still closes.
- The raw client's `ZaunEvent` names `messageSent` and `messageSendFailed`, which it already emitted.

### zaun-client 0.13.0 (zaun-v0.13.0, 2026-12-10: the `zaun` crate and its JS package, since zaun-v0.12.2)

This release makes file transfers much faster for clients without threads (WebAssembly in browsers, Node.js and Bun) and adds a `ManageBots` permission. It requires zaun-host 0.8.0 or later.

#### Breaking changes

- **Upgrade zaun-host to 0.8.0 or later.** zaun-client 0.13.0 works with zaun-host 0.8.0 or later.
- **`Administrator` no longer implies Manage Bots**, in the Rust resolver and in JS `Permissions.has`. An administrator holds `ManageBots` only when one of its roles (or `@everyone`) grants it. Grant the permission explicitly to any role that should keep managing bots.
- **`MemStream` calls now carry the chunk index.** `MemStream::next_call` returns the chunk's index with the call, and `on_answer` takes it. Update code that drives `MemStream` directly.

#### Added

- **Manage Bots** (`Permissions.Flags.ManageBots`, bit 30; Rust `Permissions::MANAGE_BOTS`): a role permission only the community owner grants. With it a member installs, updates, grants, configures, enables, disables and removes bots below it, within what it may give; the owner alone grants the sensitive capabilities (`message_content`, `review`, `dms`, `voice`, `network`, `local_network`) and reads bot logs. Hosts running a zaun-community release without it keep bot management owner-only.
- `PinMessages` (bit 29) is named in the TypeScript `PermissionFlag` type; the runtime already had it.
- `MemDownload` and `MemUpload` gain `next_call`, `answer(chunk, …)`, `complete` and `finish` beside the one-at-a-time `next_step`/`on_answer`.

#### Changed

- **Files move faster without threads.** An upload, a download or a stream now has up to three chunks out at once (`CHUNKS_AT_ONCE`), each on its own connection, instead of one chunk at a time with a fresh tunnel, TLS and XFTP handshake for almost every chunk. A download asks first for chunks on servers it is already connected to, and a stream fetches chunk 0 alone first.
- **Connections are kept 30 s after their command** and reused by the next chunk or file on that server: at most four besides each transfer's first, and through a tunnel at most 20 new ones a minute (the tunnel refuses past 30 a minute, with a 30 s wait). The tunnel's 8 connections are per address and shared with other tabs and devices behind it: when it refuses one for that, the command waits for one of its transfer's own connections, with no failed try and no wait, and the runner keeps to what the tunnel took for a minute.
- Measured through the public tunnel: a 25 MB download from 17–20 s to about 11 s, a 5 MB one from 6.5–7.5 s to about 3 s, a 25 MB upload from 44–52 s to 27 s.

### zaun-client 0.12.2 (zaun-v0.12.2, 2026-12-09: the `zaun` crate and its JS package, since zaun-v0.12.1)

0.12.2 is a small stable release that changes how the JavaScript/WebAssembly packages are built and trims their size. It works with zaun-host 0.8.0 or later.

#### Breaking changes

- **`wasm-pack` no longer builds the crate.** The WebAssembly module is produced by the JS build scripts (`scripts/build-zaun-js.sh`) with `cargo rustc --crate-type cdylib`. If your build or CI runs `wasm-pack build` against zaun-client, switch to the build script; the browser example has been updated to match.

#### Changed

- The JS packages are now built without LTO, so the build profile matches what the packages were actually built with. The zaun-client WebAssembly module is about 0.3% smaller than in 0.12.1, with the same exports.

### zaun-client 0.12.1 (zaun-v0.12.1, 2026-12-09: the `zaun` crate and its JS package, since zaun-v0.12.0)

#### Fixed

- **A big image right after an avatar change.** `setAvatar` and `resetAvatar` from JS (and any
  `member.avatar.set` or `member.avatar.reset` sent by name, `command()` or
  `Client::command_named`) now put the member the host answers with into the cache, as the
  typed Rust calls did: the host sends the actor no `member.updated` (§8.3). Before, the
  cache kept the old avatar, so fetching the new image (`avatarBytes`, `expressionBytes`)
  asked for it inline; an image over `INLINE_MAX` (80 KiB) is answered as a file instead, and
  the fetch failed with `transfer` ("the host has no such image") until a reload.
- **An image whose size the cache does not know** (a member not loaded yet, a sticker from a
  catalogue not fetched) and that the host answers as a file is now fetched as that file: the
  client asks again with the wait registered first, and takes any size up to the largest image
  the protocol allows (1 MiB, an animated avatar), checked against its hash.

### zaun-client 0.12.0 (zaun-v0.12.0, 2026-12-09: the `zaun` crate and its JS package, since zaun-v0.11.0)

#### Added

- **End-to-end encrypted camera and screen share in voice** (browsers).
  `VoiceConnection.setVideoTrack(kind, track)` (`"camera"` or `"screen"`, a
  `MediaStreamTrack`, or `null` to stop) announces the flag first (`self_video` or
  `self_stream`; the host needs `STREAM` and refuses with `FORBIDDEN`, and nothing is sent),
  then sends the track to every peer that takes video. A track that ends (the browser's "Stop
  sharing") stops it. The `video` event (`{ member, kind, stream }`) gives a participant's
  camera or screen once its first frame opened, and `stream: null` when its flag goes off,
  it leaves or the connection closes. `videoSupport()` says why a runtime cannot (always, in
  Node.js and Bun), and `client.voiceVideo` is `true`. `setVideoTrack` rejects with
  `unsupported` in a browser that cannot, before announcing anything.
- **How it travels.** One negotiation per peer, as before, now with three m-lines in a fixed
  order: audio, camera, screen (VP8 and RTX), all on one stream id; turning video on or off is
  `replaceTrack`, with no renegotiation. The sealed offer and answer say `"video": true`;
  only a peer whose answer says so is sent video. zaun-client 0.11.0 and older take the video
  m-lines receive-only (and still play the audio: the shared stream id gives their `track`
  event the same stream each time), the host's bots and Node.js (werift) reject them; neither
  is sent a frame. Each VP8 frame is one clear byte (key frame or not, which a browser's
  depacketizer needs) and then SFrame under the stay's media keys, its kind and that byte
  authenticated as SFrame metadata; dimensions and picture data stay sealed. RTP header
  extensions that describe the video (`video-content-type`, `color-space`, `video-timing`,
  `abs-capture-time`, `video-orientation`, `dependency-descriptor`, RID) are not negotiated.
- **Policy.** A participant's camera frames open only while its `self_video` is on, its
  screen frames only while `self_stream` is (the host clears both when `STREAM` is lost);
  others are dropped unopened. Mute, server mute and `SPEAK` are about audio and never stop
  video; this member's own video is sealed only while its flag is on, and the host clearing
  it stops the track (`updated` tells the app). A deafened stay holds no keys (as before), so
  it gets no video either. Video whose key is missing asks for keys like audio does, from
  server-muted senders too.
- **Limits for a mesh.** A camera goes out at most 640×360 (30 fps and 600 kbps to one or two
  peers, 24 fps and 400 kbps to three or four, 15 fps and 250 kbps past that), a screen at
  most 1920×1080 with `contentHint` `detail` (15, 10, 5 fps; 1.5, 1, 0.6 Mbps; 720p past four
  peers).
- `VoiceConnection.stats()` adds `videoSent`, `videoReceived` and `videoRefused`.
- **Rust (native, str0m).** `VoiceOptions::video` (off by default: the stay stays audio
  only and browsers send it nothing) offers and takes the camera and screen m-lines (VP8);
  `VoiceSession::send_video(kind, frame)` sends one encoded VP8 frame sealed as above while
  its flag is on; `VoiceEvent::Video { member, kind, frame }` gives an opened frame,
  `VoiceEvent::VideoEnded { member, kind }` says a peer's flag went off, and
  `VoiceEvent::KeyframeWanted { kind }` passes on a peer's PLI or FIR. `VideoKind`.
  `set_media` now also lets the stay seal by the flags it set (and stops at once when one is
  turned off).

#### Changed

- The `track` event's stream holds the participant's audio track alone.
- `setVideo({ video: false })` (or `stream: false`) also stops what `setVideoTrack` sends.
- A peer's missing keys are asked for whenever its played audio or shown video does not
  open, not only for audio from a peer that is not server-muted.

### zaun-client 0.10.0 (zaun-v0.10.0, 2026-12-08: the `zaun` crate and its JS package, since zaun-v0.9.3)

#### Added

- **Upload progress on `send`.** `MessageOptions.onUploadProgress({ file, sent, total })`:
  the files go up one after another, and each in turn tells `sent: 0` as it starts, before
  any byte leaves, then steps only ever further (about every 1% of a relay-only file as its
  chunks leave, every 5% of a kept one), and `sent: total` exactly once when its upload
  resolved, so a UI can show queued, uploading and done. `file` is the index in `files` (a
  file given twice is told for both); an embed picture that is none of them counts on after
  them. `total` is the file's size. A callback that throws is reported and the post goes on.
- **`raw.upload`'s `onProgress(sent, total)`** (`UploadOptions`): the SimpleX client's
  `Event::UploadProgress` for a relay-only upload, or a kept upload's `Sending` percent,
  scaled to the file's own bytes.

#### Changed

- **Relay-only audio and video go up cut for streaming** (`ChunkPlan::Streaming`): 256 KiB
  first, then 1 MiB chunks, then 4 MiB ones, and a small tail. A reader's stream has no byte
  of a chunk before all of it arrived, so a 3.5 MB video that was one 4 MiB chunk now plays
  from its first 256 KiB, and a seek to an MP4's index at the end fetches 256 KiB and the
  small chunks of the tail (at most 1 MiB each), not the whole file. Other files, and kept ones (the host makes the copy
  readers fetch), are cut as before.

### zaun-client 0.9.3 (zaun-v0.9.3, 2026-12-08: the `zaun` crate and its JS package, since zaun-v0.9.2)

#### Fixed

- **Joining voice no longer waits for ICE gathering to complete.** In browsers and Node.js
  (werift), the relay probe, each offer and each answer waited for gathering to complete, for
  up to 8 s. A browser that holds TURN allocations may never get there: Chromium never did
  against Cloudflare's TURN with UDP, TCP and TLS URLs. So a join waited 8 s for the probe and
  8 s more for each description, and a hosted bot that joined a member's channel waited 8 s for
  the member's answer.
  - The probe now answers at the first relay candidate.
  - A description goes out 300 ms after the first candidate that can carry the call (relay when
    the host lists a TURN server, server-reflexive with only STUN), once the description holds
    it; a runtime that writes candidates into it only at the end (werift) waits as before.
  - Measured in headless Chromium between two relay-only peers on Cloudflare's TURN: offer to
    connected went from 16.2 s to 1.1 s, and the probe from 8 s to 0.15 s. werift completed
    gathering in about 0.1 s before and after.

### zaun-client 0.9.2 (zaun-v0.9.2, 2026-12-08: the `zaun` crate and its JS package, since zaun-v0.9.1)

#### Fixed

- **`openAttachment` resolves for a file of one XFTP chunk.** It waited (until
  `transferTimeout`, 600 s by default) for any attachment of exactly one chunk, such as
  200 KB, 900 KB or a 4,082,990-byte video, while `downloadProgress` reached the total and
  `download` of the same file worked. The file's stream ended before the reader could take
  it (see simplex-client's "A file read while it downloads waits for its reader" above), so
  the reader never found it. The wait now holds the stream once it has it, so a stream whose
  checks finish between two polls is not dropped either, and when it ends without a reader (a
  failure, a timeout, the host's refusal, the client closing) it closes the stream it opened; `Forget` of a streamed attachment cancels a
  transfer the host's offer started that no reader took.

### zaun-client 0.9.1 (zaun-v0.9.1, 2026-12-08: the `zaun` crate and its JS package, since zaun-v0.9.0)

Built on zaun-host 0.7.1 (zaun-community main at 35f66b2) and zaun-registry 17ea824. Works with
zaun-host 0.7.0 too, except a sticker without a related emoji, which needs 0.7.1.

#### Added

- **Expression limits** (specification §8.16): `CommunityData::expression_limits` holds the
  host's `session.welcome.expressions` (emoji and sticker counts, image bytes per
  community), and `Community::expression_quota()` / `CommunityData::expression_quota()`
  (`ExpressionQuota`) set the catalogue against them: the counts of each kind and the image
  bytes, an image two expressions share counted once, as the host counts it. JS:
  `community.expressionQuota` (`{ emojis, max_emojis, stickers, max_stickers, bytes,
  max_bytes }` or `null`), raw `expressionQuota(community)`. The protocol crate's verified
  welcome leaves `expressions` out, so the client reads it from the welcome frame itself
  and takes it only once a welcome with the same `host_challenge` verified.
- **History around a sequence**: `Channel::history_around(sequence, limit)` (2–100) and JS
  `channel.messages.around(sequence, limit)` / `channel.historyAround(…)` (raw
  `historyAround(community, channel, sequence, limit)`) answer a `HistoryWindow`: messages
  oldest first, half at and below the sequence and the rest above it (more below when the
  channel ends sooner), `has_more_before`, `has_more_after`, the member's `floor`, and
  `found`. A deleted message, or one at or below the floor, is not found, and the window
  starts at the oldest message the member may read. Pages the host cuts short at its byte
  budget are continued, at most 8 pages a window. For opening a channel at a search hit.
- **Reading forwards**: `Channel::messages_after(after, limit)`, JS
  `messages.fetch({ after })`, and raw `history(community, channel, before, limit, after?)`
  (`message.history`'s `after`).
- **Stickers on the normal send path**: JS `send({ stickers })` (ids or Expressions, as Rust's
  `MessageOptions::sticker`) and `sendPending({ stickers })`. Up to 3, none twice, each a
  sticker of the community's catalogue, checked before anything is uploaded or sent (Rust,
  JS, and the raw `sendMessageWith`, `sendStickers` and `sendPending`). `sendStickers` is now
  `send({ content, stickers })` and resolves with the Message.
- **Types for the raw client**: `index.d.ts` exports `UploadOptions`, `ExpressionQuota`,
  `HistoryWindow`, `PendingPostBody`, `PresenceStatus`, `TypingMode`, `TypingNow`,
  `VoiceEventName` and `ZaunEvent`.

#### Changed

- **A sticker's related emoji is optional** (zaun-community 0.7.1, zaun-host 0.7.1):
  `Community::create_sticker` takes `tag: Option<&str>`, JS `createSticker({ tag })` takes
  none (`null` or absent), and `updateExpression(id, { tag: null })` /
  `update_expression(…, Patch::Clear)` removes it. Until zaun-client is built on
  zaun-community 0.7.1 the protocol crate still refuses a sticker without a tag before it is
  sent (the test for it is ignored until the re-pin).
- **The outbox carries replies, mentions and stickers**, not only text: JS
  `channel.sendPending` takes `{ content, reply, mentions, allowedMentions, stickers }` as
  `send` does (raw `sendPending` takes text or `{ content, reply_to, mentions, sticker_ids }`),
  and `OutboxEntry` (Rust and JS) shows `reply_to`, `mentions` and `stickers`, after a restart
  too. Files and embeds stay out of the outbox (their bytes are uploaded first, and the
  outbox keeps none): `sendPending` refuses them with `bad_argument`, and Rust's
  `send_pending` posts them without it, as before. A post stored by 0.9.0 still goes as
  stored; only its reply, mentions and stickers are not shown.

### zaun-client 0.9.0 (zaun-v0.9.0, 2026-12-07: the `zaun` crate and its JS package, since zaun-v0.8.0)

Built on zaun-community with relay-only attachments, the review hook, custom emoji and
stickers, message search, and resilient sync with ordered typing lists (zaun-host 0.7.0,
zaun-community main at d1d0b27) and zaun-registry 6af54fe. Needs zaun-host 0.7.0: relay-only
attachments (`attachment.upload` with `file`, `attachment.keep`,
`session.welcome.attachments.relay_ttl_s` and `keep`) and `typing_seq`.

#### Changed

- **Uploads are relay-only by default** (specification §8.5). The file goes up to the XFTP
  servers once from this client, its upload is released here (`ReleaseUpload`), and the host
  gets only its sender description in `attachment.upload { file: { description,
  expires_at } }`: the host never holds the bytes, and readers fetch the file through the
  host until the servers drop it (`expires_at`; the host's `relay_ttl_s`). The staged copy
  is dropped once the upload is released, failed or given up. An upload the host refuses is
  taken back from its description and deleted from the servers (best effort; a no-op in
  WebAssembly). The driver's relay uploads leave its map once released or failed, when the
  caller gives up, or at their deadline. This holds for `Channel::send` / JS `send` with
  files and pictures, `Channel::send_files` and JS `upload`, even for an administrator.

#### Added

- **`Error::Blocked { kind, reason }`**: a review bot of the community refused a post or edit
  (`BLOCKED`, specification §8.13 "Review"). Nobody received it; show `reason` (the bot's
  words, at most 200 characters, or `review unavailable`) as the send's failure. It is final
  and never retried: the host answers a resend the same way. JS: the call rejects with a
  `ZaunError` whose `code` is `"BLOCKED"` and whose `reason` is the bot's.
- A send to a channel a review bot reads is answered once the bot decided, a few
  milliseconds later; there is no other state to show.
- **Keeping files.** `MessageOptions::keep_files(true)`, `UploadOptions::keep(true)` and JS
  `send({ keep: true })` / `upload(…, { keep: true })` send the bytes to the host as before
  (`keep: true`), which stores them for good; it needs `KEEP_FILES` (new bit 28, JS
  `Permissions.Flags.KeepFiles`) and a host that keeps files (checked locally against the
  welcome's `keep`; the host says `FORBIDDEN{reason: "no_storage"}`). A bot's package, and a
  registry source's catalog and history, must be uploaded kept: `bot.install` and
  `bot.update` refuse a relay-only one (`CONFLICT{invalid_state}`).
- **Keeping a relay-only attachment**: `Attachment::keep` (JS `Attachment.keep()`, raw
  `keepAttachment`) sends `attachment.keep`; `attachment.updated` then comes to every reader,
  on the channel's stream or the member's (both are handled alike). It is a new event, Rust `Event::AttachmentUpdate` and JS
  `attachmentUpdate` (also for a kept upload's verdict and a failed keep, the keeper only);
  `Message::apply_attachment` / JS `message.applyAttachmentUpdate` takes the new record
  (`stored`, no `expires_at`). There is no message cache to update: messages are values.
- **Media hints on uploads**: `width` and `height`, `duration_ms` and a ThumbHash `preview`
  (at most 64 bytes), sent in `attachment.upload` for readers' placeholders and checked for
  bounds before anything goes up. Rust `UploadOptions` (with `Channel::upload`) and
  `MessageOptions::file_with` / `file_bytes_with` / `hints`; JS per file
  (`{ name, data, width, height, durationMs, preview }`) and raw `upload`'s new `options`.
  This crate decodes no media: **the web app computes the ThumbHash** and passes it in.
- **What an attachment says of itself**: Rust `Attachment::availability`, `expires_at`,
  `is_expired` (by the client's clock) / `is_expired_at`, `width`, `height`, `duration_ms`,
  `preview`; JS `availability`, `expiresAt`, `isExpired()`, `width`, `height`, `durationMs`,
  `preview` (bytes), and TS `AttachmentData`, `Availability`, `MediaHintsInput`,
  `UploadOptions`. Hints are only hints: readers use the decoded file's own size.
- **The host's terms**: `CommunityData::attachments` carries `relay_ttl_s` and `keep`; JS
  `community.relayTtlSeconds` and `community.keepsFiles`.
- **Download progress**: Rust `Event::DownloadProgress { community, attachment, received,
  total }` and JS `downloadProgress` (raw and high level), from the file's `Receiving
  { percent }` (received = percent × size / 100), once per change, natively and in
  WebAssembly. Downloads are still checked for size and SHA3-256 once whole.

- **Custom emoji and stickers** (specification §8.16), uploaded to and kept by the community's
  host. `Community::expressions`, `create_emoji`, `create_sticker`, `rename_expression`,
  `update_expression` and `delete_expression` (`MANAGE_EMOJIS`); images are prepared first
  (`expressions::prepare` strips EXIF, XMP and text chunks and checks the header as the host
  will), and their pieces and the create go to the host together. `MessageOptions::sticker`
  sends up to 3 stickers; `Message::sticker_ids` and `stickers` read them (a deleted one is
  `None`). A custom emoji reacts as `<:name:id>`.
- The catalogue is part of every session's snapshot and kept current by
  `Event::ExpressionUpdate` and `Event::ExpressionDelete`; it is saved beside the community's
  state (`expressions.json`), so a reconnect names its revision and an unchanged catalogue
  costs an empty page.
- `Community::expression_bytes` gives an image by hash from a bounded cache (32 MiB, least
  recently used first) or fetches it inline from the host, checked by SHA3-256;
  `prefetch_expressions` fills the cache when idle. `Community::render` and
  `expressions::{render, jumbo}` show `<:name:id>` as the community's emoji, or `:name:` for
  one it does not have.
- JS: `community.expressions` / `emojis` / `stickers`, `createEmoji`, `createSticker`,
  `renameExpression`, `updateExpression`, `deleteExpression`, `prepareExpressionImage`,
  `expressionBytes`, `expressionUrl` (one blob URL per image), `prefetchExpressions`,
  `renderText`, `isJumbo`, `emojiAutocomplete`, `channel.sendStickers`, `message.stickerIds`
  / `stickers`, `message.reactWith`, `emojiMarkup`, `findEmoji`, and the events
  `expressionCreate`, `expressionUpdate`, `expressionDelete`. The raw client adds
  `cachedExpressionBytes` and `cacheExpressionBytes` for an app that keeps images itself.
- **Message search** (needs a host with `message.search`). `Community::search`
  takes a typed `SearchQuery` (words, `"phrases"`, `prefix*`, `from`, `mentions`, `has`,
  `in_channel`, `author_type`, `before`/`after`/`during`, `sort`, `limit`) and answers
  `SearchResults`: hits as `Message` objects with the readable message before and after each
  and highlight ranges, the total (exact up to 1 000, then "1000+") and `next_page`.
  `search::parse` reads a search bar's filter syntax (`from:` `mentions:` `has:` `before:`
  `after:` `during:` `in:` `pinned:` `authorType:` and free text) into typed filters with
  their places in the text, the remaining text and what is being typed, for filter chips and
  autocomplete; `ParsedSearch::to_query` resolves names from the cache and days in a time
  zone, and `Community::search_text` does both. `pinned:` and `has:poll` parse but are refused
  (`Error::Search`): the protocol has no pins or polls. A `prefix*` needs at least 3 letters or
  digits before the `*` (the host answers a shorter one `BAD_REQUEST{field: "content"}`):
  `parse` marks one as an invalid text token (`Token::Text { error }`, JS `error: "invalid"`)
  and `to_query` / JS `community.search` refuse it (`ResolveError::ShortPrefix`).
- JS: `community.search(text | body, options)` resolving names from the cache and days in this
  machine's time zone, `SearchResults` (`hits`, `total`, `totalCapped`, `totalLabel`,
  `hasMore`, `next()`; highlights in UTF-16 units), and `parseSearch(text)` with UTF-16
  spans. A search too heavy for the host's budget rejects with `QUERY_TIMEOUT`.
- No local search over cached messages: this client keeps no message history.
- **`Client::sync_stats()`** counts the sync traffic: SimpleX messages and frames sent, frames
  received, and the sessions' own resends, acks, catch-up requests and gaps.
- **A bad-network soak** (`scripts/flaky-net.sh`, `zaun/tests/live_soak.rs`): two members post
  through a real host and a local relay in a private network namespace while `tc netem`
  drops, delays, reorders and cuts the link, the member's app restarts mid-send and the host
  restarts; every post must arrive once, in order per channel.

#### Fixed

- **Posts are kept until the host has them (the outbox).** `Channel::send_pending` stores a
  text post (with its own request id and exact bytes) before it leaves. One made while the
  community is not connected (starting up, reconnecting, the host restarting) waits instead
  of failing at once; one in flight when the app is killed is sent again after the restart
  with the same request id, so the host's idempotency record answers it and it is posted
  once. `Client::outbox()` lists the posts on their way (with the time of their next try
  after a refusal for now) and the failed ones; `Client::retry_post` sends a failed one again
  as a new post, `Client::discard_post` drops it. Pending numbers are now random and stay
  unique across restarts.
- **Reconnects catch up, and a restarted host is noticed** (zaun-community `feat/client-sync`).
  Every hello of a bound session now pipelines `sync.resume`: what the host stored while the
  client was away, or sent before the welcome, used to stay unread in a quiet channel until a
  later post opened a gap. Once a channel is viewed only it is read at once; the others show
  unread from their heads. A restarted host tells its clients (`HELLO_REQUIRED`), and an ack
  refused that way says hello again: an idle client of a restarted host used to hear nothing
  until the user sent something.
- **No retry storms.** Resends wait while no relay is reachable (`Event::Offline`), go one
  initial delay after the network is back, at most 8 at once, with jittered backoff; typing
  signals go at most once per channel per 3 s.
- **JS: `channel.sendPending(content)`, `client.outbox()`, `client.retryPost(pending)`,
  `client.discardPost(pending)`** give JS the same outbox, and `client.raw.syncStats()` the
  sync counts.
- **`Client::network_changed()`** dials every relay again at once (call it from the
  platform's connectivity callback) instead of after a back-off of up to three minutes.
- **Typing indicators follow the host's list** (zaun-community `feat/client-sync`). Each
  `signal.typing` is now the channel's whole list with a `typing_seq`: it replaces the one
  shown, an older one is ignored, an empty one ends it (`Event::TypingStop` natively; in JS
  `typingStart` with `count` 0), and a member's post clears it from the list at once.
  `Channel::stop_typing` (JS `channel.stopTyping()`) says this member stopped (draft emptied,
  composer blurred); the host forwards it at once. Before, a member who stopped kept showing
  as typing for up to 6 s, and a late signal could show it typing after its message.
- **A connection that loses post-quantum for a moment is kept, and carries nothing
  meanwhile.** After a ratchet re-sync a community connection is no longer closed at once: it
  sends and takes no frame until the KEM is on both ways again (the agents' `EREADY` exchange
  brings it back), its queued frames wait (the newest 256) and resends pause; then all of it
  goes. It is closed if post-quantum is not back within 60 s. The host does the same.
- **Calls right after `Client::start` see the saved communities.** `start` now returns once
  the driver has restored them; before, a call made at once could fail with
  `unknown community`.


### zaun-client 0.8.0 (zaun-v0.8.0, 2026-12-07: the `zaun` crate and its JS package, since zaun-v0.7.0)

Built on zaun-host 0.6.0 (zaun-community's `registry` branch at 6ea6858: 0.6.0 with the bot
registry) and simplex-client 0.7.0, and needs zaun-host 0.6.0 or later: community ids, descriptors and root rotations
changed (pre-rotation), welcomes carry an `incarnation`, and hosts push channel events in
tiers. No compatibility with 0.7.0 communities: their ids no longer verify, and a
`state.json` saved before (without the accepted state's `next_root_hash`) does not load.

#### Security

- **Each community connection is incognito.** Every connection to a host (a join, a
  creation, a move to a new host) presents a random SimpleX profile of its own, never the
  user's, so a host or whoever answers its address cannot link two communities of one user.
- **The dialled address must be delegated** (specification §4.2 field 5). Every session
  checks that the address it dialled (the invitation's, the creation's, a move's, or the one
  saved with the community, now kept in `state.json`) is one of the welcome's delegation's
  `host_addresses` before anything secret is sent; otherwise whoever answered may relay or
  impersonate the host. Such a welcome is not retried: a join or a creation fails with
  `Error::HostAddressNotDelegated` (JS code `host_not_delegated`), and a saved community or
  a move says Rust `Event::HostNotDelegated` / JS `hostNotDelegated` (a move is given up).
  A saved community without an address (saved before this release) is refused the same way.
- **Root recovery** (pre-rotation, specification §4.6). `create_community` makes a recovery
  key besides the root key: the next root key, which the community id commits to. It is
  kept like the root key (`recovery.key`, mode 0600 natively, a sealed store row in JS).
  `Community::recovery_status` (JS `recoveryStatus`) says whether it is held and when it was
  exported; `export_recovery_key` (`exportRecoveryKey`) gives it as text
  (`zaun-recovery-v1.<community>.<next_root_hash>.<secret>`) for offline storage;
  `forget_recovery_key` (`forgetRecoveryKey`) deletes it here once exported (or forced);
  `recover_root` (`recoverRoot`) rotates the root to it, from the text or the held key,
  re-signs the delegation, publishes the next revision (a later one on
  `CONFLICT{stale_revision}`) and keeps a fresh recovery key. Both new keys are staged
  before the publish goes out, so a crash after the host took it loses neither, and a retry
  before the host is heard from again rotates to the same staged next key. A thief
  with only the root key can no longer keep the community.
- **Export approval** (specification §4.10): `Community::approve_export` (JS
  `approveExport`) signs the manifest hash `zaun-host export` printed with the root key, for
  the new host's `zaun-host import --approval FILE`.

#### Added

- **Tiered push** (specification §10.5). After every connection the client tells the host
  which channel it views, `none` until `set_viewing` / JS `setViewing` names one; the host
  then pushes only that channel's events in full (and DMs, and mentions anywhere), and the
  others as `channel.activity` digests. `Channel::unread` / JS `channel.unread` and
  `CommunityData::unread` count what the host reported above the cursor; viewing a channel
  reads it from the cursor with `sync.events`. A mention pushed early comes again in order
  when the channel is read: the cache takes it again, and the application hears it once.
  `ClientBuilder::all_channels(true)` / JS `allChannels: true` keeps every channel pushed in
  full, for programs that read them all (`ping_bot` uses it).
- **Breaking: without a view, other channels' messages stop arriving live.** An application
  that never calls `set_viewing` gets mentions and DMs only, plus unread counts; set a view,
  or `all_channels`.
- **Lost voice keys are asked for again** (`voice.keys.request`, specification §8.12). A
  participant whose frames do not open for want of a key for 2 s asks that participant for
  its keys, at most once per 5 s (never while deafened); the answer is the sealing epoch's
  own entry, byte for byte as first sent, at most twice per requester and epoch. Key changes
  within a second share one epoch, except a leave over a pending epoch and a change that
  leaves nobody to send to. Natively and in WebAssembly.
- **Voice consent** (specification §8.12). The host's welcome names its voice settings
  (`session.welcome.voice`: `mesh_max`, `ice_policy`; absent when voice is off), kept per
  community as `CommunityData::voice_mesh_max` and `voice_policy` (JS
  `community.voicePolicy`). `VoiceOptions::consent` / JS `join({ consent })` is the most
  revealing `ice_policy` the user agreed to join under on this host. Without it, or under a
  host that reveals more, a join fails with `Error::VoiceConsent(policy)` (JS code
  `voice_consent` with `policy` and `question`) before `voice.join` is sent; a host whose
  welcome names no voice answers the join `UNSUPPORTED_FEATURE{voice}` as before.
  `consent_text` / JS `voiceConsentText` give the question to ask. **Breaking:** a join with
  the default options asks first.
- **Voice capacity**: `Channel::voice_capacity` / JS `channel.voiceCapacity` is
  `min(user_limit, mesh_max)` with the welcome's `mesh_max`; `None` / `null` while the
  welcome named no voice.
- **Bulk bans and raid triage.** `Community::ban_members` / JS `members.ban(list)` bans up to
  100 members in one `member.ban` (`member_ids`), answering `{banned: [{member_id, ban_id}],
  refused: [{member_id, reason}]}`; `Community::members_joined_after` / JS
  `members.fetchJoinedAfter` lists the members who joined after a time (`member.list`
  `order: "joined"`, `joined_after`). `Member::ban`'s answer has the same shape.
- **Host incarnation** (specification §6.3). The host and its database's incarnation are
  saved with the cursors and restored before the hello; a host restored from a backup shows
  another, and the session then drops its cursors and the driver rebuilds every stream from
  a snapshot (channels say `ChannelResync`).
- `Client::create_community_with_keys` replaces `create_community_with_root`: the community
  id now also depends on the recovery key (`community_id(&root, &next_root_hash(&recovery))`).

#### Changed

- Acks go every 16 frames or 15 s after the first unacked one, and every 8 signal-only
  frames (the protocol's new defaults).
- `membership.reject` takes `cooldown_s`, `member.list` `order` and `joined_after`, and a
  report's `reporter_id` may be `null` (through `command` / `command_named` and the raw JS
  `command`). Hosts may answer `RATE_LIMITED` with category `moderation`, and `member.unban`
  with `FORBIDDEN{reason: "hierarchy"}`.
- Rust `Event` has the variant `HostNotDelegated` and `Error` the variants
  `HostAddressNotDelegated` and `VoiceConsent`; `CommunityData` has `unread`,
  `voice_mesh_max` and `voice_policy`; `VoiceOptions` has `consent`.

### zaun-client 0.7.0 (zaun-v0.7.0, 2026-12-06: the `zaun` crate and its JS package, since zaun-v0.6.2)

Built on zaun-host 0.5.0 (zaun-community's `registry` branch at b1e9208: 0.5.0 with the bot
registry) and the simplex-client changes above, and needs zaun-host 0.5.0 or later: `signal.presence` comes as a list, which an older
host does not send (its one-member body is no longer read), and sealed `voice.signal` data is
larger than an older host's 8 192-byte limit. Voice peers must be on this release or later.

#### Added

- `RESYNC_REQUIRED` is handled: hosts now keep channel events 30 days (or the channel's
  retention) and the member stream 30 days or 10 000 events, so a client away longer is told
  its cursor is too old. The driver restarts the stream behind a snapshot (the member cursor
  from its `as_of_member_seq`, a channel's from its `head_seq`; a channel no longer listed is
  dropped) and resumes from there. Before, the cursor stayed where it was and every later
  event on that stream was held as a gap, resumed and refused again. What a channel lost in
  between is only in its history, so Rust `Event::ChannelResync(Channel)` and JS
  `channelResync` (`channel`; raw client: `resync` `{community, channel}`) say to drop what was
  shown of it and page `messages` again.

#### Changed

- **Breaking (Rust):** `Event` has a new variant, `ChannelResync`, so a match that names every
  variant needs it (or `_`).
- **Voice signalling is sealed end to end** (ADR-0018 §6). `voice.signal` `data` is sealed with
  HPKE to the target's key package and signed by this member's key, so the host never reads
  SDP or ICE candidates; a peer's signal must open under its verified key package, and a
  replayed one is dropped silently. A payload is at most 8 192 bytes (12 712 sealed); a
  larger one is not sent (a `warning`). Signals that come before their sender's `voice.joined`
  are kept sealed and opened once its key package is verified. In WebAssembly a signal is
  sealed before it is handed to the host, so each route's counter goes out in order. Older
  clients cannot open these signals, nor send ones this client opens.
- **Deafened peers get no keys.** A peer that is deafened (by itself or a moderator) is
  wrapped no epoch and sent no frame; undeafening puts it into the next epoch. A deafened
  stay installs no peer's keys and does not say it has any. Hosted bots always show
  `self_deaf: true`, so they never hold a member's media keys. `set_self` / JS
  `voice.setSelf(null, false)` undeafens locally before telling the host, so the keys peers
  send for it are kept.
- A peer that is server-muted or has `can_speak: false` is not played: its frames are dropped
  before they are opened, natively and in WebAssembly.
- Native voice tries at most 16 of a peer's candidates per connection (SDP and trickled
  together); the rest are dropped from its SDP.
- `voice.keys` epochs are `u32` on the wire (`voice.keys` command and event).
- `voice.join` is no longer replayed from the host's idempotency record: a retry joins again
  and replaces a live stay.
- `signal.presence` carries a list (`{presences: [{member_id, status, activity?}, …]}`, the
  `presence.list` shape) of the members whose presence changed, at most one list per
  community per 3 s. The cache applies every entry; Rust `Event::PresenceUpdate` and JS
  `presenceUpdate` still come once per member. The old one-member body is not read.
- The wished presence (`set_presence` / JS `setPresence`) is sent again after every welcome,
  not only once the community is ready: a `session.hello` clears the member's status, and it
  shows offline until it is set again. It still waits for the host's 3 s window, which
  outlives the hello. A client that never sets a presence shows offline.
- `index.d.ts`: a bot card's capabilities include `voice` and `dms`, `installed_by` is `null`
  when the host's operator installed the bot, and `interactionReply` says how a slow bot's
  answer arrives.

#### What hosts on this protocol answer differently

Nothing to change in code that already handles the codes; listed so applications do not
read them as faults.

- `message.history`, `attachment.download` and `sync.events` answer `NOT_FOUND`, not
  `FORBIDDEN`, for a channel the member cannot see, as for one that does not exist. A
  `reply_to` naming a message the member cannot read is `NOT_FOUND`. Owner-only commands
  from anyone else are `FORBIDDEN` before their body is checked, and `channel.create` with
  overrides needs `MANAGE_ROLES`.
- `sync.*` may report a floor above `message.history`'s; below it, page `message.history`. In
  a channel whose history is `none`, the floor moves to the head after every hello, and a
  `new` channel without `READ_MESSAGE_HISTORY` starts at its head.
- A replay may carry `message.deleted` for a message this client never saw (at its original
  `message.created` sequence; `messageDelete` with an unknown id), and a `message.created`
  that already shows edited content. `messages.bulk_deleted` from retention has no actor
  (`messageDeleteBulk` already takes none). `retention.max_count` is enforced.
- An invite whose override requires approval says `requires_approval: true`, and
  `membership.requested` from a redemption carries the member's `state` and `admission`.
- A community whose delegation expired answers its commands with `HOST_NOT_AUTHORIZED`, and the
  welcome no longer names it (see Fixed).
- A slow bot's deferral is an ephemeral `interaction.message` (flags 64 | 128); a slow public
  answer comes as a follow-up `message.created`, then `interaction.message` `op: "deleted"`.
  Components in messages and modals always carry an `id`. Repeated option names or modal
  values are `BAD_REQUEST`, as is an edit that changes `EPHEMERAL` (`field: "flags"`); a
  `www.` link or an embed in an ephemeral reply or a reply edit needs `EMBED_LINKS`, and
  mentions in ephemeral replies are honoured. A bot without `dms` cannot write into a DM, and
  bots cannot report.
- `RATE_LIMITED` has the categories `hello`, `profile` and `interactions`; a command repeated
  with the same idempotency key is answered from its record before the membership check.
- A member's live pushes need a command or ack within 5 minutes; the session's keep-alive
  (an ack after 4 minutes of silence, a resume after more than 5) and the `viewing` refresh
  cover it, and `sync.resume_hint` makes it resume. Acks count every fragment and skip
  `signal.*`-only frames, and the ack hold is 100 ms; the text budget stays 13 124.
- A connection that has not bound yet gets one reassembly slot at the host (32 KiB unless
  anyone may create communities there).

#### Fixed

- The root rotation chain a welcome verified is kept in `pair.json` beside the descriptor and
  delegation, and handed back to the session after a restart and to a move's new host. A
  descriptor embeds only its own newest rotation, so a community whose root rotated twice
  could not be verified again after a restart (`ChainIncomplete`). A descriptor update that
  names a new host is now checked against that chain too. An older `pair.json` without it
  still loads and is rewritten with the chain at the next welcome.
- A saved community whose welcome fails verification (an expired delegation, which the host
  then no longer offers, or a pair that does not verify) is no longer dropped with its SimpleX
  connection: its session stops with a `warning` and `Event::Disconnected` / JS `disconnect`,
  and a restart tries again, so it comes back once the owner publishes a new delegation. A
  join or a creation whose welcome fails still gives up its connection.

### zaun-client 0.6.2 (zaun-v0.6.2, 2026-12-06: the `zaun` crate and its JS package, since zaun-v0.6.1)

Nothing new is asked of the host. The fix is in simplex-client, which the `zaun` crate (and
zaun-host 0.4.3) build on.

#### Fixed

- simplex-client: a receive queue no longer stays unsubscribed while its relay session stays up, where nothing
  reached the client on it until the session dropped. A SUB that failed with a temporary error
  (a slow relay's timeout) is sent again after 5 s, doubling to 60 s, instead of only on the
  next `Up`. An `END` on the current session is answered with a new SUB, up to 3 times in 10
  minutes, then again after 10 minutes: one way to get an `END` from a relay after an outage
  (not confirmed) is that it runs this client's own late SUB from a connection the client had
  already given up on. `AgentEvent::End` says whether the agent subscribes again
  (`resubscribing`).

### zaun-client 0.6.1 (zaun-v0.6.1, 2026-12-05: the `zaun` crate and its JS package, since zaun-v0.6.0)

Nothing new is asked of the host: `signal.presence { viewing }` is in zaun-host since 0.3.0.

#### Added

- Typing reaches this client: it can now say which channel it views, and the host forwards
  `signal.typing` only to members viewing that channel (specification §10.5), so until now no
  zaun-client received anyone's typing. JS `channel.view()` and
  `client.setViewing(community, channel | null)` (raw: `client.raw.setViewing(community,
  channel | null)`); Rust `Channel::view` and `Client::set_viewing(community, Option<channel>)`.
  One channel per community; `null` clears it (say it while the page is hidden). The driver
  keeps the latest view per community, sends it alone (`{"viewing": id}` or `{"viewing":
  null}`, outside the 3 s presence window), says it again after every reconnection (the host
  forgets it with the connection) and every 4 minutes while it holds (the host pushes only to
  members active within 5 minutes), and drops it when the community goes. The host never
  tells anyone else what a member views.

### zaun-client 0.6.0 (zaun-v0.6.0, 2026-12-05: the `zaun` crate and its JS package, since zaun-v0.5.0)

Built on the same zaun-community `registry` branch as 0.5.0; nothing new is asked of the host.

#### Added

- Attachments read while they download (WebAssembly: browsers, Node.js, Bun). JS
  `client.raw.openAttachment(community, channel, attachment)` and `attachment.open()` resolve,
  once the first chunk is here and the file's length is the attachment's, with a reader:
  `size`, `read(offset, length, signal?)` (up to `length` bytes, fewer past what is
  downloaded, none at the end), `verified()`, `progress()` and `close()`. Only the chunks a
  read needs are fetched first, then a few past the last read, then the rest in order for the
  whole-file checks, so a video's index at the end of the file is read without the middle. At
  most 16 MiB of chunks are held per reader, one connection each, four readers at once beside
  the ordinary transfers; the host's `attachment.download` permission and limits apply as for
  `download`. A reader also lifts the 64 MiB in-memory limit that whole downloads have.
- simplex-client: `Request::StreamFile { chat, item }` (`ReceiveFile` read while it
  downloads), `xftp::MemStream` (the sans-I/O reader: `read`, `release`, `next_call`,
  `on_answer`, `verdict`), `xftp::{Checked, Failure}`, `crypto::sb_xor_at` (the secretbox
  keystream at any offset), `engine::FileStream` and `wasm::Client::file_stream` (WebAssembly),
  and `Transfers::stream`, which fails at once unless a transfer layer provides it (the
  threads build has none: a streamed download fails with "not available in this build").

#### Integrity

What a read returns is the plaintext of XFTP chunks whose SHA-256 the file description names,
checked before any byte is used. The description comes from the host over the post-quantum
connection, as does the attachment's `sha3_256`; a file server or the network cannot change a
chunk without a SHA-256 second preimage, and XSalsa20 decryption at an offset is a keystream
XOR, so a checked chunk decrypts to exactly what the description's author encrypted. The
whole-file checks (the SHA-512 of the encrypted file, its Poly1305 tag, the declared length,
and the content's SHA3-256 against the attachment's) need every chunk in order; they run as
the chunks arrive, and `verified()` settles with them. Until then, bytes read are bound to the
host's description but not yet to the attachment's hash: a host whose description and
attachment disagree is caught only at the end, when every read after fails with `mismatch`. An
application that must not act on such bytes waits for `verified()` (as `download` does).

#### Changed

- **Breaking (Rust):** `types::Request` has a new variant, `StreamFile`.

### zaun-client 0.5.0 (zaun-v0.5.0, 2026-12-05: the `zaun` crate and its JS package, since zaun-v0.4.0)

Built on the `registry` branch of zaun-community (zaun-host 0.4.1 with bot registries) and on
zaun-registry. Rust code that builds `BotCard`, `bot::Install` or `bot::Update` itself must
add the new `source` field. JS code keeps working unchanged.

#### Added

- Bot registry checks, with the same rules as the registry's own verifier:
  - JS: `verifyCatalog(bytes, signature, pinnedKeys, { now?, seen? })`,
    `verifyHistory(catalogBytes, signature, pinnedKeys, appId, historyBytes, { now? })`,
    `inspectPackage(bytes)` and `registryKeyId(key)`.
  - Rust: the `registry` module.

  A catalog is checked with the pinned key whose id it names. A report gives `ok`,
  `installable`, the registry id, the `seen` state to store against rollbacks, and the
  verified `catalog` (or `history`). Failures are `{ code, message, hint, severity }`
  errors. The JS functions never reject.
- Install and update from a registry: JS `installBot(pkg, { source })` and
  `updateBot(botId, pkg, { source })`, Rust `Community::install_bot_from` and
  `update_bot_from`. They send the registry source `{ catalog, signature, history? }`, which
  the host checks offline with its own keys. Older hosts ignore it.
- `BotCard.source` (`{ kind, registry_id?, registry_name? }`): where the host says a bot came
  from. Show an Official or Community mark only when `registry_id` is a key id the app pins.

#### Changed

- **Breaking (Rust):** `BotCard`, `bot::Install` and `bot::Update` have a new `source` field,
  and `bot::Update` is no longer `Copy`.
- The zaun-community protocol, engine and host move from f92f7fe (host 0.4.0) to the
  `registry` branch. zaun-registry is a new dependency.

### zaun-client 0.4.0 (zaun-v0.4.0, 2026-12-05: the `zaun` crate and its JS package, since zaun-v0.3.0)

Built on zaun-host 0.4.0's protocol (zaun-community f92f7fe).

#### Added

- Mentions on messages, in posts, and helpers to show them: Rust `Message::mentions` /
  `mentions_member` / `mentions_me` / `silent`, `MessageOptions::mention_member` /
  `mention_role` / `mention_everyone` / `mentions` / `mentions_from_content`, and the
  `mention` module; JS `message.mentions` (`MessageMentions`), `mentionsMe`, `silent`,
  `channel.send({ mentions, allowedMentions })`, `userMention`, `roleMention`,
  `everyoneMention`, `parseMentions`, `MentionLimits`. The content alone notifies nobody.
- Edits take mentions: `EditMessage` has the same builders as `MessageOptions`, and JS
  `message.edit({ mentions, allowedMentions })` names them as `send` does (`allowedMentions`
  reads the text the message is left with). An edit that names none sends no `mentions`, and
  the host leaves the message's own; one that names any replaces them all, and an empty set
  clears them. The edited `Message` takes the mentions it sent. Naming anyone needs
  `SEND_MESSAGES` and counts against the mentions rate limit. A 0.3.0 host ignores them.
- JS bots' messages take mentions: `interaction.reply`, `followUp`, `update` and `editReply`
  accept `mentions` and `allowedMentions` as `send` does (Rust bots already set
  `MessageBody::mentions`). On `update` and `editReply` absent keeps the message's mentions
  and any set replaces them; `allowedMentions` reads only the `content` given. `reply`,
  `update` and `followUp` are now async, so a bad body rejects instead of throwing.
- `Event::MessageUpdate::mentions` and JS `messageUpdate`'s `message.mentions`: the mentions
  the host kept when the edit changed them, `None` / `null` when it left them.
- `index.d.ts`: bots' `local_network` capability and a bot card's `config` settings.
- Bot settings (`bot.configure`, zaun-host 0.4.0): `Community::configure_bot(bot, [(key,
  Some(value) | None)])` and `bot_config(bot)` in Rust, `community.configureBot(bot, { key:
  value | null })` and `botConfig(bot)` in JS. Owner only. `null` / `None` clears a key back
  to its default; both answer every value the owner has set, a secret one as `"••••"` (it is
  write-only). The settings themselves (description, default, secret) are on the bot card's
  `config`, which every member can read.

#### Changed

- **Breaking (Rust):** `Event::MessageUpdate` has a new field, `mentions`, so a pattern
  that names every field needs it (or `..`).
- JS `invokeCommand` and `autocomplete` take a slash command's name (`"help"`) as well as a
  command object or id: a string is a known command id, else a name looked up in
  `community.commands`, else an id-shaped string sent as is. A name several bots have, or a
  string that is none of these, now rejects with `bad_argument` before anything is sent (it
  used to go to the host as an id, which refused it).
- zaun-community protocol, engine and host pins move from debb9d7 (host 0.3.0) to f92f7fe
  (host 0.4.0).

#### Fixed

- `mention::parse` ends a tag at the first `>`, `<` or space, as `parseMentions` does.
- Leaving forgets the community. The host sends the leaver no event, so a successful
  `community.leave` (`Community::leave`, JS `community.leave()`, or the command by name) kept
  it in the cache and the store: a restart brought it back as connecting, and joining it again
  failed with `member.key exists`. Now its connection, cache, saved state, member key and pins
  go once the host accepts, and `Event::CommunityDelete` / JS `communityDelete` follows with
  reason `left`, as a kick or ban seen while connected already did.
- A member removed while its client was away hears it on the next session. A host after
  0.4.0 keeps such a connection, welcomes the next hello without the binding, then says
  `member.removed` again; the client now waits for it quietly (no snapshot warnings, no
  disconnect) and forgets the community with the kick or ban reason. An uncorrelated
  `BANNED` on a community's connection, which may come before the welcome, does the same.
  The removal is reported once even when both arrive. A 0.4.0 host still drops such a
  connection, and the community stays unreachable until it is joined again.
- A join of a community this device held before (left before this fix, or removed while
  away) replaces what that membership left (its key, state and dead connection) once the
  host accepts the join. A join of a community connected in this run, or whose root key this
  device holds (its owner's), is refused before anything is sent; a root key is never
  removed.

## [0.7.0] - 2026-12-07

This release is breaking:

- **Store format.** A store opened by 0.7.0 cannot be used by 0.6.x again. Every ratchet is
  stored in two rows from the first start (0.6.x cannot read them), and a queued message is
  stored as its ratchet step and agent message instead of its sealed body (0.6.x cannot read
  those either: messages still queued would not be sent). 0.7.0 reads everything 0.6.x
  stored.
- **API.** New variants in `types::Request` (`UploadFile`, `SendUploaded`, `DeleteUpload`,
  `SendDataBatch`, `ConnectNew`, `ConnectNewIncognito`, `StreamFile`) and `types::Event`
  (`Upload`), so a match that names every variant needs them; new public fields in
  `types::Config` (`keep_received_texts`, `received_texts_per_contact`),
  `agent::client::AgentEvent::End` (`resubscribing`) and `agent::records::{RcvQueue,
  SndQueue}` (the secrets kept in memory), so code that builds them as literals must set
  them. Lower-level types changed too: `agent::records::Batch::ratchet` takes the ratchet
  last stored, `agent::records::PendingSend::body` is a `SendBody`, and the engine's file
  jobs and transfer results have new variants for shared uploads and streams.
- **Texts.** `net::NetError` and `SmpError::Proxy` no longer name the host or port in their
  `Display`.

### Security

- No SEND or ACK leaves before the store state it used (the ratchet step, the queued message,
  the received message) is on disk. With `synchronous = NORMAL` SQLite synced its log only at
  checkpoints, so a power loss or OS crash could take back commits whose commands had already
  gone, and a ratchet could use a message key twice. A thread of its own (`store-sync`) now
  syncs the log (`fdatasync`) after commits, as many engine turns per sync as committed
  meanwhile, and a turn's commands wait until a sync covers its commit; the engine goes on
  meanwhile, and stops taking work while 256 turns wait. A failed sync is not retried: what
  waits is dropped and the engine stops, and a restart sends again from the store. Closing
  waits up to 5 s for the last sync. `synchronous = FULL` gives the same guarantee but syncs
  inside every commit on the engine thread. Measured with `send_bench` on btrfs (an
  `fdatasync` about 10 ms), back-to-back pairs against no sync: a fan-out to 500 offline
  friends 2 470 -> 2 240 messages/s here and 90 with FULL; a fan-out of texts to 100 online
  friends 545 -> 580 (FULL 58); ping-pong 463 -> 425 (FULL 280). Events still reach the application
  before their state is on disk; a store in memory (WebAssembly) has no log to sync.
- `curve25519-dalek` is 5.1.0 (RUSTSEC-2026-0620). The advisory is about its AVX-512 backend,
  which these builds never turn on, but `cargo deny` refuses the old version. The lockfile
  also moves `pin-project-lite` from the yanked 0.2.17 to 0.2.19.
- CI and release workflows pin every action by commit, check out without persisted
  credentials, run with read-only `contents` permission, and install `cargo-deny` through
  `taiki-e/install-action`; Dependabot waits 7 days before proposing a new release.
- Connecting incognito (`connect_incognito`, `connect_new_incognito`) fails with
  `RequestFailed` when no random name can be drawn, instead of connecting with the user's own
  profile.
- The `ClientBuilder::log` sink no longer gets connection or message ids, contact ids or relay
  hosts, so an application can pass its lines on to a shared log. The agent's "still
  sending", "queue has room" and "took its queue" lines, the ratchet-sync lines, a failed file
  transfer and the relay test lines say "a connection", "a relay" and so on, and the error
  kind stays. The text of `net::NetError` and of `SmpError::Proxy` names no host or port
  (their fields still hold them), so neither do the errors and log lines built from them:
  "cannot connect to the server: …", "through a proxy: …". The tunnel's "tunnels are open"
  note names no relay, an unexpected group event is logged by its kind, not its contents, and
  "not a chat relay address" no longer repeats the address.

### Added

- A file put up once and sent to many friends: `Client::upload_file(name, path)`
  (`Request::UploadFile`) puts a file from the data folder on the XFTP servers under the
  caller's name, told as `Event::Upload { name, state: UploadState }`;
  `Client::send_uploaded(chat, name, caption)` (`Request::SendUploaded`) sends it to a friend
  as an ordinary file message with a recipient description of its own, adding recipients on
  the servers with `FADD` when the spare ones run out, so the bytes go up once;
  `Client::delete_upload` (`Request::DeleteUpload`) takes it off the servers. An upload that
  failed, expires within two hours, was another file or that a restart cut short is made
  again. **Breaking:** new variants in `Request` and `Event`, and the new
  `types::model::UploadState`.
- WebAssembly: a Rust layer built into the same module can work with the client without a JS
  round trip (`wasm::Heard`, `wasm::Listener`): `Client::listen` hears the runtime's events
  in order, `send` injects a `Request`, `known_friend` reads the roster, `kv_get`/`kv_put`/
  `kv_delete`/`kv_keys` keep the layer's own rows in the sealed store under a namespace, and
  `files_put`/`files_take`/`files_with` use the runtime's file memory.
- Feature `embedded-js`: the JS class is `SimplexClient` instead of `Client`, for a module
  that embeds this client and exports a `Client` of its own.
- `Client::send_data_batch(friend, tag, items, fallback_text)` (`Request::SendDataBatch`):
  several application-data messages to one contact, in order, packed into one chat JSON batch
  while it fits the PQ message size uncompressed, so they take as few SimpleX messages as fit.
  **Breaking:** a new `Request` variant.
- `Client::connect_new(link)` (`Request::ConnectNew`): a new connection through an invitation
  or an address even when the user is connected through that link already (`connect` only
  reads that one back), for apps that keep one connection per purpose. **Breaking:** a new
  `Request` variant.
- A received file read while it downloads (WebAssembly): `Request::StreamFile { chat, item }`
  is `ReceiveFile` with a random-access reader, `engine::FileStream` from
  `wasm::Client::file_stream(chat, item)`. Only the chunks a read needs are fetched (chunk 0
  first for the length and header, then the read's chunk, a few ahead, then the rest in order
  for the whole-file checks). Every chunk's SHA-256 from the file description is checked
  before any of its bytes is used, and decrypted at its offset (`crypto::sb_xor_at`, the
  secretbox keystream at any offset). The SHA-512, the Poly1305 tag and the declared length
  are checked in order as chunks arrive; a stream can also hold a promised size and SHA3-256
  (`MemStream::expect`, `FileStream::expect`), and a mismatch fails every read. The sans-I/O
  reader is `xftp::MemStream` with `xftp::{Checked, Failure}`. The threads build has no
  stream transfer layer: `StreamFile` fails there with "not available in this build".
  **Breaking:** a new `Request` variant.
- `Client::connect_new_incognito` (`Request::ConnectNewIncognito`): a new connection through an
  invitation or an address, by a random name of its own, so whoever answers two such
  connections (one address, dialled twice) cannot tell they are the same user.
  **Breaking:** a new `Request` variant.
- `ClientBuilder::keep_received_texts(false)`: what friends send in direct chats other than
  files (texts, notices, call lines) still arrives as `Event::Message` but is never written to
  the store, and what was stored before is deleted at `start`. Such an item gets an id no
  stored item will have, but is not in `history`, cannot be replied to, reacted to or
  forwarded by id, and does not count as unread; its edits, deletions and reactions are
  ignored, and one the relay delivers again (after a crash before its acknowledgement) arrives
  again. File offers are always stored. On by default.
- `ClientBuilder::received_texts_per_contact(max)`: while those are kept, at most `max` per
  friend stay. When one more is stored the oldest past the newest `max` are deleted (and
  uncounted when unread), with a deleted file message's file record and local copy, and
  `start` trims every friend's chat the same way, without telling the caller. Files and the
  user's own messages are not counted. No cap by default. **Breaking:** `Config` has the two
  new public fields `keep_received_texts` and `received_texts_per_contact`, so code that
  builds a `Config` literal must set them (`true` and `None` keep the old behaviour).

### Changed

- Application data (`send_data` and the like) is acknowledged without a SimpleX delivery
  receipt: such messages make no chat item, so the receipt marked nothing yet doubled the
  messages on each connection. Ordinary messages keep theirs.
- Fewer round trips over slow relays. The commands one engine turn makes go out in one
  transport block, so a reply is not held back behind another's unacknowledged ACK (a relay
  without `TCP_NODELAY`), and never two on the same queue in one block, since a relay runs a
  block's commands last-first. SENDs go on a second connection to the relay once it is up
  (one queue's messages still go one at a time, so nothing is reordered); its up and down
  events do not touch subscriptions. The client opens its own relay at start.
- Joining: a join through a short address link creates its reply queue while the link is
  read (and deletes it if the link fails or the join is deleted); joining an invitation makes
  the reply queue beside `SKEY`. An address request's ACK waits, at most 2 s, for the answer
  and leaves with it; a request delivered again while its ACK is held is told once.
- New queues and proxies go on a relay of another operator, then another host, at random, as
  simplexmq's `getNextServer` does; two relays per operator are opened ahead.

### Fixed

- A receive queue no longer stays unsubscribed while its relay session stays up, where nothing
  reached the client on it until the session dropped. A SUB that failed with a temporary error
  (a slow relay's timeout) is sent again after 5 s, doubling to 60 s, instead of only on the
  next `Up`. An `END` on the current session is answered with a new SUB, up to 3 times in 10
  minutes, then again after 10 minutes: one way to get an `END` after an outage (not
  confirmed) is that the relay runs this client's own late SUB from a connection the client
  had already given up on. **Breaking:** `AgentEvent::End` has a new field, `resubscribing`.

### Performance

Sending many messages to many connections, as a host fanning an event out to its members,
measured with the new `examples/send_bench` (`scripts/send-bench.sh`: one client, N friends
over a local smp-server, M messages each). At N = 1000, M = 20 on a SQLite store on btrfs, CPU
per message falls from about 1 750 µs to about 820 µs and throughput rises from about 520 to
about 1 800 messages/s. With the friends online (`BENCH_MODE=online`: fan-outs both ways
and ping-pong rounds where every message is a PQ ratchet step), the last three changes
below take ping-pong from about 150 to 400 messages/s and cut the bytes written per message
received by a third. Nothing on the wire changes.

- A message header no longer works out the public half of the ratchet key (an X448
  multiplication, about half of all CPU), and a message's box no longer works out the send
  queue's e2e secret: both are kept in memory beside their keys (`crypto::Memo`).
- A queued message is stored as its ratchet step (message key and encrypted header) and its
  agent message, about 2.5 KB, as 7.1.4 does, instead of the 16 KB sealed body (a 32 KiB row);
  the body is encrypted and sealed for the send queue at each attempt. A retry carries the same
  ratchet message in a new box. Rows stored the old way still send as they are. **Breaking
  (store format):** an older build cannot read the new rows, so after a downgrade the messages
  still queued are not sent. A waiting message's plaintext and message key are now in the
  sealed store until it goes, where only its ciphertext was.
- The engine loop takes up to 16 more waiting requests and network events into a turn, and the
  turn's store writes commit as one SQLite transaction (`Store::begin_group`/`end_group`), each
  write still all or nothing inside it; the turn's commands are sent after the commit, so none
  leaves before the state it moved on is stored. If that commit fails, the turn's commands and
  events are dropped and the engine stops; a restart goes on from the store.
- WAL checkpoints, which copy the log into the database file and sync both, run on a thread of
  their own with their own connection, asked every 250 logged pages, instead of stalling the
  engine's writes every 1000 (rusqlite feature `hooks`). Past 4000 pages the writer copies what
  the thread has not, so the log starts again; it stays near 16 MiB (24 MB seen under load).
  Each SQLite store has one more thread and connection.
- The SMP writer keeps each queue's X25519 authenticator secret for the session instead of a
  curve multiplication per command.
- Receiving no longer works out the receive queue's two X25519 secrets (the relay's layer and
  the sender's box) for every message: they are kept in memory beside the queue's keys, as the
  send side's are, and worked out again if a key is set anew. With 100 friends sending data to
  one client, the engine thread's CPU per received message falls from about 370 to 255 µs and
  the process's from about 600 to 490 µs.
- sntrup761 key pairs, which every PQ ratchet step needs and which take about 10 ms each on a
  build without AVX2, are made ahead on threads of their own (`ratchet-kem`: a quarter of the
  cores, 1 to 4, two pairs waiting per thread, idle once those are made) instead of on the
  engine thread; a step that finds none ready makes its own. With 100 friends answering
  every message (a ratchet step per message), one client goes from about 150 to 405 messages/s
  and its engine thread from about 6 100 to 1 950 µs per message; the same work moves to the
  `ratchet-kem` threads, so the process's CPU per message stays about the same. A fan-out of
  texts whose receipts come back goes from about 215 to 490-555 messages/s. In WebAssembly
  the pairs are still made on the spot. Building with AVX2 (`-C target-cpu=x86-64-v3` or
  `-C target-feature=+avx2`) makes the sntrup761 crate's key generation about 10 times faster
  and decapsulation about 13 times faster, with the same keys from the same seeds.
- A connection's ratchet is stored in two rows: the part every message changes (chain keys,
  counters, skipped keys; about 400 bytes) and the associated data and KEM state (about 5 KB),
  which only a ratchet step changes and which is now written only then. Before, every message
  sent or received rewrote the whole ratchet, an 8 KiB sealed row. Both rows of a change are
  written in the same transaction as the rest of it. With 100 friends, the bytes written per
  message fall by about 18% for a fan-out and by about 33% for messages received, and the
  engine thread's CPU per message by about 5-10%. **Breaking (store format):** a ratchet
  stored in one row (by 0.6.x) is stored in two rows when the store is opened, and 0.6.x
  cannot read the new rows: a store opened by 0.7.0 cannot be used by 0.6.x.

## [0.6.0] - 2026-11-26

This release is breaking: `store::StoreError` implements `From<rusqlite::Error>`, and that
`rusqlite` is now 0.43.

### Security

- The bundled SQLite is 3.54.1, which fixes RUSTSEC-2026-0459 / CVE-2026-119375 (a database
  opened with a crafted `-wal` file of another page size could return uninitialized memory).
  `rusqlite` goes from 0.39 to 0.43 with the `bundled` feature still on, and so
  `libsqlite3-sys` goes from 0.37.0 to 0.40.0. `libsqlite3-sys` declares `links = "sqlite3"`,
  so a build can hold only one version of it: a dependent that uses `rusqlite` or
  `libsqlite3-sys` itself must move to `rusqlite` 0.43 / `libsqlite3-sys` 0.40 too. The
  `cargo deny` ignore for the advisory is gone.

## [0.5.0] - 2026-11-26

These additions are breaking: new variants in public enums and a new field on a public struct.

### Added

- Relay tests, as simplex-chat 7.1.4's `/relay test` (Commands.hs `APITestChatRelay`):
  `Client::test_chat_relay(address) -> RelayTestResult` / `Request::TestChatRelay` (JS
  `testChatRelay`). The address's link is read, joined with a random 32-byte challenge in
  `x.grp.relay.test`, PQ off, and the relay must answer with the challenge signed by the
  address's root key within 40 seconds; the test connection is deleted either way. The
  answer is `types::Event::RelayTest` with `RelayTestResult { address, name, failure }`,
  where `RelayTestFailure { step: RelayTestStep, error }` carries 7.1.4's `relayTestError`
  messages.
- Adding relays to a channel the user owns (Commands.hs `APIAddGroupRelays`):
  `Client::add_channel_relays(group, relays)` / `Request::AddChannelRelays` (JS
  `addChannelRelays`). The new relays go through creation's own invitation, acceptance and
  roster steps, and the link data is published again with every relay that may serve. Once
  the channel has subscribers (`publicMemberCount` over 1, counted as `updatePublicMemberCount`
  does), the relays already serving get a signed `x.grp.relay.new` for each newly active one.
  A subscriber joins a relay an owner's verified `x.grp.relay.new` names (Subscriber.hs
  `xGrpRelayNew`).
- `ChannelRelay::web_domain`: the relay's `RelayCapabilities.webDomain`.
- The owner publishes `publicMemberCount` as `updatePublicMemberCount` counts it (current
  members, the owner among them, less the relays) instead of always 1.
- Docs: why every channel leg is PQ off, traced through 7.1.4 and `fdbcb24d`
  (`ChannelRelay::pq`, README security notes). Relays never replay a post with no text and no
  file, so a channel `send_data` with an empty `fallback_text` reaches only current
  subscribers (`send_data`, `send_signed_data`, README). A record of the live interop run is in
  `docs/channels-live.md`.

### Changed

- **Breaking:** new variants `types::Request::{TestChatRelay, AddChannelRelays}`,
  `types::Event::RelayTest`, `RequestKind::RelayTest` and
  `engine::records::{ConnKind::RelayTest, Lookup::RelayTest}`, and a new field on
  `ChannelRelay`.

## [0.4.0] - 2026-11-26

### Added

- Channels (simplex-chat 7.1.4 `useRelays` groups), owner and subscriber, through official
  chat relays (`simplex-chat --relay`):
  - `Client::set_chat_relays` / `Request::SetChatRelays(Vec<ChatRelay>)` (JS
    `setChatRelays`) names the relays new channels use; only these are ever used.
    `ChatRelay::presets()` lists 7.1.4's preset chat relays, never used by default.
  - `Client::create_channel(name)` / `Request::NewChannel` (JS `createChannel`) makes a
    channel: a root key whose `sha256` is the channel's id, the owner's member key authorised
    by it (`OwnerAuth`), the `/c#` link under it, then each relay invited with a signed
    `x.grp.relay.inv`, its `x.grp.relay.acpt` link checked to name it, the empty roster sent
    and acknowledged, and its link published with LSET. Each relay's status (`RelayStatus`)
    is on `ChatGroup.channel` (`ChannelInfo`, `ChannelRelay`) and every change is told as
    `types::Event::ChannelRelay`.
  - Posts as the channel: text, edits, deletes and `send_data` in a channel go to its relays
    with `asGroup`; `Client::send_signed_data` / `Request::SendSignedData` (JS
    `sendSignedData`) signs them with the owner's member key. A signed body over 15 602 bytes
    is refused before it is sent.
  - `connect` takes a channel's link: the link is read (LGET), its id checked, its owners kept
    with their keys, and each relay joined with a signed `x.member` as `observer`. Posts as
    the channel arrive as `Message`s by `Author::Channel` / `MessageAuthor::Channel`, or as
    `Event::Data { member: None }`, each once however many relays bring it; the relays'
    history replay comes the same way. An observer's post is refused locally
    (`groupUserRole: required role author`). Leaving sends a signed `x.grp.leave`.
  - Signatures follow 7.1.4's channel rules (`groupBindingData`: `(publicGroupId,
    memberId)`; `requiresSignature`).
  - Codec: typed `x.grp.relay.{inv,acpt,test,new,reject,cap}` and `x.grp.roster{,.ack,.request}`,
    `GroupProfile::public_group_profile()`, and the channel types in `chat::channel`.
  - Agent: `lookup_link` (read an address's link data without joining it), `create_channel_link`
    and `set_link_data` (LSET); the in-memory server handles LSET.
- Every channel connection is PQ off (`PQSupportOff`), as 7.1.4 makes them; channels are not
  end-to-end encrypted and relays keep every post. `ChannelRelay::pq` shows each relay
  connection's negotiated state.

### Changed

- **Breaking:** new variants in `chat::ChatEvent` (the relay and roster events, which decoded
  to `Unknown` before), `types::Event`, `types::Request`, `MessageAuthor`, `client::Author`,
  `ChatNotice`, `agent::client::AgentEvent` and the engine's `AgentEvent`; new methods on the
  `AgentPort` trait (`lookup_link`, `create_channel_link`, `set_link_data`); new fields on
  `ChatGroup`, `MemberRecord`, `GroupRecord` and `SettingsRecord`. Stored records still open:
  the agent's connection record has a new format (6) and reads formats 1 to 5.
- A channel link (`/c#`) is joined instead of refused; a relay's own address (`/r#`) is
  still refused.

## [0.3.0] - 2026-11-25

### Added

- Application data. `Request::SendData { chat, tag, json, fallback_text }`
  (`client.send_data`; JS `friend.sendData(tag, data, fallbackText)`, `group.sendData`)
  sends `json` as `x.msg.new` with the content type `tag`. The official apps do not know the
  type and show `fallback_text`, as simplex-chat 7.1.4 does for any `MCUnknown`; a live test
  checks that the official CLI 7.1.4 keeps it as an item with that text. Content types
  registered at start (`ClientBuilder::data_tag`, `Config::data_tags`; JS
  `Client.start({ dataTags })`) arrive as `Event::Data { chat, member, tag, json }` (JS
  `data`) instead of a message. Neither side keeps an item. A tag the apps know or with
  spaces, and data with a `type` or `text` key, are refused. Data under a tag not
  registered still arrives as a message with its fallback text. **Breaking:** `Request`,
  `types::Event` and `client::Event` have new variants and `Config` a new field.
- `Friend.pq` (JS `friend.pq`): whether the connection's ratchet uses the post-quantum KEM
  both ways, as negotiated, not as asked for. It is what the ratchet used for the last
  message sent and the last received (`rcSndKEM`, `rcRcvKEM`), checked after each one as
  simplex-chat 7.1.4 keeps `pqSndEnabled` and `pqRcvEnabled` (`connPQEnabled`), so it is
  false until a message has gone each way and stays false with a peer without PQ. It is read
  from the ratchets at each start too, so friends from before this release are listed right.
  The chat list goes out again when it changes. A live test checks it against the official CLI
  7.1.4. **Breaking:** `Friend` has a new field and the `AgentPort` trait a new method,
  `pq_on`.
- `ClientBuilder::start` takes an exclusive OS file lock (`std::fs::File::try_lock` on
  `chat.db.lock` in the client's folder), held by the engine thread until `close()` returns.
  A second client on the same folder, in this process or another, fails with the new
  `Error::Locked(folder)` instead of writing the same store. **Breaking:** `client::Error`
  has a new variant.
- `ClientBuilder::key_zeroizing(Zeroizing<String>)` takes the store passphrase in a buffer
  that wipes itself, and `Config::key` is now a `Zeroizing<String>`. The client keeps no
  other copy: the engine thread takes the key out of its config and wipes it as soon as the
  store is open (or the open failed), and the wasm client's options wipe theirs once the
  store is open. `ClientBuilder::key(impl Into<String>)` still works; an owned `String` is
  taken and wiped the same way. `Config`'s `Debug` shows the key as `<redacted>`. Not wiped:
  a `&str` the caller passed, the JS string in wasm, and the hashing state Argon2id
  (and HKDF, for a store from before Argon2id) keeps while it runs. **Breaking:**
  `Config::key` is a `Zeroizing<String>`.
- Sends are tied to their outcome. `Client::send`, `reply`, `send_file`, `send_link`,
  `send_live`, `send_data` and `forward` (and the same methods on `Friend`, `Group`, `Chat`
  and `Message`) return a `SendHandle`, and what becomes of the send arrives as
  `client::Event::SendStatus { handle, member, status }`: `Queued { item }` with the
  message it made, or `Refused { code, detail }` at once instead of an unlinked
  `Raw(Failed)`; then `Sent` or `Failed { detail }` for the friend, or for each `member` of
  a group, as the agent reports `SENT` or `MERR`. Underneath, `Request::Tagged { tag,
  request }` wraps any request, and `types::Event::SendStatus { tag, member, status }` (JS
  `sendStatus`) tells its outcome. A file is told once per recipient: `Sent` when the last
  part of their description has gone after the upload (its offer alone is not the file),
  `Failed` when the offer or a part fails, and `Failed` with no member when the upload
  fails or the file is cancelled or deleted first. Tags are kept in memory, so a send still
  going when the client stops is told nothing after the restart. In JS, `send`, `reply`,
  `sendLink`, `sendLive`, `sendData` and `forward` resolve with their tag, `sendFile` goes
  tagged too (its `queued` status names the message it resolves with), and a `sendStatus`
  handler gets `{ tag, member, status, item?, code?, detail? }` (TypeScript
  `SendStatusEvent`), the code named as rejections name it. **Breaking:**
  those methods return `Result<SendHandle>` instead of `Result<()>` (a `send(…)?` used as a
  `match` arm's value needs a `;`), and `Request` and both `Event`s have new variants. In JS
  those sends resolve with a number instead of `undefined`, and a refusal of one other than a
  limit arrives as its `sendStatus` instead of a `raw` `Failed` event.
- `ClientBuilder::roster_deltas(true)` (JS `rosterDeltas: true`): the client tells what
  changed instead of whole chat lists. The new `Event::FriendUpdate` and `Event::GroupUpdate`
  (JS `friendUpdate`, `groupUpdate`) join the adds and removes, and `Raw(Chats)` comes only
  after the new `Client::refresh()` (JS `client.refresh()`) asks for it. `friends()` and
  `groups()` stay current, and `create_group` still resolves. The engine sends only what
  changed too: with the new `Config::roster_deltas` it marks each friend, group and request
  where it is saved or dropped and sends `types::Event::ChatsChanged` with those alone, so a
  change costs the same whatever the roster's size; the first list, a refresh and a change
  to the user's preferences (which every friend shows) are whole. A test checks every list
  the engine suite produces against the marks. Off by default, so nothing changes for a
  client that does not ask. **Breaking:** `client::Event` and `types::Event` have new
  variants and `Config` a new field.
- Documented how a program learns the friends it had before a restart: `client.friends()`
  (and `groups()`) is complete as soon as `ClientBuilder::start` returns, and `FriendAdd`
  is only for friends new since. A test holds the client to it. A `FriendAdd` replay at
  start was not added: it would announce as new what is not, and every program would have to
  tell the two apart.
- A `testing` cargo feature makes the in-memory SMP server and agent test doubles public
  (`agent::testing`: `FakeSmp`, `FakeConnector`, `Node`, …, and the certificate builder
  they use, `smp::testing`) and adds `ClientBuilder::start_in_memory(&server)`, which
  starts a real `Client` (agent, engine and store) on an in-memory server the clients of a
  test share. Downstream crates can run end-to-end tests with no network: such a client
  does not check its relays (`NativeAgent::without_relay_tests`) and uses no XFTP relay, so
  files do not go. CI builds and lints the feature and runs `tests/in_memory.rs`, where two
  clients connect, talk and send application data, and a friend removed right after a
  message gets both, and a client hearing roster deltas gets a friend's change as one.

### Fixed

- Removing a friend (and a group member, and leaving a group) deleted the connection with
  everything still waiting to be sent on it, so the peer never got `x.direct.del` and a
  message sent just before was sometimes lost. `AgentPort::delete` and the agent's `delete`
  take a `wait` flag, which does what `deleteConnectionsAsync` with `waitDelivery` does in
  simplexmq: the receive queue goes at once, so nothing more arrives, and the connection
  stays until what waits on it is delivered or given up, across a restart too, or 2 days
  at most (`connDeleteDeliveryTimeout`). As in simplex-chat 7.1.4, the engine waits only
  after telling the peer: removing a friend once `x.direct.del` went, leaving a group,
  removing a member, and deleting a group as its owner; every other deletion is at once. A
  live test removes a friend right after writing to them and sees the official CLI 7.1.4
  get both the message and the deletion. **Breaking:** `AgentPort::delete` and
  `AgentClient::delete` take the `wait` flag.

## [0.2.0] - 2026-11-25

### Added

- `client.saveChanges()` (JS) and `Store::export_changes` save only the rows written since the
  last save, and `Client.start({snapshot, changes})` and `Store::open_snapshot_with_changes`
  open a snapshot with the changes kept after it. A change costs what it wrote: with 30,000
  messages in wasm, `save()` takes 95 ms for 22.5 MB, and `saveChanges()` after one message
  under 1 ms for 1 KB. Each delta is MAC'd and chained to its snapshot and the delta before
  it; a missing, repeated or reordered one is `StoreError::ChangesDoNotFollow` (JS
  `changes_do_not_follow`), and deltas of an older snapshot are skipped. **Breaking:**
  `StoreError` has this new variant, so an exhaustive `match` on it needs an arm. The README and the
  Node bot example keep a log of changes instead of saving the whole store on every change.
- Disappearing messages, as SimpleX Chat 7.1.4 has them. `Request::SetTimer { chat, ttl }`
  (`friend.set_timer`, `group.set_timer`; JS `friend.setTimer(seconds)`,
  `group.setTimer(seconds)`, `null` for off) offers a friend a timer in the profile they are
  sent, or sets a group's as an owner. Each message then carries its `ttl` and is deleted with
  its file: the user's own counts from sending, a received one from when `MarkRead` reads it.
  A friend's timer is taken over from their profile without an answer, as the official apps
  do, and the conversation gets a `ChatNotice::Timer` whenever the timer that applies changes.
  The timers last across restarts: what came due while the client was off goes at the next
  start. `Friend.timer` and `ChatGroup.timer` give the timer that applies, and
  `ChatMessage.timed` (JS `message.ttl`, `message.expiresAt`) a message's own. **Breaking:**
  `Request`, `RequestKind` and `ChatNotice` have new variants and `ChatMessage`, `Friend` and
  `ChatGroup` new fields.

- Chat preferences, the user's own and per friend, as SimpleX Chat 7.1.4 has them.
  `Request::SetPrefs { friend, prefs }` (`client.set_prefs`, `friend.set_prefs`; JS
  `client.setPrefs({ voice: "no" })`, `friend.setPrefs(...)`) sets full delete, reactions,
  voice, files, calls and the "allow" of disappearing messages to `always`, `yes` or `no`,
  for every friend or over the user's own for one. Each friend whose profile it changes is
  sent the new one (`APIUpdateProfile`, `APISetContactPrefs`). What is on between the user and
  a friend follows both sides (`prefEnabled`; only disappearing messages are symmetric), and
  shows in `Friend.features` (JS `friend.features`); `Friend.prefs` and `ChatProfile.prefs` hold
  what the user set. A voice message from a friend the user does not allow is no longer kept.
  **Breaking:** `Request` and `RequestKind` have new variants, `Friend` and `ChatProfile` new
  fields, and `UserRecord` is no longer `Eq`.

- Group admin, as SimpleX Chat 7.1.4 has it: `Request::SetMemberRole`, `BlockMemberForAll`,
  `RemoveMember` (with or without the member's messages), `DeleteGroup`, `SetGroupProfile`
  (name and description), `SetGroupPrefs` and `Moderate`, with the senders' role checks from
  Commands.hs (`APIMembersRole`, `APIBlockMembersForAll`, `APIRemoveMembers`, `APIDeleteChat`,
  `APIUpdateGroupProfile`, `APIDeleteMemberChatItem`). Rust: `member.set_role`,
  `block_for_all`, `remove`, `group.delete`, `set_profile`, `set_prefs`, `message.moderate`;
  JS the same in camelCase. A role change goes to every current member and the member too; a
  block to the others; a removal to all before the member's connection goes once delivered; an
  invited member's new role goes in their invitation again. Deleting a group removes
  everything kept about it. `GroupMember.role`, `blocked_for_all`, `ChatGroup.role` and
  `description` show the result, and a role change made by anyone now leaves a
  `ChatNotice::MemberRole`. A live test runs all of it against two official CLIs.
  **Breaking:** `Request`, `RequestKind` and `ChatNotice` have new variants, `GroupMember` and
  `ChatGroup` new fields.

- What the user keeps for themselves, as SimpleX Chat 7.1.4 has it: `Request::DeleteForMe`
  (`APIDeleteChatItem` internal), `ClearChat` (`APIClearChat`), `MarkReadUpTo`
  (`APIChatItemsRead`), `SetUnreadMark` (`APIChatUnread`), `SetAlias` (`APISetContactAlias`,
  `APISetGroupAlias`) and `SetMessageTtl` (`APISetChatItemTTL`, `APISetChatTTL`), which
  deletes messages older than a TTL every half hour, for every chat or one, keeping a group's
  last 12 hours. Rust: `message.delete_for_me`, `mark_read_up_to`, `friend.clear`,
  `set_unread_mark`, `set_alias`, `set_message_ttl` (and on `Group`), `client.set_message_ttl`;
  JS the same in camelCase. `Friend.alias`, `item_ttl`, `ChatGroup.alias`, `item_ttl`,
  `ChatPreview.marked_unread` and `ChatProfile.item_ttl` show them, and `Event::Cleared` says a
  chat was cleared. **Breaking:** `Request`, `RequestKind` and `Event` have new variants, and
  `Friend`, `ChatGroup`, `ChatPreview` and `ChatProfile` new fields.

- Voice messages: `FileKind::Voice` (JS `"voice"`) sends `MCVoice` with its length, refused
  where the friend or the group does not allow the user's voice messages (Commands.hs
  `featureAllowed SCFVoice forUser`, Internal.hs `prohibitedGroupContent`). Received ones show
  as `MessageBody::Voice(Media)` with their `duration` instead of a plain file. JS `sendFile`
  takes `{ caption, duration, preview }` as a fourth argument, which it could not send before.
  **Breaking:** `MessageBody::Voice` holds a `Media` instead of `secs` and `wave`, and
  `FileKind` has a new variant.

- Link previews: `Request::SendLink { chat, text, preview, reply_to }` (`client.send_link`;
  JS `friend.sendLink(text, { uri, title, description, image })`) sends `MCLink`, and a
  received link's preview is kept in `ChatMessage.link` (JS `message.link`) instead of being
  dropped; group history keeps it too. **Breaking:** `Request` has a new variant and
  `ChatMessage` a new field.

- Forwarding: `Request::Forward { from, item, to }` (`friend.forward(&message)`,
  `group.forward`; JS the same) sends a message to another chat as the user's own with
  `forward: true` (`APIForwardChatItems`, `mcForward`): text and link previews as they are, a
  file again when it is here, else its caption. A received forward shows in
  `ChatMessage.forwarded` (JS `message.forwarded`). **Breaking:** `Request` has a new variant,
  `ChatMessage` a new field, and the engine's `send_file` takes a `FileMeta`.

- Live messages, written as the other side watches: `Request::SendLive` and `UpdateLive { done }`
  (`friend.send_live`, `message.update_live`; JS `sendLive`, `updateLive`) send `live: true`
  until done (`APISendMessages` live, `APIUpdateChatItem`). Received ones show in
  `ChatMessage.live`, and their updates are not marked edited (`edited = itemLive /= Just
  True`). A disappearing live message counts from when it is done. An edit now carries the
  message's timer, as upstream's does. **Breaking:** `Request` has new variants and
  `ChatMessage` a new field.

- Direct chats with group members: `Request::ContactMember { group, member, text }`
  (`member.contact`; JS the same) makes a one-time invitation and sends it with `text` over the
  member's group connection in `x.grp.direct.inv` (`APICreateMemberContact`,
  `APISendMemberContactInvitation`), where the group allows the user direct messages. The member
  shows as a friend, connecting, until they accept. **Breaking:** `Request` has a new variant.

- "Fix connection": `Request::SyncRatchet { chat, member, force }` (`friend.fix_connection`,
  `member.fix_connection`; JS `fixConnection`) starts a ratchet re-sync with a friend or a group
  member, with `force` even while the connection works (`APISyncContactRatchet`,
  `APISyncGroupMemberRatchet`). The engine already started one by itself when a connection
  needed it. The agent port's `synchronize_ratchet` takes `force`. **Breaking:** `Request` has a
  new variant and `AgentPort::synchronize_ratchet` a new argument.

- Address settings: `Request::SetAddressSettings { auto_accept, auto_reply }`
  (`client.set_address_settings`; JS `setAddressSettings({ autoAccept, autoReply })`) accepts
  requests to the address as they come and sends the auto-reply to each friend made through it
  once connected, however the request was accepted (`APISetAddressSettings`, Subscriber.hs
  `autoAccept`, `sendAutoReply`).
  `Request::ShareAddress(on)` (JS `shareAddress`) shows the address in the profile every
  friend gets (`APISetProfileAddress`), and deleting the address takes it out. A friend's shown
  address is in `Friend.address`; the settings in `ChatProfile`. **Breaking:** `Request` has
  new variants, `Friend` and `ChatProfile` new fields, and `UserRecord` and `AddressRecord` new
  fields.

- Incognito: `Request::CreateIncognitoInvite`, `ConnectIncognito(link)` and
  `AcceptIncognito(request)` (`client.create_incognito_invite`, `connect_incognito`,
  `request.accept_incognito`; JS `createInvite({ incognito: true })`,
  `connect(link, { incognito: true })`, `request.acceptIncognito()`) make a friend who knows
  the user only by a random name from upstream's word lists (`generateRandomProfile`), with
  the default preferences and no picture, in the invitation's link data, the handshake and
  every later profile. `Friend.incognito` holds the name. A retried invitation stays incognito.
  Joining a group through an incognito friend, inviting one into a group, and connecting to a
  group link incognito are refused, as none of them could keep the user's profile out
  (`CEContactIncognitoCantInvite`); an incognito friend is judged against the default
  preferences, as they were sent (`mergeUserChatPrefs'`). **Breaking:** `Request` has new variants and
  `Friend` a new field; JS `createInvite` and `connect` take an optional options argument.

### Fixed

- The profile sent to friends said disappearing messages were allowed, so an official app
  offered its user a timer, but this client kept their messages for good. The timer is now
  kept. A profile change now goes to each friend with their own timer in it, so renaming no
  longer turns a friend's timer off.

### Changed

- Through the tunnel, the TLS ClientHello goes out right behind the tunnel hello instead of
  waiting for `{"ok":true}`, so connecting to a relay or file server takes one round trip
  less. The relay's bytes are still refused until the tunnel says yes.
- File uploads in wasm keep up to 768 KiB unacknowledged instead of 256 KiB. The pinned XFTP
  server grants about 1 MiB, so an upload moves three times as much per round trip.
- Tunnel Worker: it looks the relay's name up while the per-IP counter decides, rather than
  after. A refused tunnel still reads `rate_limited` or `too_many_tunnels`, and now costs a
  DNS lookup too.
- The JS packages are built with a `wasm-release` profile (fat LTO, one codegen unit) and
  `wasm-opt -O3`: the module shrinks from 5.1 MB to 3.3 MB (1.5 MB to 1.3 MB gzipped),
  Ed25519 signing and verifying get about 10% faster, and Ed448 key generation about 25%.
  `scripts/build-js.sh` skips `wasm-opt` with a warning when binaryen is missing, except
  under `REQUIRE_WASM_OPT`, which CI and the release set.
- The SQLite store goes through rusqlite instead of ormlite (sqlx) on a private tokio runtime.
  A sealed write takes about 20 µs instead of 80 µs and a read about 6 µs instead of 26 µs.
  tokio, sqlx and rustls leave the native build: 156 crates in the lock file instead of 275,
  and the stripped echo bot shrinks from 8.9 MB to 7.8 MB. Store files and their settings are
  unchanged (WAL, `synchronous = NORMAL`, `secure_delete`, `foreign_keys`, a 5 s busy timeout).
- A whole snapshot of a memory store is encoded from its rows in place instead of from a copy
  of them: at 50,000 rows (30 MB) natively it takes 36 ms instead of 66 ms.

## [0.1.0] - 2026-11-24

### Security

- The HPACK integer decoder refuses a sixth continuation byte before shifting, so a 32-bit
  (wasm) build no longer shifts past its word size on a hostile header block.
- The HTTP/2 frame reader drops taken bytes once per read instead of once per frame, so a
  server that sends many tiny frames costs linear time, not quadratic.
- Tunnel Worker: a lease renewal that reaches the per-IP counter after the tunnel's release no
  longer takes the slot back for up to 30 minutes.
- A snapshot whose item or id counter is at its maximum is refused as damaged when the counter
  would move, instead of panicking (debug) or wrapping to a negative id (release).
- **Breaking:** the store key is required: `ClientBuilder::start` fails without `.key(…)`
  (it used to default to an empty key that anyone could open), and JS `Client.start` refuses
  an empty `key`. A new store derives its key with Argon2id (19 MiB, 2 passes, 1 lane) over
  the passphrase and a random per-store salt kept in its `kdf` meta row, instead of one
  unsalted HKDF. Stores made before still open with their old key and are not upgraded.
- Snapshots are authenticated as a whole: format 2 ends with an HMAC over every byte, so a
  changed, deleted or rolled-back row or a rewound counter is refused on open. The id counters
  are checked against a sealed copy in both backends, which a store from before gets on its
  first open, and SQLite overwrites deleted rows (`secure_delete`). In SQLite, putting back an
  older sealed row is still not detected.
- **Breaking (tunnel Worker):** it is no longer an open TCP proxy by default. Without
  `ALLOWED_HOSTS` it reaches only the preset SimpleX SMP and XFTP relays; `ALLOWED_HOSTS` adds
  hosts and `ALLOWED_HOSTS=*` allows any public host. Every record the client sends before the
  relay's first encrypted record is checked (a second ClientHello after a HelloRetryRequest
  too), the relay must answer in TLS records, and the per-IP limits fail closed when the
  counter or the rate limiter errors.
- A blocking TLS read that fails for any reason but a timeout now fails every later read and
  write too, as the sans-I/O client already did; a retry could otherwise skip a forged record.
- TLS refuses handshake messages that span a key change (RFC 8446 section 5.1): the encrypted
  server flight sent unencrypted in the ServerHello record, anything after the server Finished
  in its record, and anything after a KeyUpdate in its record.
- Stricter TLS 1.3 checks: the ServerHello must carry `supported_versions` = TLS 1.3, an
  extension type may appear once, EncryptedExtensions may only answer what the ClientHello
  offered, a CertificateRequest must carry `signature_algorithms`, records over the plaintext
  limit are refused with `record_overflow`, and a record sequence number never wraps.
- The blocking SMP connect (TCP, TLS and the SMP handshake) ends with `SmpError::Timeout` at
  `ConnConfig::connect_timeout`, then the next host is tried; the timeout used to bound each
  socket read, so a server dripping a byte now and then held a connect forever. Blocking XFTP
  connects bound TCP and TLS by the connect timeout and the handshake by one per request.
- Server certificates must be valid now: `verify_server_chain` checks every certificate's
  notBefore and notAfter (no skew allowance, as upstream), in SMP connects, PKEY and XFTP. The
  time comes from the new `ConnConfig::wall_clock` and `xftp::ClientConfig::wall_clock`
  (default `smp::system_wall_clock`); `verify_server_chain` and `HandshakeConfig` take it too.
- SMP and XFTP connects check the server's pinned identity inside the TLS handshake, before the
  client Finished, as upstream does; new `TlsStream::connect_pinned`, `TlsClient::start_pinned`,
  `tls::Pin` and `TlsError::Identity`.
- The tunnel pool redials at once after a `1000 lifetime` close only when the session was up
  and the tunnel lived an hour; earlier ones wait out the back-off, so a hostile tunnel cannot
  force a reconnect loop.
- A forwarded command's answer (PRES) under the command's own nonce is refused as the proxy's
  error before it is opened; it could only be the proxy reflecting the client's own PFWD body.
- A relay can no longer replace a connection's per-queue key through a message header to force
  a ratchet re-sync: once set, the stored key is always used, as simplexmq does.
- A message that fails to decrypt no longer advances or saves the ratchet, so a tampered copy
  can't destroy the key the genuine message needs.
- Ed25519 signatures are checked with `verify_strict`.
- Ratchet and agent secrets are wiped from memory after encoding and loading.
- Envelopes above the supported client versions are refused, and invitation short links get
  the same server check as addresses.

### Added

- `simplex_client::limits`: every limit and rule of the official SimpleX Chat 7.1.4 client in
  one module, each with its upstream source (reactions, file sizes, message size, mentions,
  names, bio, pictures, edit and delete windows, group roles), and `limits::check` for a
  request.
- The engine refuses what breaks them before sending, with new codes: `ReactionNotAllowed`,
  `FileTooLarge`, `TextTooLong`, `TooManyMentions`, `InvalidName`, `NotAllowed` and
  `PictureTooLarge` (`SX-CHT-018` to `024`); JS rejects with `reaction_not_allowed`,
  `file_too_large`, `text_too_long`, `too_many_mentions`, `invalid_name`, `not_allowed` and
  `picture_too_large`. `Client::request` fails at once for the rules that need no lookup.
- Display and group names are checked as upstream's `mkValidName` does, at most 50
  characters; a changed bio is at most 160 bytes; a new store's name is checked at start.
- A friend's fourth reaction on a message, or one on a message without content, is ignored.

- File transfers in the wasm build (browser, Node.js and Bun): `friend.sendFile`,
  `group.sendFile`, `message.download()` and the `fileProgress` event, over a sans-I/O XFTP
  session on a sans-I/O HTTP/2 client.
- Private message routing (SMP proxying, `PRXY`/`PFWD`) with the chat's defaults; set it with
  `ClientBuilder::private_routing` / `allow_direct`, or `privateRouting` / `allowDirect` in JS.
- Initial extraction from the author's app, ported from simplex-chat v7.1.4 and simplexmq
  commit `fdbcb24d`.
- Protocol stack: SMP queues, the agent's double ratchet with the post-quantum KEM, chat
  messages, contacts, groups, XFTP files and calls.
- Low-level public modules: `smp`, `agent`, `ratchet`, `chat`, `crypto`, `xftp`, `tls`, `h2`,
  `encoding`, `store`, `engine`, `types`.
- High-level `Client` with a builder, an event stream and request methods (`native` feature,
  on by default).
- `wasm` feature: the pure protocol core and small wasm-bindgen bindings for
  `wasm32-unknown-unknown`.
- The full client on `wasm32-unknown-unknown`: a JS `Client` (`Client.start`, named events,
  Promise-returning calls) on a single-threaded runtime, reaching relays through a WebSocket
  byte tunnel with TLS inside wasm; `examples/browser` is a minimal chat page.
- The same build on Node.js 22+ and Bun, over direct TCP with no tunnel; a `simplex-client` npm
  package (built by `scripts/build-js.sh`, not published) and `examples/node/bot.mjs`.
- `store`: an in-memory backend beside SQLite, and `export_snapshot`/`open_snapshot` for a
  sealed, versioned snapshot of either.
- CI for formatting, clippy, tests, wasm, MSRV 1.95, cargo-deny and docs.
- Files in the wasm build, in browsers, Node.js and Bun: `friend.sendFile(bytes, name)`,
  `group.sendFile(bytes, name)`, `message.download()` resolving with `{name, bytes}`, and a
  `fileProgress` event. Transfers run in memory, up to `setFileLimit` bytes (64 MiB unless
  set), over the tunnel or TCP.
- `h2::H2Client` and `xftp::XftpSession`: sans-I/O HTTP/2 and XFTP, driven by bytes in and out.
- `Event::Offline(true)` at a start without a network, from the first relay check, and
  `Offline(false)` once a relay answers again.
- Private message routing: messages, confirmations, SKEY, LKEY and LGET for someone else's
  relay go through one of our own relays (`PRXY`/`PFWD`), so that relay never sees our IP
  address. `Config::proxy_mode` and `Config::proxy_fallback` choose when; they default to the
  chat's `unknown` (proxy unless the relay is one of ours) and `protected` (never fall back to
  a direct connection, as this client has no SOCKS or onion transport). `AgentConfig` has the
  same settings, defaulting to the agent's `never`.
- The preset relays in use are checked like own relays when the config names none.
- Chat notices for a peer's address switch and for ratchet re-syncs
  (`ChatNotice::AddressSwitch`, `ChatNotice::RatchetSync`).
- The JS package runs on Bun too; CI runs the JS tests on Node.js and Bun.
- Objects to act on: `Message` (`reply`, `react`, `edit`, `delete`, `author`, `chat`),
  `FriendRequest` (`accept`, `reject`), `Friend` (`send`, `remove`, `history`, `show_code`),
  `Group` (`send`, `add_member`, `leave`, `members`), `GroupInvite` and `Member`, in Rust and
  in JS. The client keeps the chat list: `friend(id)`, `friends()`, `groups()`, and
  `create_group` returns the new `Group` (JS: `client.friends`, `client.groups`,
  `createGroup`).

### Changed

- `Ratchet::decrypt` no longer advances on failure; `MsgEncryptKey::encrypt_msg` takes `self`.
- JS rejections carry a snake-case `code` everywhere (`no_connection` instead of
  `SX-CHT-004`); a file over the memory limit rejects with `file_too_large`, not `too_large`.
- JS calls that queue a request (`send`, `react`, `edit`, `delete`, …) now reject when the
  request breaks a limit, instead of resolving.
- `setFileLimit` never goes above 1 GiB, the official client's file limit.
- A message whose JSON is over 15 602 bytes is refused even when it would compress to fit,
  as upstream refuses it.
- `types::REACTION_EMOJI` is `limits::REACTIONS`, a slice; `chat::reaction::REACTION_EMOJI` is
  gone.
- **Breaking:** `simplex_client::Event` is now the high-level event: `Ready`, `Message`,
  `MessageUpdate`, `Request`, `FriendAdd`, `FriendRemove`, `GroupAdd`, `GroupRemove`,
  `GroupInvite`, `MemberAdd`, `Offline` and `Raw` for the rest. The engine's events stay at
  `simplex_client::types::Event`. `simplex_client::Friend` and `FriendRequest` are now the
  objects; the chat list's records are `types::model::Friend` and `FriendRequest`. A
  wasm-only build has no root `Event`; use `types::Event`.
- **Breaking (JS):** events carry objects and are named `ready`, `message`, `messageUpdate`,
  `request`, `friendAdd`, `friendRemove`, `groupAdd`, `groupRemove`, `groupInvite`,
  `memberAdd`, `offline`, `online`, `change` and `raw` (was `event`); `chats` is gone. The
  client's id-taking methods (`send`, `reply`, `accept`, `members`, …) moved onto the
  objects, every method returns a Promise, `profile()` is the `user` getter, and `once` is new.

### Fixed

- A repeated `x.grp.inv` with the same link updates the group only while the user has not
  joined yet, and only from the friend who invited. 7.1.4 rewrites the user's member id, role
  and the group profile even after joining.
- At most 50 joins through a group's link wait for their connection; past that the oldest is
  dropped with its connection. 7.1.4 accepts group link requests without limit, each with a
  member, a connection and server queues.
- `x.grp.link.acpt` acts only on a member waiting for approval or review. 7.1.4 takes any
  member, so a moderator could demote an owner or bring a removed member back; such a message
  is now ignored.
- A moderator's "block for all" (`x.grp.mem.restrict`) is applied, as `xGrpMemRestrict` does:
  the member is kept as `blocked_by_admin`, shown as `blocked` in the member list, their
  messages are collapsed and never unread, their mentions are dropped, their pictures are not
  fetched by themselves and their items stay out of the history a host sends. A
  `ChatNotice::MemberBlocked` item tells it, and an unblock undoes it. The user's own unblock
  does not. `x.grp.mem.intro` carries the block both ways (`memberRestrictions`), so a member
  who joins later learns of it.
- A friend's deletion of its own message is taken only if the relay took it within 78 hours
  of the message (`limits::RCV_DELETE_WINDOW_MS`, Subscriber.hs `rcvItemDeletable`); a later
  one is ignored. `AgentEvent::Msg` carries the relay's time (`broker_ts`) for it.
- A message that skips, repeats or breaks the chain before it (`MsgIntegrity`) now shows a
  `ChatNotice::Integrity` item before it, as simplex-chat's `CIRcvIntegrityError` does: "skipped
  message ID", "unexpected message ID", "incorrect message hash", "duplicate message ID". A
  receipt whose hash differs shows the message as `Delivery::DeliveredBadHash`; in a group, one
  such receipt wins over the good ones. A message that does not decrypt shows a
  `ChatNotice::DecryptionError` (header, too many skipped, earlier message, other), and the
  same error again counts on that notice, as `CIRcvDecryptionError` does. A blocked friend's
  chat gets neither. Engine records are format 2 now; format 1 still reads.
- A forward's time with a year past 9999, or a date out of range, no longer overflows (a
  panic in debug builds, a wrapped time in release): the JSON `x.grp.msg.forward` is refused,
  as Aeson refuses it, and a binary forward takes the time it arrived.
- A received file description that is a redirect is refused, on native and in memory, as
  simplex-chat 7.1.4 does ("redirect not allowed"): its inner description could send the
  download to servers the user never approved. The file shows as failed. This client never
  sends redirects in chat, as 7.1.4 does not.
- `DownloadParams::max_size` (breaking): a native download fetches no more encrypted bytes than
  the offer allows (`min(size, 5 GiB) + 10 MiB`), so a file offered as small cannot fill the
  disk. `MemDownload::progress` now returns the pair itself.
- A file description nested more than eight levels deep, or longer than its replica limit
  allows, is refused before parsing recurses. A line of dashes in a description used to
  overflow the stack and abort the process, with no click needed for pictures.
- Connections agreed at agent version 7 move to version 8 once both sides speak it: every
  message offers the highest agent version (`AgentConfig::agent_versions`), and a higher one
  from the peer raises the stored version, as simplexmq's `updateConnVersion` does. A queue
  switch started the v7 way still ends the v7 way.
- A group member's chat version range follows each JSON message they send, not only the
  handshake (`updateMemberChatVRange`).

[Unreleased]: https://github.com/abdulrahman1s/simplex-client/compare/v0.7.0...HEAD
[0.7.0]: https://github.com/abdulrahman1s/simplex-client/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/abdulrahman1s/simplex-client/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/abdulrahman1s/simplex-client/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/abdulrahman1s/simplex-client/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/abdulrahman1s/simplex-client/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/abdulrahman1s/simplex-client/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/abdulrahman1s/simplex-client/releases/tag/v0.1.0
