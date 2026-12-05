# zaun-client

**Build Zaun apps and bots in Rust, like discord.js but for Zaun.** Join a community, read and
post messages, manage channels and roles, and moderate, all over private, post-quantum
[SimpleX](https://simplex.chat) connections, with no accounts and no central server.

```rust
use zaun_client::{Client, Event};

let client = Client::builder("./bot").name("Ping bot").key("store passphrase").start()?;
client.join("zaun://join/…", "Ping bot")?; // only the first time; later runs reconnect

for event in client.events() {
    if let Event::MessageCreate(message) = event {
        if message.content() == "!ping" {
            message.reply("pong")?;
        }
    }
}
```

The same API runs in browsers, Node.js and Bun, compiled to WebAssembly (`zaun/js`):

```js
import { Client, EmbedBuilder } from "zaun-client";

const client = await Client.start({ name: "Ping bot", key: "store passphrase" });
client.on("messageCreate", async (message) => {
  if (message.content === "!ping") {
    await message.reply({ embeds: [new EmbedBuilder().setTitle("pong").setColor(0x3366ff)] });
  }
});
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

Everything is an object that acts for itself, as in discord.js:

| Object | What it does |
|---|---|
| `Client` | `join`, `create_community`, `communities`, `community`, `events`, `command` (any of the protocol's commands, typed) |
| `Community` | `channels`, `members`, `fetch_members`, `roles`, `create_channel`, `create_role`, `create_invite`, `leave`, `hand_off`, `follow` |
| `Channel` | `send` (text, or `MessageOptions` with embeds and files), `messages`, `join` (voice), `delete` |
| `Message` | `reply`, `edit`, `delete`, `react`, `unreact`, `attachments`, `embeds` |
| `Member` | `kick`, `ban`, `timeout`, `add_role`, `remove_role`, `can`, `permissions`, `fingerprint` |
| `Attachment` | `download` |

Events arrive from `events()` (blocking) or `next_event(timeout)`, named as in discord.js:
`Ready`, `MessageCreate`, `MessageUpdate`, `MessageDelete`, `ReactionAdd`, `ChannelCreate`,
`MemberAdd`, `VoiceStateUpdate`, `CommunityDelete` (you were kicked, banned or left),
`CommunityMoving`/`CommunityMoved` (the owner moved the community to a new host; the client
follows with the same member id), `Disconnect`, `Offline` and `Warning`, and the rest. Each
carries objects you can act on; an edit or deletion names a `PartialMessage`, since the
client keeps no message history.

**Attachments** travel as SimpleX files over the same post-quantum connection; XFTP
encrypts each one with a fresh key that only travels inside that connection. Sending
returns once the host has checked and stored the files, and `download` checks the size and
SHA3-256 before it saves anything:

```rust
channel.send_files("my cat", &["cat.png"])?;

// on the other side, from an Event::MessageCreate
let saved = message.attachments()[0].download("./downloads")?;
```

With your own SMP relay, add an XFTP relay too (`.relay("xftp://…")`), or there is no file
server to carry the bytes.

**Embeds** work like Discord's: a title, description, link, colour, timestamp, author,
footer, fields, an image and a thumbnail (`EmbedBuilder` in Rust and JS). Pictures are never
fetched from the web, which would show readers' IP addresses to whoever runs the server:
they are attachments of the message, uploaded and end-to-end encrypted like any other file.

**Mentions** notify only whom a message names. `<@id>` and `<@&id>` in the text just show
where (`mention::member`, `Member::mention`; `userMention` in JS); the message's mentions list
is what the host honours, so pasted text never pings anyone on its own. A post or an edit names
them with `MessageOptions` / `EditMessage` (`mention_member`, `mention_role`,
`mention_everyone`, `mentions_from_content`), or in JS with `mentions` and discord.js's
`allowedMentions`:

```js
await channel.send({ content: `hi ${userMention(ada)}`, mentions: { members: [ada] } });
await message.edit({ content: `and ${roleMention(staff)}`, allowedMentions: { parse: ["roles"] } });
```

An edit that names none leaves the message's mentions as they were; one that names any
replaces them all (an empty set clears them). Edits need zaun-host 0.4.0, and
`MessageUpdate` / `messageUpdate` carries the new mentions when an edit changed them.

**Voice** is a mesh of WebRTC connections, one per other participant, and every frame is
end-to-end encrypted on top of WebRTC's own encryption. Each sender seals its Opus frames
with SFrame (RFC 9605) under a key that only reaches the others wrapped with X-Wing, a
post-quantum hybrid, and signed with its member key. Keys change whenever someone joins or
leaves. A new key is used once every peer says it has it (or after 3 seconds, for an older
client that doesn't say so), so no audio is lost when someone joins. The host relays signalling and
keys and never sees audio.

```rust
let voice = community.channel(lounge).join()?;           // relayed through the host's TURN
voice.send_audio(&opus_frame);                             // 20 ms frames
if let Some(VoiceEvent::Audio { member, frame }) = voice.next_event(timeout) { play(member, &frame) }
```

- **Rust** uses str0m and reaches the host's TURN relay over UDP, TCP or TLS (`turns:`, TLS
  1.3 with the post-quantum X25519MLKEM768 key exchange only). Your app encodes and plays the
  Opus frames, or uses the built-in `AudioPlayer` for files.
- **Browsers** use their own WebRTC with an encoded transform (`RTCRtpScriptTransform` in
  Firefox, Safari and Chromium; Chromium's older encoded streams as a fallback): pass a
  microphone track to `channel.join({ track })`. Pages with a Content-Security-Policy need
  `worker-src blob:`.
- **Node.js and Bun** use werift, a WebRTC stack in JavaScript (`npm install werift@0.27`):
  `voice.play("song.opus")` plays an Ogg Opus file, `voice.sendAudio(frame)` sends one
  frame, and `voice.on("audio", …)` hands over the frames others send.

Media goes only through the host's TURN relay unless both the host and your app allow a
direct connection (`allow_direct`), since a direct connection shows your IP address to the
other participants.

A member's key is pinned the first time the client sees it; if a host later lists another key for that member, the participant is skipped with `VoiceEvent::KeyChanged`, and `member_key_fingerprint` gives people something to compare out of band.

**Bots from a registry.** A registry publishes a signed `catalog.json` that lists its bots.
`verifyCatalog`, `verifyHistory` and `inspectPackage` (JS) and `zaun_client::registry` (Rust)
check a catalog against the registry keys your app pins, and check a `.zbot` file, with the
registry's own rules. They return a report with `{ code, message, hint }` errors and never
throw. To install, upload the package and the exact catalog bytes as attachments, then call
`installBot(pkg, { source: { catalog, signature } })`. The host checks the catalog again with
its own keys and records where the bot came from on its card (`source`). A card's
`source.kind` says what the host found. Show an Official or Community mark only when its
`source.registry_id` is also the key id your app pins (`registryKeyId`).

```js
const check = await verifyCatalog(catalogBytes, sigText, [pinnedKey], { seen });
if (check.installable) {
  const bot = check.catalog.bots.find((b) => b.app_id === appId);
  // download bot.latest.stable.url, compare (await inspectPackage(bytes)).sha3 with its sha3,
  // upload the package and the catalog bytes, then:
  await community.installBot(pkg, { source: { catalog: catalogId, signature: sigText } });
}
```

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

With a local coturn (`ZAUN_LIVE_TURN`, and `ZAUN_LIVE_TURNS` with its CA for TLS) the
`live_turn` tests relay voice over UDP, TCP and TLS. `live_browser` runs the JS build in
Chromium and Firefox (`CHROMIUM`, `FIREFOX`), and `live_js` in Node.js or Bun, each talking
with native members through the relay.

The live tests start a real `zaun-host` and two clients on a local relay. They run through
create, invite, join, post, reply, history, roles, a restart and a kick, and, with a local
`xftp-server` (`ZAUN_LIVE_XFTP=xftp://<fp>@127.0.0.1:<port>`), an attachment uploaded,
posted, downloaded byte for byte and removed with its message.

## Status

The API may still change before 1.0.

Not done yet:

- joining two communities that live on the same host;
- Safari is not tested (voice there uses the same standard API as Firefox).

Unofficial and unaudited: it is not affiliated with SimpleX Chat Ltd, and it has not had a
security review.

## Licence

AGPL-3.0-only. See `LICENSE`.
