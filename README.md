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
| Structure | `create_channel`, `delete_channel`, `create_role`, `delete_role`, `create_invite` |
| Members | `fetch_members`, `set_roles`, `kick`, `ban`, `timeout` |
| Permissions | `community.can(member, channel, bits)` and `community.permissions(...)` |
| Anything else | `command(...)` sends any of the protocol's 60 commands, typed |

Events arrive from `events()` (blocking) or `next_event(timeout)`:

- `Ready`: a community is connected and its cache is loaded.
- `Message`: a new message.
- `Update`: any other change.
- `Removed`: you were kicked, banned, or you left.
- `Disconnected`, `Offline` and `Warning`: connection problems and things safely ignored.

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
cargo test -p zaun-client                 # unit tests: cache, permissions, store, budget
export ZAUN_LIVE_SMP=smp://<fp>@127.0.0.1:<port>   # a local smp-server only
cargo test -p zaun-client --test live -- --ignored
```

The live test starts a real `zaun-host` and two clients on a local relay. It runs through
create, invite, join, post, reply, history, roles, a restart and a kick.

## Status

This is the first version, and the API may still change.

Not done yet:

- joining two communities that live on the same host;
- attachments and voice;
- keeping the host's anti-rollback state across restarts.

Unofficial and unaudited: it is not affiliated with SimpleX Chat Ltd, and it has not had a
security review.

## Licence

AGPL-3.0-only. See `LICENSE`.
