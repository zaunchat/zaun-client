# zaun-client

**Build Zaun apps and bots in Rust, like discord.js but for Zaun.** Join a community, read and
post messages, manage channels and roles, and moderate, all over private, post-quantum
[SimpleX](https://simplex.chat) connections, with no accounts and no central server.

```rust
use zaun_client::{Client, Event};

let zaun = Client::builder("./bot").name("Ping bot").key("store passphrase").start()?;
zaun.join("zaun://join/…", "Ping bot")?; // only the first time; later runs reconnect

for event in zaun.events() {
    if let Event::Message(m) = event {
        if m.content == "!ping" {
            zaun.reply(m.community, m.channel, m.id, "pong")?;
        }
    }
}
```

## What is Zaun?

A Zaun community is run by a small program, [`zaun-host`](https://github.com/zaunchat/zaun-community),
that the owner runs on a PC, a VPS or a Raspberry Pi. It works like a Discord server: it has
channels, roles, permissions, invites, bans and history. `zaun-client` is the other side: it
lets your app or bot talk to that host.

```
   your app or bot                                     the community's host
  ┌──────────────────┐   SimpleX, post-quantum,      ┌──────────────────┐
  │   zaun-client    │ ◀──── end-to-end encrypted ──▶ │    zaun-host     │
  │  cache · events  │     (through relay servers)   │ roles · channels │
  └──────────────────┘                               │ history · bans   │
                                                     └──────────────────┘
```

## How it works

1. **Connect.** `join` takes an invite link (`zaun://join/…`). The link holds the host's
   SimpleX address and the invite secret. The client opens a SimpleX connection to the host
   and refuses it unless it is post-quantum.
2. **Verify the host.** The host proves who it is with a signature the community's owner
   made. A fake host can't pretend to be the community.
3. **Become a member.** The client makes a member key, a hybrid of ML-DSA-65 and Ed25519 that
   stays safe against quantum computers, and registers it with the invite.
4. **Load the cache.** The client downloads the community (profile, roles and channels) and
   keeps it current from the host's events. Reading the cache needs no network round trip.
5. **Stay in sync.** Every message and change is numbered. After a restart or a dropped
   connection the client asks for everything it missed, and nothing gets lost or doubled.

Keys and state are saved under `<dir>/zaun/`. The key files have mode `0600` and the state
file holds no secrets, so a restarted client reconnects on its own.

## What you can do

| Area | Calls |
|---|---|
| Communities | `join`, `create_community`, `leave`, `communities`, `community` (the cache) |
| Messages | `send_message`, `reply`, `edit_message`, `delete_message`, `react`, `unreact`, `history` |
| Attachments | `upload`, `send_with_attachments`, `download` |
| Structure | `create_channel`, `delete_channel`, `create_role`, `delete_role`, `create_invite` |
| Members | `fetch_members`, `set_roles`, `kick`, `ban`, `timeout` |
| Moving hosts | `hand_off` (owner), `follow`; members follow a hand-off by themselves |
| Voice | `join_voice` (a `VoiceSession`: `send_audio`, `set_self`, `leave`), `moderate_voice` |
| Permissions | `community.can(member, channel, bits)` and `community.permissions(...)` |
| Anything else | `command(...)` sends any of the protocol's 69 commands, typed |

Events arrive from `events()` (blocking) or `next_event(timeout)`:

- `Ready`: a community is connected and its cache is loaded.
- `Message`: a new message.
- `Update`: any other change.
- `Removed`: you were kicked, banned, or you left.
- `Moving`, `Moved` and `MoveRefused`: the owner moved the community to a new host; the
  client reconnects there with the same member id and carries on from its own cursors.
- `Disconnected`, `Offline` and `Warning`: connection problems and things safely ignored.

**Attachments** travel as SimpleX files over the same post-quantum connection; XFTP
encrypts each one with a fresh key that only travels inside that connection. `upload`
returns once the host has checked and stored the file, and `download` checks the size and
SHA3-256 before it saves anything:

```rust
let photo = zaun.upload(community, channel, "cat.png")?;
zaun.send_with_attachments(community, channel, "my cat", &[photo])?;

// on the other side, from an Event::Message
let saved = zaun.download(m.community, m.channel, &m.attachments[0], "./downloads")?;
```

With your own SMP relay, add an XFTP relay too (`.relay("xftp://…")`), or there is no file
server to carry the bytes.

**Voice** is a mesh of WebRTC connections (str0m), one per other participant, and every
frame is end-to-end encrypted on top of WebRTC's own encryption. Each sender seals its Opus
frames with SFrame (RFC 9605) under a key that only reaches the others wrapped with X-Wing,
a post-quantum hybrid, and signed with its member key. Keys change whenever someone joins or
leaves. The host relays signalling and keys and never sees audio. Your app encodes and plays
the Opus frames; zaun-client does not touch sound devices:

```rust
let voice = zaun.join_voice(community, lounge, VoiceOptions { allow_direct: true, ..Default::default() })?;
voice.send_audio(&opus_frame);                       // 20 ms frames
if let Some(VoiceEvent::Audio { member, frame }) = voice.next_event(timeout) { play(member, &frame) }
```

Direct connections show your IP address to the other participants, so a join is refused
unless you set `allow_direct`. Hosts that list a TURN relay ask for relayed media, which this
client can't do yet.

A member's key is pinned the first time the client sees it; if a host later lists another key for that member, the participant is skipped with `VoiceEvent::KeyChanged`, and `member_key_fingerprint` gives people something to compare out of band.

**Permissions are a preview.** `can` uses the same resolver as the host, applied to the
cache. Use it to hide buttons a member can't use. The host always has the final say: the cache
doesn't see lockdowns or newcomer rules.

## Run the example bot

```sh
ZAUN_BOT_KEY='a store passphrase' \
  cargo run -p zaun-client --example ping_bot -- ./bot 'zaun://join/…'
```

It answers `!ping`, `!members` and `!can`. By default it uses the official SimpleX servers;
add `.relay("smp://…")` to the builder to use your own.

## Repository layout

This repository is a fork of
[`simplex-client`](https://github.com/abdulrahman1s/simplex-client), a SimpleX client written
in pure Rust.

- **The root crate** is simplex-client, unchanged. It provides the connections, encryption,
  relays and store. Its own documentation is in the
  [upstream README](https://github.com/abdulrahman1s/simplex-client#readme).
- **`zaun/`** is the `zaun-client` crate, built on top of it and on the
  [Zaun protocol crate](https://github.com/zaunchat/zaun-community).

## Tests

```sh
cargo test -p zaun-client                 # unit tests: cache, permissions, store, files
export ZAUN_LIVE_SMP=smp://<fp>@127.0.0.1:<port>   # a local smp-server only
cargo test -p zaun-client --test live -- --ignored
cargo test -p zaun-client --test live_voice -- --ignored   # three members in a voice channel
```

The live tests start a real `zaun-host` and two clients on a local relay. They run through
create, invite, join, post, reply, history, roles, a restart and a kick, and, with a local
`xftp-server` (`ZAUN_LIVE_XFTP=xftp://<fp>@127.0.0.1:<port>`), an attachment uploaded,
posted, downloaded byte for byte and removed with its message.

## Status

This is the first version, and the API may still change.

Not done yet:

- joining two communities that live on the same host;
- voice through TURN relays (direct connections only for now).

Unofficial and unaudited: it is not affiliated with SimpleX Chat Ltd, and it has not had a
security review.

## Licence

AGPL-3.0-only. See `LICENSE`.
