// zaun-client's JavaScript API (see api.mjs). Ids are base64url strings; data objects use the
// protocol's snake_case names.

import type {
  ExpressionQuota,
  HistoryWindow,
  OutboxEntry,
  PendingPostBody,
  PresenceStatus,
  RateHold,
  RateReason,
  RateScope,
  RawAttachmentReader,
  RawClient,
  SimplexClient,
  TypingMode,
  TypingNow,
  UploadOptions,
  VoiceEventName,
  ZaunEvent,
} from "../pkg/web/zaun_client.js";
// The types the raw client's methods take and answer, for an application that calls `raw`.
export {
  ExpressionQuota,
  HistoryWindow,
  OutboxEntry,
  PendingPostBody,
  PresenceStatus,
  RateHold,
  RateReason,
  RateScope,
  RawAttachmentReader,
  RawClient,
  SimplexClient,
  TypingMode,
  TypingNow,
  UploadOptions,
  VoiceEventName,
  ZaunEvent,
};

/** presence: what a member is doing (specification §10.5). */
export interface Activity {
  type: "playing" | "streaming" | "listening" | "watching" | "competing" | "custom";
  name: string;
  details?: string;
  state?: string;
  /** streaming only: an https link, opened only after the reader confirms. */
  url?: string;
  started_at?: number;
  /** custom only. */
  emoji?: string;
}
/** presence: a member's status and activity as everyone sees it. */
export interface Presence {
  status: "online" | "idle" | "dnd" | "offline";
  activity: Activity | null;
}

export interface StartOptions {
  /** The store's passphrase. */
  key: string;
  /** The SimpleX profile name a new store starts with. */
  name?: string;
  /** `smp://…` and `xftp://…` servers; the official ones without. */
  relays?: string[];
  /** In a browser: a WebSocket tunnel to the relays (`wss://…/v1`). */
  tunnel?: string;
  /** A saved store (`client.save()`), and what changed since (`client.saveChanges()`). */
  snapshot?: Uint8Array;
  changes?: Uint8Array[];
  /** Milliseconds: a command (60 000), a join or creation (120 000), a file (600 000). */
  commandTimeout?: number;
  joinTimeout?: number;
  transferTimeout?: number;
  /** The relay connections, for a slow or unreliable link (2G). Milliseconds: a relay
   * command's answer (15 000), connecting to a relay (20 000), between keepalives (30 000; 0
   * turns them off), the longest wait before dialling a relay again (180 000); and the silent
   * timeouts in a row before a connection is given up (2). */
  relayCommandTimeout?: number;
  relayConnectTimeout?: number;
  relayPingInterval?: number;
  relayReconnectMax?: number;
  relayMaxTimeouts?: number;
  /** Every channel's events in full, live, for a program that reads them all (a bot on a
   * member account). By default the client tells each host after every connection which
   * channel it views, none until `setViewing` names one, and the host then sends the other
   * channels' events only as unread counts and mentions (tiered push). */
  allChannels?: boolean;
}

/** Where a community's recovery key stands on this device. */
export interface RecoveryStatus {
  /** This store holds it (made here at creation, or after a rotation, and not forgotten). */
  held: boolean;
  /** When it was last exported (ms since the epoch); `null` while never, so ask the user. */
  exported_at: number | null;
}

/** A host's `ice_policy`: who sees a voice participant's IP address. */
export type IcePolicy = "relay" | "all" | "direct";

/** The question to ask before joining voice under `policy` (specification §8.12, "Consent");
 * `null` for another value. */
export function voiceConsentText(policy: IcePolicy): Promise<string | null>;
/** Why this runtime cannot send or show end-to-end encrypted camera and screen video in voice
 * (no WebRTC, no Encoded Transform, no VP8; always a reason in Node.js and Bun), or `null`
 * when it can. */
export function videoSupport(): string | null;

/** What `has:` takes (specification §8.5). `sticker` matches nothing yet. */
export type SearchHas = "link" | "embed" | "file" | "image" | "video" | "sound" | "sticker";
/** The filter keys of the search bar's syntax. `pinned` parses but Zaun has no pins. */
export type SearchKey =
  | "from" | "mentions" | "has" | "before" | "after" | "during" | "in" | "pinned" | "authorType";
/** A `message.search` body: every filter given must hold. Times are exclusive bounds, ms. */
export interface SearchBody {
  /** Whole words, `"phrases"`, `prefix*` (at least 3 letters or digits before the `*`); ≤ 256. */
  content?: string;
  author_ids?: string[];
  mentions?: string[];
  has?: SearchHas[];
  channel_ids?: string[];
  author_type?: "member" | "bot";
  before?: number;
  after?: number;
  sort?: "newest" | "oldest" | "relevance";
  /** 1–25, default 25. */
  limit?: number;
  cursor?: string;
}
/** What a filter's value means; names are resolved by `community.search`. */
export type SearchValue =
  | { member_id: string } | { channel_id: string } | { name: string } | { has: SearchHas }
  | { date: string } | { pinned: boolean } | { author_type: "member" | "bot" };
/** One piece of a search bar's text; `start`/`end` in UTF-16 units, for filter chips. */
export type SearchToken =
  | { kind: "filter"; key: SearchKey; raw: string; value?: SearchValue; error?: "empty" | "invalid" | "unsupported"; start: number; end: number }
  | { kind: "text"; text: string; error?: "invalid"; start: number; end: number };
/** A parsed search bar: its tokens, the free text, and what is being typed at its end (a
 * key and the start of its value, or the start of a word that may become a key). */
export interface ParsedSearch {
  tokens: SearchToken[];
  text: string;
  typing: { key: SearchKey | null; partial: string } | null;
}
/** Parses a search bar's text (`from:`, `has:`, `before:`… and free text). */
export function parseSearch(input: string): Promise<ParsedSearch>;
/** One match, with the readable messages just before and after it in its channel. */
export interface SearchHit {
  message: Message;
  before: Message | null;
  after: Message | null;
  /** Where the words matched in `message.content`: UTF-16 `[start, end)` ranges. */
  highlights: [number, number][];
}
/** A page of a search. */
export class SearchResults {
  readonly community: Community;
  readonly hits: SearchHit[];
  /** Matches in all, exact up to 1 000. */
  readonly total: number;
  /** More than `total` match. */
  readonly totalCapped: boolean;
  /** `"42"` or `"1000+"`. */
  readonly totalLabel: string;
  readonly hasMore: boolean;
  /** The next page, or `null` after the last. */
  next(): Promise<SearchResults | null>;
}

/** `member.ban` of several members: who was banned, and who was refused and why. */
export interface BanResult {
  banned: { member_id: string; ban_id: string }[];
  refused: { member_id: string; reason: "self" | "hierarchy" | "not_found" | "already_banned" }[];
}

export class ZaunError extends Error {
  /** Lowercase for a local failure (`timeout`, `closed`, `bad_link`, `unsupported`, …), or
   * the host's own code (`FORBIDDEN`, `RATE_LIMITED`, `BLOCKED`, …). */
  code: string;
  /** The command the host refused. */
  command?: string;
  body?: unknown;
  /** `BLOCKED`: a review bot refused this post or edit, and nobody received it. Show this
   * reason (the bot's words, at most 200 characters) as the send's failure; do not retry: the
   * same request gets the same answer. */
  reason?: string;
}

export class Collection<K, V> extends Map<K, V> {
  find(f: (v: V, k: K, c: this) => boolean): V | undefined;
  filter(f: (v: V, k: K, c: this) => boolean): Collection<K, V>;
  map<T>(f: (v: V, k: K, c: this) => T): T[];
  some(f: (v: V, k: K, c: this) => boolean): boolean;
  every(f: (v: V, k: K, c: this) => boolean): boolean;
  first(): V | undefined;
}

export type PermissionFlag =
  | "ViewChannel" | "ManageChannels" | "ManageRoles" | "ManageCommunity" | "ViewAuditLog"
  | "CreateInvite" | "ManageInvites" | "KickMembers" | "BanMembers" | "TimeoutMembers"
  | "ManageWebhooks" | "ManageEmojis" | "Administrator" | "ChangeNickname" | "ManageNicknames"
  | "ApproveMembers" | "SendMessages" | "ReadMessageHistory" | "ManageMessages" | "AttachFiles"
  | "EmbedLinks" | "AddReactions" | "MentionEveryone" | "CreateThreads" | "ManageThreads"
  | "SendMessagesInThreads" | "BypassSlowmode" | "Connect" | "Speak" | "Stream" | "Video"
  | "MuteMembers" | "DeafenMembers" | "MoveMembers" | "ManageReports" | "ManageSafety"
  | "UseApplicationCommands" | "KeepFiles" | "PinMessages" | "ManageBots";
export type PermissionResolvable = bigint | string | Permissions | PermissionResolvable[];

export class Permissions {
  static Flags: Record<PermissionFlag, bigint>;
  static resolve(p: PermissionResolvable): bigint;
  constructor(bits?: PermissionResolvable);
  bitfield: bigint;
  /** Every bit of `flag` set; `Administrator` counts as all but `ManageBots` (owner-granted). */
  has(flag: PermissionResolvable): boolean;
  toArray(): PermissionFlag[];
}

/** A community's custom emoji or sticker (specification §8.16). */
export interface Expression {
  expression_id: string;
  kind: { t: "emoji" | "sticker" };
  name: string;
  animated: boolean;
  mime: "image/png" | "image/gif" | "image/webp";
  /** SHA3-256 of the image, base64url: images are fetched and cached by it. */
  sha3_256: string;
  size: number;
  width: number;
  height: number;
  /** Stickers only. */
  description?: string;
  /** Stickers only: a related Unicode emoji. */
  tag?: string;
  created_at: number;
}
/** A piece of rendered message text: `missing` is an emoji the catalogue lacks (`:name:`). */
export type TextPiece =
  | { t: "text"; text: string }
  | { t: "emoji"; expression: Expression }
  | { t: "missing"; text: string };
/** An image checked and stripped of metadata, ready to upload. */
export interface PreparedImage {
  bytes: Uint8Array;
  mime: string;
  sha3_256: string;
  width: number;
  height: number;
  animated: boolean;
}
/** `<:name:id>`, or `<a:name:id>` for an animated emoji (specification §8.16). */
export function emojiMarkup(expression: Expression): string;
/** Every `<:name:id>` in `text`. */
export function findEmoji(
  text: string,
): Array<{ index: number; length: number; animated: boolean; name: string; id: string }>;

/** A member's avatar (and the shape of every picture: a member's banner, a community's icon
 * and banner); fetch its image by `hash` through the shared image cache, which checks its
 * size and SHA3-256. A banner is three times as wide as high. */
export interface Avatar {
  hash: string;
  mime: string;
  width: number;
  height: number;
  animated: boolean;
  size: number;
}
/** One option of a used slash command (`interaction.options`, zaun-host 0.13.0). */
export interface InteractionOption {
  name: string;
  /** The option type: 1 subcommand, 2 group, 3 string, 4 integer, 5 boolean, 6 user, 7 channel,
   * 8 role, 9 mentionable, 10 number. */
  type: number;
  value?: string | number | boolean;
  options?: InteractionOption[];
}
/** The host-managed community profile (`community.get`, `community.updated`, snapshots). */
export interface CommunityProfile {
  system_channel_id: string | null;
  default_slowmode_s?: number;
  review_failure?: "open" | "closed";
  /** The icon members see; absent: show the descriptor's icon. */
  icon?: Avatar;
  banner?: Avatar;
  /** 0–100; absent: 50. */
  banner_focus?: number;
}
/** A preview the sender prepared; readers load only its attachment. */
export interface LinkPreview {
  url: string;
  title?: string;
  description?: string;
  siteName?: string;
  color?: number;
  image?: FileToSend | Blob;
  large?: boolean;
  video?: { kind: "youtube" | "vimeo"; id: string };
}
export type AutomodTrigger =
  | { t: "keyword" | "member_profile"; keywords?: string[]; regex?: string[]; allow?: string[] }
  | { t: "mention_spam"; max_mentions: number }
  | { t: "links"; domains?: string[]; allow?: string[] };
export type AutomodAction =
  | { t: "block"; message?: string }
  | { t: "alert"; channel_id: string }
  | { t: "timeout"; duration_s: number };
export interface AutomodRuleInput {
  name: string;
  enabled?: boolean;
  trigger: AutomodTrigger;
  actions: AutomodAction[];
  exempt_roles?: string[];
  exempt_channels?: string[];
}
export interface AutomodRule extends AutomodRuleInput {
  rule_id: string;
  enabled: boolean;
  exempt_roles: string[];
  exempt_channels: string[];
  creator_id: string;
  created_at: number;
  updated_at: number;
}
export interface CommandOverride { kind: "role" | "member" | "channel"; id: string; allow: boolean }
export interface CommandPermissions { bot_id: string; command_id: string | null; overrides: CommandOverride[] }
export type BotLogLevel = "trace" | "debug" | "info" | "warn" | "error";
export interface BotLogPage {
  entries: { cursor: string; at: number; level: BotLogLevel; source: "bot" | "host"; kind?: string; text: string }[];
  next?: string;
}
/** Manager events retain their exact protocol body in `data`. */
export interface CommunityToolEvent<T> {
  community: Community;
  channel: Channel | null;
  actor: Member | null;
  data: T;
}

/** What is wrong with a community's connection (`connectionProblem`). */
export type ConnectionProblem =
  | { kind: "no_welcome"; waited_ms: number }
  | { kind: "undecryptable" }
  | { kind: "no_post_quantum" }
  | { kind: "refused"; detail: string };

/** How a community's connection is doing (`Community.connectionDetails()`); times are ms since
 * the epoch. */
export interface ConnectionDetails {
  /** `"connecting"`: no welcome yet; `"idle"`: no hello sent (the SimpleX connection is not
   * ready); `"failed"`: the welcome did not verify. */
  state: "connecting" | "ready" | "failed" | "idle";
  waiting_since: number | null;
  /** The host's frames last arrived. */
  last_heard: number | null;
  post_quantum: boolean;
  post_quantum_off_since: number | null;
  offline: boolean;
  /** The last ratchet re-sync state SimpleX told, since the start. */
  ratchet: "ok" | "allowed" | "required" | "started" | "agreed" | null;
  /** The host's messages that failed to decrypt, since the start. */
  undecryptable: number;
  /** Repairs since it last worked, and when the next goes by itself. */
  repairs: number;
  next_repair: number | null;
  problem: ConnectionProblem | null;
  /** SimpleX's last refusal of a request, in its words. */
  last_refusal: string | null;
}

export class Community {
  /** Repairs this community's connection now: a new ratchet with its host (SimpleX's "fix
   * connection"), then a new hello. The client repairs by itself too, after a minute without
   * the host's welcome. */
  repairConnection(): Promise<void>;
  /** How this community's connection is doing; `null` without a connection. */
  connectionDetails(): ConnectionDetails | null;
  /** Checked and metadata-stripped before uploading; null removes the avatar. */
  setAvatar(file: FileToSend | Blob | null): Promise<unknown>;
  prepareAvatarImage(bytes: Uint8Array, mime: string): PreparedImage;
  avatarBytes(avatar: Avatar | string): Promise<Uint8Array>;
  /** This member's bio here: 1–190 characters of plain text, at most 8 line breaks (trimmed;
   * `null` or empty removes it). Resolves with the member object. `profiles.extended`. */
  setBio(bio: string | null): Promise<unknown>;
  /** This member's banner (3:1; still WebP/PNG/JPEG 300–1500 px wide ≤ 512 KiB, animated
   * WebP/GIF 300–960 px wide ≤ 1 MiB), checked and metadata-stripped before uploading, with
   * its focus (0 top – 100 bottom; default 50); `null` removes it. */
  setBanner(file: FileToSend | Blob | null, options?: { focus?: number }): Promise<unknown>;
  /** Moves this member's banner's focus without a new upload (`null`: the middle). */
  setBannerFocus(focus: number | null): Promise<unknown>;
  prepareBannerImage(bytes: Uint8Array, mime: string): PreparedImage;
  /** The community's icon members see (square, an avatar's limits); `null` removes it.
   * Needs MANAGE_COMMUNITY. Resolves with `{ profile }`. */
  setCommunityIcon(file: FileToSend | Blob | null): Promise<{ profile: CommunityProfile }>;
  /** The community's banner (a member banner's limits) with its focus; `null` removes it. */
  setCommunityBanner(file: FileToSend | Blob | null, options?: { focus?: number }): Promise<{ profile: CommunityProfile }>;
  setCommunityBannerFocus(focus: number | null): Promise<{ profile: CommunityProfile }>;
  /** A banner's or community picture's bytes, as `avatarBytes`. */
  pictureBytes(picture: Avatar | string): Promise<Uint8Array>;
  pictureUrl(picture: Avatar | null): Promise<string | null>;
  readonly automod: {
    list(): Promise<AutomodRule[]>;
    create(rule: AutomodRuleInput): Promise<AutomodRule>;
    update(id: string, patch: Partial<AutomodRuleInput>): Promise<AutomodRule>;
    delete(id: string): Promise<void>;
  };
  commandPermissions(botId: string): Promise<CommandPermissions[]>;
  setCommandPermissions(botId: string, commandId: string | null, overrides: CommandOverride[]): Promise<CommandPermissions>;
  botLogs(botId: string, options?: { before?: string; limit?: number; level?: BotLogLevel }): Promise<BotLogPage>;
  readonly client: Client;
  readonly id: string;
  /** Custom emoji and stickers (specification §8.16), by name; `emojis` and `stickers` by kind. */
  readonly expressions: Expression[];
  readonly emojis: Expression[];
  readonly stickers: Expression[];
  /** The catalogue against the host's limits, from its welcome (an image two expressions
   * share counts once); `null` before the welcome, or on a host that keeps none. */
  readonly expressionQuota: ExpressionQuota | null;
  /** One expression, or null (deleted, or not this community's). */
  expression(id: string): Expression | null;
  /** Checks and strips an image as the host will (resize first: a canvas at 128 or 320 px). */
  prepareExpressionImage(kind: "emoji" | "sticker", bytes: Uint8Array, mime: string): PreparedImage;
  /** `MANAGE_EMOJIS`: PNG, GIF or WebP, ≤ 128×128, ≤ 64 KiB; the name `[a-z0-9_]`, 2–32. */
  createEmoji(name: string, bytes: Uint8Array, mime: string): Promise<Expression>;
  /** `MANAGE_EMOJIS`: PNG/APNG, GIF or WebP, ≤ 320×320, ≤ 512 KiB. */
  createSticker(options: {
    /** `tag`: a related Unicode emoji, optional (`null` or absent: none; zaun-host 0.7.1). */
    name: string; description?: string | null; tag?: string | null; bytes: Uint8Array; mime: string;
  }): Promise<Expression>;
  renameExpression(id: string, name: string): Promise<Expression>;
  updateExpression(
    id: string,
    changes: { name?: string; description?: string | null; tag?: string | null },
  ): Promise<Expression>;
  deleteExpression(id: string): Promise<void>;
  /** The image (cached by hash for good, fetched from the host on a miss). */
  expressionBytes(expression: Expression | string): Promise<Uint8Array>;
  /** A blob URL for the image, made once per image. */
  expressionUrl(expression: Expression): Promise<string>;
  /** The URL already made, at once, or null. */
  cachedExpressionUrl(expression: Expression): string | null;
  /** Fetches every image the cache lacks; resolves with how many arrived. */
  prefetchExpressions(): Promise<number>;
  renderText(text: string): TextPiece[];
  isJumbo(text: string): boolean;
  emojiAutocomplete(prefix: string, limit?: number): Expression[];
  releaseExpressionUrls(): void;
  readonly name: string;
  readonly description: string | null;
  readonly isOwner: boolean;
  /** Admitted members, bots included, as the host last said (zaun-host 0.11.0); `null`
   * before, or from an older host. */
  readonly memberCount: number | null;
  /** Members not offline, as the host last said (zaun-host 0.11.0); `null` before. */
  readonly onlineCount: number | null;
  /** The host's voice `ice_policy` from its welcome: ask with `voiceConsentText` before the
   * first join. `null` while the welcome named no voice (not yet, or voice is off there). */
  readonly voicePolicy: IcePolicy | null;
  /** How long a relay-only file stays fetchable, seconds, from the host's welcome
   * (`attachments.relay_ttl_s`); `null` before one. */
  readonly relayTtlSeconds: number | null;
  /** Whether the host keeps files at all (`attachments.keep` of its welcome): without it
   * `send({ keep: true })` and `Attachment.keep()` are refused (`no_storage`). */
  readonly keepsFiles: boolean;
  readonly me: Member | null;
  readonly channels: Collection<string, Channel> & {
    create(name: string, options?: { type?: "text" | "announcement" | "voice" | "category"; parent?: Channel | string }): Promise<Channel>;
  };
  readonly roles: Collection<string, Role> & {
    create(name: string, options?: { permissions?: PermissionResolvable }): Promise<Role>;
  };
  readonly members: Collection<string, Member> & {
    fetch(): Promise<Collection<string, Member>>;
    /** The members who joined after `since` (ms since the epoch, or a Date), oldest first:
     * who came in a raid. A lockdown's `restrict_expensive` spares `BAN_MEMBERS` and
     * `MANAGE_SAFETY` holders. */
    fetchJoinedAfter(since: number | Date): Promise<Collection<string, Member>>;
    /** Loads the members of `ids` the cache does not hold, 100 per request (zaun-host
     * 0.11.0's `member.get_many`; an older host rejects with `UNSUPPORTED_COMMAND`): the
     * authors and mentions on screen, without loading everyone. */
    fetchById(ids: Iterable<Member | string>): Promise<Collection<string, Member>>;
    /** The members whose display name starts with `query` (ignoring case), at most `limit`
     * (1–200, default 25), as the host finds them; they go into the cache too. */
    search(query: string, options?: { limit?: number }): Promise<Collection<string, Member>>;
    /** Bans up to 100 members at once, each checked on its own (`BAN_MEMBERS`). */
    ban(members: Iterable<Member | string>, options?: { reason?: string | null; deleteMessagesSeconds?: number; revokeInvites?: boolean }): Promise<BanResult>;
  };
  /** The cache as plain data; `members` and `presences` are copied only when read. */
  readonly data: any;
  channel(id: string): Channel;
  member(id: string): Member;
  role(id: string): Role;
  /** Searches the messages this member may read: a search bar's text (`"from:ada has:link
   * notes"`, names from the cache, days in this machine's time zone) or a body. Rejects with
   * code `search` for a filter naming no one or that Zaun lacks (`pinned:`), or the host's
   * `QUERY_TIMEOUT` and `RATE_LIMITED` (`category: "search"`). */
  search(query: string | SearchBody, options?: Pick<SearchBody, "sort" | "limit" | "cursor">): Promise<SearchResults>;
  createInvite(options?: { maxUses?: number; expiresIn?: number }): Promise<string>;
  /** Leaves (the owner cannot). Once the host accepts, the community is forgotten here: its
   * state and member key leave the store, `communityDelete` follows with `{ t: "left" }`, and
   * a later join of it from the same store starts afresh. */
  leave(): Promise<void>;
  /** Owner only: whether this store holds the recovery key, and when it was last exported. */
  recoveryStatus(): RecoveryStatus;
  /** Owner only: the recovery key as text
   * (`zaun-recovery-v1.<community>.<next_root_hash>.<secret>`), to keep offline and apart from
   * this device. It is the only way to replace a lost or stolen root key; losing both is
   * final. Records the export. */
  exportRecoveryKey(): string;
  /** Owner only: deletes the recovery key from this store; throws unless it was exported, or
   * `force`. Rotating then needs its exported text. */
  forgetRecoveryKey(options?: { force?: boolean }): void;
  /** Owner only: rotates the root key to the recovery key (its exported `text`, or the one
   * held here) and publishes the next descriptor revision, signed by it; a fresh recovery
   * key is kept here, not yet exported. Recovers a lost or stolen root key. Resolves with the
   * revision published. */
  recoverRoot(text?: string | null): Promise<number>;
  /** Owner only: approves the export bundle whose manifest hash `zaun-host export` printed
   * (base64url): the JSON `{"bytes", "sig"}` for `zaun-host import --approval FILE`. */
  approveExport(manifestHash: string): string;
  /** Bot commands in this community, as last heard (each with its `bot_id`). */
  readonly commands: Collection<string, ApplicationCommandData>;
  /** Installed bots' public cards, as last heard. */
  readonly bots: Collection<string, BotCard>;
  fetchBots(): Promise<BotCard[]>;
  bot(botId: string): Promise<BotCard>;
  /** ManageBots (the owner always): installs the `.zbot` uploaded as attachment `pkg`, uploaded kept
   * (`raw.upload(…, { keep: true })`): a relay-only package is refused (`CONFLICT`). */
  /** presence: every member not offline. */
  readonly presences: Array<Presence & { member: Member }>;
  /** Sets this member's custom status here; no text and no emoji clears it. */
  setStatusText(text: string | null, options?: { emoji?: string; expiresAt?: Date | number }): Promise<any>;
  /** ManageBots (the owner always): installs the `.zbot` uploaded as attachment `pkg`, with the registry `source`
   * it was verified against, if any. */
  installBot(pkg: string, options?: { grants?: { permissions?: string; capabilities?: BotCapabilities }; rolePosition?: number; source?: InstallSource }): Promise<BotCard>;
  updateBot(botId: string, pkg: string, options?: { source?: InstallSource }): Promise<BotCard>;
  grantBot(botId: string, grants: { permissions?: PermissionResolvable; capabilities?: BotCapabilities }): Promise<BotCard>;
  enableBot(botId: string): Promise<BotCard>;
  disableBot(botId: string): Promise<BotCard>;
  removeBot(botId: string, options?: { keepData?: boolean }): Promise<void>;
  /** ManageBots (the owner always): sets or clears (`null`: back to the card's `default`) the values of the
   * settings a bot declares (`BotCard.config`); resolves with every value the owner has set,
   * a secret one as `"••••"` (write-only). Rejects with `FORBIDDEN` (not the owner),
   * `NOT_FOUND`, or `BAD_REQUEST` for a key the bot does not declare. zaun-host 0.4.0. */
  configureBot(bot: BotCard | string, values: Record<string, string | null>): Promise<Record<string, string>>;
  /** ManageBots (the owner always): the values set for a bot's settings (secrets as `"••••"`); a key not
   * there uses its card's `default`. */
  botConfig(bot: BotCard | string): Promise<Record<string, string>>;
  /** ManageBots (the owner always): marks a member connected over SimpleX as an external bot. */
  registerBot(member: Member | string, name?: string): Promise<BotCard>;
  /** As a bot: replaces this bot's commands. */
  setCommands(commands: (CommandBuilder | ApplicationCommandData)[]): Promise<ApplicationCommandData[]>;
  /** DM: this member's open direct messages with bots, from the cache. */
  readonly dms: Channel[];
  /** DM: reloads the open DMs from the host. */
  fetchDms(): Promise<Channel[]>;
  /** DM: whether bots may open DMs with this member. */
  dmSettings(): Promise<DmSettings>;
  setDmsFromBots(allow: boolean): Promise<DmSettings>;
}

// ---- Bots (specification §8.13, §8.14): wire objects in the protocol's snake_case -------

export interface BotCapabilities {
  message_content?: boolean;
  members?: boolean;
  presence?: boolean;
  timers?: boolean;
  attachments?: boolean;
  /** Join voice channels and play audio (`CONNECT` and `SPEAK` still apply). A hosted bot in
   * voice always shows `self_deaf: true`: it never holds members' media keys. */
  voice?: boolean;
  /** Open direct messages with members and take theirs; without it a bot cannot write into a
   * DM. */
  dms?: boolean;
  /** Read members' posts and edits before anyone receives them, and allow, block (the sender
   * gets `BLOCKED` and the reason) or report each. Moderators and the owner are reviewed too. */
  review?: boolean;
  storage_bytes?: number;
  network?: string[];
  /** Exact `host:port` addresses next to the host it may reach (≤ 8); only the operator's
   * ceiling lets any be granted. Absent when none. */
  local_network?: string[];
}

/** A setting a bot's manifest declares; the owner sets its value. */
export interface BotConfigKey {
  description: string;
  /** Used while the owner has set nothing; never for a secret. */
  default?: string;
  /** Masked wherever it is shown. */
  secret?: boolean;
}

/** A bot's public card: every member can read what it was granted. */
export interface BotCard {
  bot_id: string;
  member_id: string;
  app_id: string;
  name: string;
  description?: string;
  version: string;
  publisher: string | null;
  signed: boolean;
  kind: "hosted" | "external";
  state: "enabled" | "disabled" | "pending_approval" | "crashed";
  permissions: string;
  capabilities: Required<Omit<BotCapabilities, "local_network">> & Pick<BotCapabilities, "local_network">;
  requested?: { permissions: string; capabilities: BotCapabilities };
  events: string[];
  /** The settings it declares, never their values (absent when none). */
  config?: Record<string, BotConfigKey>;
  installed_at: number;
  /** The owner who installed it; `null` when the host's operator did. */
  installed_by: string | null;
  updated_at: number;
  granted_at: number;
  /** Where the host confirmed the running version came from; absent from older hosts and for
   * bots installed before they recorded it (read that as `direct`). `kind` is the host's
   * claim: show Official or Community only when `registry_id` is also the key id you pin. */
  source?: BotSource;
}

/** A bot card's `source`. An unknown `kind` reads as `direct`. */
export interface BotSource {
  kind: "official" | "community" | "third_party" | "direct";
  /** The registry key's id (`registryKeyId` of the key), present unless `direct`. */
  registry_id?: string;
  /** The host operator's name for the registry: a label, never trust. */
  registry_name?: string;
}

/** `installBot` / `updateBot`'s `source`: what the app verified the package against. */
export interface InstallSource {
  /** Attachment id of the uploaded `catalog.json`, its exact bytes (at most 16 MiB). */
  catalog: string;
  /** The text of `catalog.json.sig` (at most 4,608 bytes). */
  signature: string;
  /** Attachment id of the uploaded `history/<app_id>.json`, for a version not in `latest`. */
  history?: string;
}

// ---- Bot registries: checks run in the WebAssembly module; they never reject -------------

/** One finding, with the registry's stable code (`E-CATALOG-SIGNATURE`, …). */
export interface RegistryError {
  code: string;
  message: string;
  hint: string;
  severity: "error" | "warning";
}

/** What to store for a registry after a success, and pass back as `seen` next time. */
export interface CatalogSeen {
  serial: number;
  sha3: string;
}

/** `verifyCatalog`'s report. `ok` false: only `errors` holds. `ok` but not `installable`: the
 * catalog expired; show it with its advisories, never install or update from it. */
export interface CatalogVerification {
  ok: boolean;
  installable: boolean;
  /** The id of the pinned key that verified it. */
  registry_id: string | null;
  /** The registry's own name and profile: claims, never a badge. */
  name: string | null;
  profile: "official" | "community" | "private" | null;
  serial: number | null;
  issued_at: number | null;
  expires: number | null;
  expired: boolean;
  /** How many bots it lists. */
  bots: number;
  /** SHA3-256 of the catalog bytes, hex. */
  sha3: string | null;
  seen: CatalogSeen | null;
  /** The verified catalog (registry-spec format); `null` unless `ok`. */
  catalog: any | null;
  errors: RegistryError[];
}

/** `verifyHistory`'s report. */
export interface HistoryVerification {
  ok: boolean;
  /** The releases' versions, highest first. */
  versions: string[];
  /** The verified history file; `null` unless `ok`. */
  history: any | null;
  errors: RegistryError[];
}

/** What a package's header says about itself. */
export interface PackageIdentity {
  app_id: string | null;
  version: string | null;
  world: string | null;
  publisher_id: string | null;
  created_at: number | null;
  manifest: any | null;
}

/** `inspectPackage`'s report. The identity fields are set only when `signed_ok`; an unsigned
 * or badly signed file's claims are under `claimed`, never to be shown as fact. */
export interface PackageInspection extends PackageIdentity {
  claimed: PackageIdentity | null;
  signed_ok: boolean;
  /** Every registry package check passed: signature, hashes, world, manifest, component. */
  valid: boolean;
  /** SHA3-256 of the whole file, hex: compare it with the catalog's `sha3`. */
  sha3: string | null;
  header_hash: string | null;
  manifest_sha3: string | null;
  component_size: number | null;
  size: number;
  errors: RegistryError[];
}

type Bytes = Uint8Array | ArrayBuffer | ArrayBufferView | Blob;

/** Verifies `catalog.json` (exact bytes) and `catalog.json.sig` against the pinned key (base64url)
 * whose id the catalog names. `now`: Unix seconds or a Date (default: this device's clock).
 * `seen`: what an earlier success returned for this registry, so a rollback is refused. */
export function verifyCatalog(
  bytes: Bytes,
  signature: string | Uint8Array,
  pinnedKeys: string | string[],
  options?: { now?: number | Date; seen?: CatalogSeen | null },
): Promise<CatalogVerification>;
/** Verifies the catalog, then `history/<appId>.json` against the hash it lists. */
export function verifyHistory(
  catalogBytes: Bytes,
  signature: string | Uint8Array,
  pinnedKeys: string | string[],
  appId: string,
  historyBytes: Bytes,
  options?: { now?: number | Date },
): Promise<HistoryVerification>;
/** What a `.zbot` file says, whether it is signed, and whether it passes the registry's checks. */
export function inspectPackage(bytes: Bytes): Promise<PackageInspection>;
/** The id of a base64url public key, as a bot card's `source.registry_id` names it. */
export function registryKeyId(key: string): Promise<{ ok: boolean; id: string | null; errors: RegistryError[] }>;

export interface CommandOptionData {
  type: number;
  name: string;
  description: string;
  required?: boolean;
  choices?: { name: string; value: string | number }[];
  options?: CommandOptionData[];
  channel_types?: unknown[];
  min_value?: number;
  max_value?: number;
  min_length?: number;
  max_length?: number;
  autocomplete?: boolean;
}

export interface ApplicationCommandData {
  command_id?: string;
  bot_id?: string;
  /** ApplicationCommandType: 1 slash, 2 user, 3 message. */
  type?: number;
  name: string;
  description?: string;
  options?: CommandOptionData[];
  default_member_permissions?: string | null;
}

/** An option value given to a command: `{ name, type, value?, options?, focused? }`. */
export interface OptionValueData {
  name: string;
  type: number;
  value?: string | number | boolean;
  options?: OptionValueData[];
  focused?: boolean;
}

/** A component as the wire has it; `type` is a ComponentType. */
export type ComponentData = { type: number; [key: string]: unknown };

export type BotMessageOptions =
  | string
  | {
      content?: string;
      embeds?: (EmbedBuilder | EmbedData)[];
      components?: (ComponentData | { toJSON(): ComponentData })[];
      attachments?: string[];
      flags?: number;
      ephemeral?: boolean;
      /** Who it notifies, as `send`'s. On `reply` and `followUp` none when absent; on `update`
       * and `editReply` absent keeps the message's mentions and any set replaces them (`{}`
       * clears). */
      mentions?: MentionsInput;
      /** As `send`'s, applied to the `content` given here: an edit that keeps its text and
       * gives this names nobody, clearing the mentions. */
      allowedMentions?: AllowedMentions;
    };

/** As a bot: someone used one of this bot's commands, components or modals. */
export class Interaction {
  readonly community: Community;
  readonly id: string;
  /** InteractionType: 2 command, 3 component, 4 autocomplete, 5 modal submit. */
  readonly type: number;
  readonly channel: Channel;
  readonly member: Member;
  /** The interaction as the host sent it. */
  readonly data: any;
  readonly commandName: string | null;
  readonly options: OptionValueData[];
  readonly customId: string | null;
  readonly values: string[];
  option(name: string): string | number | boolean | null;
  field(customId: string): string | null;
  respond(type: number, data?: unknown): Promise<{ message_id?: string }>;
  reply(options: BotMessageOptions): Promise<{ message_id?: string }>;
  defer(options?: { ephemeral?: boolean }): Promise<{ message_id?: string }>;
  deferUpdate(): Promise<unknown>;
  update(options: BotMessageOptions): Promise<{ message_id?: string }>;
  autocomplete(choices: { name: string; value: string | number }[]): Promise<unknown>;
  showModal(modal: ModalBuilder | { custom_id: string; title: string; components: ComponentData[] }): Promise<unknown>;
  followUp(options: BotMessageOptions): Promise<{ message_id?: string }>;
  editReply(options: BotMessageOptions): Promise<void>;
  deleteReply(): Promise<void>;
}

export const ComponentType: Record<string, number>;
export const ButtonStyle: { Primary: 1; Secondary: 2; Success: 3; Danger: 4; Link: 5 };
export const TextInputStyle: { Short: 1; Paragraph: 2 };
export const MessageFlags: { SuppressEmbeds: 4; Ephemeral: 64; Loading: 128; SuppressNotifications: 4096; IsComponentsV2: 32768 };
export const InteractionType: { ApplicationCommand: 2; MessageComponent: 3; Autocomplete: 4; ModalSubmit: 5 };
export const ApplicationCommandType: { ChatInput: 1; User: 2; Message: 3 };
export const OptionType: Record<string, number>;

declare class Builder<T> {
  data: T;
  toJSON(): T;
}
export class ButtonBuilder extends Builder<ComponentData> {
  constructor(data?: object);
  setStyle(style: number): this;
  setLabel(label: string): this;
  setEmoji(emoji: string): this;
  setCustomId(id: string): this;
  setURL(url: string): this;
  setDisabled(disabled?: boolean): this;
}
export class SelectBuilder extends Builder<ComponentData> {
  constructor(type?: number, data?: object);
  setCustomId(id: string): this;
  setPlaceholder(text: string): this;
  setRange(min: number, max: number): this;
  addOption(label: string, value: string, more?: { description?: string; emoji?: string; default?: boolean }): this;
}
export class ActionRowBuilder extends Builder<ComponentData> {
  constructor(components?: (ComponentData | { toJSON(): ComponentData })[]);
  addComponents(...components: (ComponentData | { toJSON(): ComponentData })[]): this;
}
export class TextInputBuilder extends Builder<ComponentData> {
  constructor(data?: object);
  setCustomId(id: string): this;
  setStyle(style: number): this;
  setLength(min: number, max: number): this;
  setRequired(required?: boolean): this;
  setPlaceholder(text: string): this;
  setValue(text: string): this;
}
export class ModalBuilder extends Builder<{ custom_id: string; title: string; components: ComponentData[] }> {
  constructor(data?: object);
  setCustomId(id: string): this;
  setTitle(title: string): this;
  addField(label: string, input: ComponentData | { toJSON(): ComponentData }, description?: string): this;
  addText(content: string): this;
}
export class ContainerBuilder extends Builder<ComponentData> {
  constructor(data?: object);
  setAccentColor(rgb: number): this;
  addText(content: string): this;
  addSeparator(spacing?: 1 | 2): this;
  addComponents(...components: (ComponentData | { toJSON(): ComponentData })[]): this;
}
export class CommandBuilder extends Builder<ApplicationCommandData> {
  constructor(data?: object);
  setName(name: string): this;
  setDescription(text: string): this;
  setType(type: number): this;
  setDefaultMemberPermissions(bits: string | bigint): this;
  addOption(option: CommandOptionData | { toJSON(): CommandOptionData }): this;
}

/** DM: `member.settings.get` / `.update`. */
export interface DmSettings {
  dms_from_bots: boolean;
}

/** DM: a DM channel object (a channel of kind `dm` and its two participants). */
export interface DmChannelData {
  channel_id: string;
  participants: [string, string];
  [field: string]: unknown;
}

export interface FileToSend extends MediaHintsInput {
  name: string;
  data: Uint8Array | ArrayBuffer | Blob;
  /** Guessed from the name when not given. */
  contentType?: string;
}

/** Media hints a file goes up with, for readers' placeholders: never checked against the
 * bytes (a relay-only file never reaches the host), so readers use the decoded file's own
 * size once it loads. This package decodes no media: the app computes them, the ThumbHash
 * included (with a ThumbHash library, from the decoded picture or a video's poster). */
export interface MediaHintsInput {
  /** Pixels, 1 to 16384, with `height`. */
  width?: number;
  /** Pixels, 1 to 16384, with `width`. */
  height?: number;
  /** A video's or a sound's length, ms. */
  durationMs?: number;
  /** A ThumbHash, 1 to 64 bytes (or its base64url text). */
  preview?: Uint8Array | string;
}

/** `availability` of an attachment: `stored` (kept on the host for good), `relay` (on the
 * file servers until `expires_at`), `expired`, `removed` or `failed`. */
export type Availability = "stored" | "relay" | "expired" | "removed" | "failed";

/** An attachment as the protocol has it (`Attachment.data`, `attachmentUpdate`). */
export interface AttachmentData {
  attachment_id: string;
  name: string;
  size: number;
  mime: string;
  sha3_256: string;
  availability: Availability;
  /** A relay-only attachment's end, ms since the epoch; absent for a kept one. */
  expires_at?: number;
  /** Why it failed, or why keeping it failed (`relay` with a failure, the keeper only). */
  failure?: "file_server" | "transfer" | "mismatch" | "not_received";
  width?: number;
  height?: number;
  duration_ms?: number;
  /** A ThumbHash, base64url. */
  preview?: string;
}

/** An embed's picture: a file to upload with the message (PNG, JPEG, GIF or WebP), a
 * `"attachment://name"` naming one of the message's `files`, or an attachment (an
 * Attachment, or its id). Never a URL: nothing is ever fetched from a third party. */
export type PictureSource = FileToSend | Blob | Attachment | string;

/** An embed as the protocol has it; pictures are attachment ids of the same message. */
export interface EmbedData {
  type?: "rich" | "link";
  site_name?: string;
  large?: boolean;
  video?: { kind: "youtube" | "vimeo"; id: string };
  title?: string;
  description?: string;
  /** The title's link, `https://` only. */
  url?: string;
  /** `0xRRGGBB`. */
  color?: number;
  /** ms since the epoch. */
  timestamp?: number;
  author?: { name: string; url?: string; icon?: string };
  footer?: { text: string; icon?: string };
  image?: string;
  thumbnail?: string;
  fields?: { name: string; value: string; inline?: boolean }[];
}

export interface EmbedFieldData {
  name: string;
  value: string;
  inline?: boolean;
}

/** A rich embed, built with chained setters. Up to 10 per message; limits as the protocol's
 * (title 256, description 4 096, 25 fields, 6 000 characters in all). */
export class EmbedBuilder {
  constructor(data?: EmbedData | Embed);
  static from(other: EmbedBuilder | Embed | EmbedData): EmbedBuilder;
  /** The protocol's fields; pictures still to upload are not in it yet. */
  readonly data: EmbedData;
  setTitle(title: string | null): this;
  setDescription(description: string | null): this;
  /** `https://` only. */
  setURL(url: string | null): this;
  setColor(color: number | `#${string}` | [number, number, number] | null): this;
  /** Now when not given. */
  setTimestamp(time?: Date | number | null): this;
  setAuthor(author: { name: string; url?: string; icon?: PictureSource } | null): this;
  setFooter(footer: { text: string; icon?: PictureSource } | null): this;
  setImage(picture: PictureSource | null): this;
  setThumbnail(picture: PictureSource | null): this;
  addFields(...fields: (EmbedFieldData | EmbedFieldData[])[]): this;
  setFields(...fields: (EmbedFieldData | EmbedFieldData[])[]): this;
  spliceFields(index: number, deleteCount: number, ...fields: (EmbedFieldData | EmbedFieldData[])[]): this;
  toJSON(): EmbedData;
}

/** An embed on a message, as received. Pictures are the message's attachments (`null` when
 * the message object does not have them, as on an edit's event; `data` has their ids). */
export class Embed {
  readonly type: "rich" | "link";
  readonly siteName: string | null;
  readonly large: boolean;
  readonly video: { kind: "youtube" | "vimeo"; id: string } | null;
  readonly message: Message;
  readonly data: EmbedData;
  readonly title: string | null;
  readonly description: string | null;
  readonly url: string | null;
  readonly color: number | null;
  readonly hexColor: string | null;
  readonly timestamp: Date | null;
  readonly fields: { name: string; value: string; inline: boolean }[];
  readonly author: { name: string; url: string | null; icon: Attachment | null } | null;
  readonly footer: { text: string; icon: Attachment | null } | null;
  readonly image: Attachment | null;
  readonly thumbnail: Attachment | null;
  toJSON(): EmbedData;
}

/** Text, an embed, or a whole message. Content may be empty beside embeds or files; files
 * and embed pictures are 10 at most in all. */
export type MessageOptions =
  | string
  | EmbedBuilder
  | {
      content?: string;
      embeds?: (EmbedBuilder | EmbedData)[];
      /** One sender-made link preview, in place of embeds. Its image uploads after files. */
      linkPreview?: LinkPreview;
      files?: (FileToSend | Blob)[];
      reply?: Message | string;
      /** Who it notifies (each once; ≤ 50 members, ≤ 20 roles). The content only shows
       * mentions (`userMention`, `roleMention`); nothing in it notifies on its own. */
      mentions?: MentionsInput;
      /** Lets the mentions the content shows notify, all of a kind (`parse`) or
       * these ids only (`users`, `roles`). */
      allowedMentions?: AllowedMentions;
      /** Keep the files and pictures on the host for good (`KEEP_FILES`). By default
       * (`false`, even for an administrator) they are relay-only: on the file servers until
       * `community.relayTtlSeconds` runs out, the host holding only their descriptions. */
      keep?: boolean;
      /** Up to 3 of the community's stickers (ids or Expressions), none twice; checked
       * against `community.stickers` before anything leaves. A message of stickers needs no
       * text. */
      stickers?: (Expression | string)[];
      /** How far each upload got. The files go up one after another; each, in turn, tells
       * `{ file, sent: 0, total }` as it starts, before any byte leaves, then steps in
       * between (about every 1% of a relay-only file as its chunks leave, every 5% of a kept
       * one), only ever further, and `{ file, sent: total, total }` exactly once, when it is
       * up and the host has it. `file` is the index in `files` (a file given twice is told
       * for both); an embed picture that is none of `files` counts on after them, in the
       * order the embeds name them. `total` is the file's size in bytes. A call that throws
       * is reported and the post goes on. */
      onUploadProgress?: (progress: UploadProgress) => void;
    };

/** `MessageOptions.onUploadProgress`'s argument. */
export interface UploadProgress {
  /** The index in `files`; an embed picture that is none of them counts on after them. */
  file: number;
  /** Bytes of the file gone out: `0` as it starts, `total` once it is up. */
  sent: number;
  /** The file's size in bytes. */
  total: number;
}

/** What `sendPending` takes: `send`'s options without files and embeds. */
export interface PendingMessageOptions {
  content?: string;
  reply?: Message | string;
  mentions?: MentionsInput;
  allowedMentions?: AllowedMentions;
  stickers?: (Expression | string)[];
}

/** `messages.around`'s answer. */
export interface MessageWindow {
  /** Oldest first. */
  messages: Collection<string, Message>;
  hasMoreBefore: boolean;
  hasMoreAfter: boolean;
  /** The member's floor: nothing at or below it can be read. */
  floor: number;
  /** The sequence asked for is among `messages`. */
  found: boolean;
}

/** Who a post notifies: ids, or the Member and Role objects. The host drops `everyone`, and
 * roles that are not mentionable, without `MENTION_EVERYONE`, and members not in the
 * community. */
export interface MentionsInput {
  everyone?: boolean;
  members?: (Member | string)[];
  /** Same as `members`. */
  users?: (Member | string)[];
  roles?: (Role | string)[];
}

/** Which of the mentions the content shows notify. */
export interface AllowedMentions {
  parse?: ("users" | "roles" | "everyone")[];
  users?: (Member | string)[];
  roles?: (Role | string)[];
}

/** The protocol's mentions object. */
export interface MentionsData {
  everyone: boolean;
  members: string[];
  roles: string[];
}

/** Who a message mentions, as the host honoured them. */
export class MessageMentions {
  readonly everyone: boolean;
  readonly memberIds: string[];
  readonly roleIds: string[];
  /** id → Member, from the community cache (partial until it has them). */
  readonly members: Collection<string, Member>;
  /** Same as `members`. */
  readonly users: Collection<string, Member>;
  readonly roles: Collection<string, Role>;
  readonly empty: boolean;
  /** Whether `target` is named, mentioned by `@everyone`, or (a member) by one of its roles. */
  has(target: Member | Role | string, options?: { ignoreEveryone?: boolean; ignoreRoles?: boolean }): boolean;
  toJSON(): MentionsData;
}

/** `<@id>`: the text that shows a member mention. */
export function userMention(member: Member | string): string;
/** Same as `userMention`. */
export function memberMention(member: Member | string): string;
/** `<@&id>`: the text that shows a role mention. */
export function roleMention(role: Role | string): string;
export const everyoneMention: "@everyone";
/** The mentions the text shows: `<@id>`, `<@!id>`, `<@&id>`, `@everyone`; each id once,
 * at most 50 members and 20 roles. */
export function parseMentions(content: string): MentionsData;
export const MentionLimits: { readonly members: 50; readonly roles: 20 };

/** New text, an embed, or `{ content?, embeds?, mentions?, allowedMentions? }`: text not
 * given stays; `embeds` replaces them all (`[]` removes them) and may show only attachments
 * the message has. */
export type MessageEditOptions =
  | string
  | EmbedBuilder
  | {
      content?: string;
      embeds?: (EmbedBuilder | EmbedData)[] | null;
      /** As `send`'s. With neither this nor `allowedMentions` the message keeps its mentions
       * (the edit sends none, and the host leaves them). With either, the ones named replace
       * them all: `{}` or nothing the content shows clears them, `@everyone` too. Naming
       * anyone needs SEND_MESSAGES and counts against the mentions rate limit
       * (`RATE_LIMITED`). zaun-host 0.4.0 or newer; an older host ignores it. */
      mentions?: MentionsInput;
      /** As `send`'s, applied to the text the message is left with (the new `content`, or
       * its own). */
      allowedMentions?: AllowedMentions;
    };

export class Channel {
  /** Newest pins first; use the last pinned_at as the next before cursor. */
  pins(options?: { before?: number; limit?: number }): Promise<{ pins: { pinned_at: number; pinned_by: string; message: Message }[]; hasMore: boolean }>;
  /** Up to 100 ids, in this channel; needs ManageMessages. */
  bulkDelete(ids: (string | Message)[], reason?: string): Promise<string[]>;
  /** Posts up to 3 of the community's stickers, with optional text (`send({ content,
   * stickers })`). */
  sendStickers(stickers: Array<Expression | string>, content?: string): Promise<Message>;
  readonly client: Client;
  readonly community: Community;
  readonly id: string;
  readonly name: string;
  readonly type: "text" | "announcement" | "voice" | "category" | "forum" | "stage";
  readonly topic: string | null;
  readonly position: number;
  readonly parent: Channel | null;
  /** Unread: events the host reported above this client's cursor. While another channel is
   * viewed (`client.setViewing`), the host sends this one's only as counts and mentions;
   * viewing it reads them and brings this back to 0. */
  readonly unread: number;
  /** Unread posts: new messages by other members the host counted while another channel was
   * viewed (a host with `activity.counts`; 0 from an older one). A badge that counts
   * messages, not events; viewing the channel brings it back to 0. */
  readonly unreadPosts: number;
  /** Of `unreadPosts`, those that mention this member (each also came at once as a
   * `messageCreate`, so notify from that). */
  readonly unreadMentions: number;
  /** A voice channel's capacity, `min(user_limit, mesh_max)` with the host's `mesh_max` from
   * its welcome; `null` for another kind, or while the welcome named no voice. */
  readonly voiceCapacity: number | null;
  /** A voice channel's Opus bitrate in bits per second, which everyone in it encodes at (the
   * host's default unless a manager set one); `null` for another kind. */
  readonly bitrate: number | null;
  /** Who is in this voice channel now. */
  readonly members: Collection<string, Member>;
  readonly messages: {
    /** A page, oldest first: the newest below `before` (or of all), or the oldest above
     * `after`. */
    fetch(options?: { before?: number | null; after?: number | null; limit?: number }): Promise<Collection<string, Message>>;
    /** About `limit` (2–100, default 50) messages around sequence `sequence`, oldest first,
     * to open the channel at it; read on with `fetch({ before })` and `fetch({ after })`.
     * `found` is false for a deleted message or one at or below the member's floor (the
     * window then starts at the oldest it may read). */
    around(sequence: number, limit?: number): Promise<MessageWindow>;
  };
  /** `messages.around(sequence, limit)`. */
  historyAround(sequence: number, limit?: number): Promise<MessageWindow>;
  readonly data: any;
  /** Who sees typing here (specification §10.5). */
  readonly typingMode: "named" | "anonymous" | "off";
  /** Who else is typing now, or `null`; anonymous channels give only a count (3 = three or more). */
  readonly typing: { kind: "named"; member_ids: string[] } | { kind: "anonymous"; count: 1 | 2 | 3 } | null;
  /** Says this member is typing; `false` (nothing sent) where typing is `off`. */
  startTyping(): boolean;
  /** Says this member stopped typing (the draft emptied, the composer blurred). */
  stopTyping(): boolean;
  /** Posts through the outbox and returns its `pending` number at once: text, or a reply,
   * mentions and stickers as `send` takes them. Stored before it leaves, sent once whatever
   * the network or a restart does; the outcome is the `messageSent` / `messageSendFailed`
   * event with that number. Files and embeds are refused (`bad_argument`): post them with
   * `send`. */
  sendPending(options: string | PendingMessageOptions): number;
  /** typing: says this client views this channel, so others' typing here reaches it (one
   * channel per community; `client.setViewing(community, null)` clears it). `false` when the
   * ids are not valid. */
  view(): boolean;
  /** typing: sets who sees typing here (`MANAGE_CHANNELS`). */
  setTypingMode(mode: "named" | "anonymous" | "off"): Promise<void>;
  /** Sets a voice channel's Opus bitrate, 8000 to 128000 bits per second
   * (`MANAGE_CHANNELS`); `null` goes back to the host's default. */
  setBitrate(bitrate: number | null): Promise<void>;
  isText(): boolean;
  isVoice(): boolean;
  isCategory(): boolean;
  send(options: MessageOptions): Promise<Message>;
  /** Runs a bot command here: a command object, its id, or a slash command's name (`"help"`,
   * looked up in `community.commands`; rejects when no bot or several have it). Resolves with
   * the interaction id (answers come as events). */
  invokeCommand(command: ApplicationCommandData | string, options?: OptionValueData[], target?: string): Promise<string>;
  /** Clicks a button, or chooses `values` in a select, of bot message `message` (its id). */
  click(message: string, customId: string, values?: string[]): Promise<string>;
  /** Asks for suggestions for the option marked `focused`; they come as `autocomplete`. */
  autocomplete(command: ApplicationCommandData | string, options: OptionValueData[]): Promise<string>;
  /** Submits a modal from `modalOpen` (its `interaction` is `modal`). */
  submitModal(modal: string, customId: string, components: { custom_id: string; value?: string; values?: string[] }[]): Promise<string>;
  /** Joins this voice channel (browsers with WebRTC only). Relayed through the host's TURN
   * server unless `allowDirect`, and sealed end to end. `consent` is the most revealing
   * `ice_policy` the user agreed to join under on this host (ask with `voiceConsentText`,
   * remember it per host): without it, or under a host that reveals more, this rejects with
   * code `voice_consent`, `policy` and `question` before the host hears of the join. */
  join(options?: { track?: MediaStreamTrack | null; selfMute?: boolean; selfDeaf?: boolean; allowDirect?: boolean; consent?: IcePolicy }): Promise<VoiceConnection>;
  delete(): Promise<void>;
  /** DM: a direct message, not a community channel. */
  readonly isDM: boolean;
  /** DM: the other participant of a direct message, or null. */
  readonly recipient: Member | null;
  /** DM: closes a direct message for this member. */
  closeDm(): Promise<void>;
}

export class Attachment {
  readonly message: Message;
  readonly id: string;
  readonly name: string;
  readonly size: number;
  readonly contentType: string;
  /** The protocol's record; `keep()` and `Message.applyAttachmentUpdate` replace it. */
  data: AttachmentData;
  readonly availability: Availability;
  /** A relay-only attachment's end; `null` for a kept one. */
  readonly expiresAt: Date | null;
  /** Hints only, for a placeholder: use the decoded file's own size once it loads. */
  readonly width: number | null;
  readonly height: number | null;
  readonly durationMs: number | null;
  /** The ThumbHash's bytes, to decode with a ThumbHash library; a hint only. */
  readonly preview: Uint8Array | null;
  /** Whether it expired at `now` (ms or a Date; this moment by default). */
  isExpired(now?: number | Date): boolean;
  /** Keeps this relay-only attachment on the host for good (`KEEP_FILES`) and takes the
   * host's record (`relay` while the host fetches it); `attachmentUpdate` follows. */
  keep(): Promise<this>;
  /** The bytes, checked against the attachment's size and SHA3-256. */
  download(): Promise<Uint8Array>;
  /** The file to read while it downloads, once its first chunk is here and the file's length
   * is the attachment's. The host's download permission and limits apply as for `download`. */
  open(): Promise<AttachmentReader>;
}

/** An attachment read while it downloads. Every byte a read gives is plaintext of a chunk
 * whose SHA-256 the file's description (sent by the host over the post-quantum connection)
 * named. The attachment's own SHA3-256, and XFTP's whole-file digest and tag, are checked
 * once every chunk was read in order: `verified()`. */
export class AttachmentReader {
  readonly attachment: Attachment;
  readonly raw: RawAttachmentReader;
  /** The attachment's size in bytes. */
  readonly size: number;
  /** Up to `length` bytes from `offset`: fewer when the range runs past what is downloaded,
   * none at the end. Waits for the first chunk the range needs. `signal` gives it up
   * (`aborted`); a failed check rejects with `mismatch`, a closed reader with `closed`. */
  read(offset: number, length: number, signal?: AbortSignal): Promise<Uint8Array>;
  /** Resolves once every chunk went through the whole-file checks and the file's size and
   * SHA3-256 are the attachment's; rejects with `mismatch` (and fails every read after) when
   * not, or with why the download stopped. */
  verified(): Promise<void>;
  /** Encrypted bytes fetched so far (again after an eviction) and of the whole file. */
  progress(): { fetched: number; total: number };
  /** Stops the download; waiting and later reads reject with `closed`. */
  close(): void;
}

export class Message {
  readonly kind: "default" | "pin";
  readonly reference: string | null;
  pinned: boolean;
  pin(): Promise<this>;
  unpin(): Promise<this>;
  readonly client: Client;
  readonly community: Community;
  readonly channel: Channel;
  readonly id: string;
  content: string;
  readonly authorId: string | null;
  readonly author: Member | null;
  readonly mine: boolean;
  readonly sequence: number | null;
  readonly createdAt: Date | null;
  readonly editedAt: Date | null;
  readonly replyTo: string | null;
  readonly attachments: Collection<string, Attachment>;
  /** Takes an attachment's new record (`attachmentUpdate`'s) when it is one of this
   * message's: a kept one is `stored` and no longer expires. Answers whether it was. */
  applyAttachmentUpdate(data: AttachmentData): boolean;
  /** Its embeds; on a partial message `null` when the event did not say (an edit that left
   * them as they were). */
  embeds: Embed[] | null;
  /** Known only by what an event said (no history is kept): its id, and for an edit its new
   * text and author. It still acts: reply, edit, delete, react. */
  readonly partial: boolean;
  /** A bot's buttons, selects and layout; `null` on a partial message. */
  readonly components: ComponentData[] | null;
  /** MessageFlags bits. */
  readonly flags: number;
  /** The interaction a bot's reply answers. */
  readonly interaction: {
    interaction_id: string;
    type: number;
    name?: string;
    member_id: string;
    /** The slash command's options as given (subcommands nested; attachment options left
     * out; absent over 2 KiB or from an older host), to run the same command again. */
    options?: InteractionOption[];
  } | null;
  /** A deferred bot reply still "thinking…". */
  readonly loading: boolean;
  /** Who it mentions; `null` on a partial message whose event did not say (an edit that
   * left them as they were). On a message `send` returns, and after an `edit` that named
   * some, the ones asked for (the host may have dropped some). */
  mentions: MessageMentions | null;
  /** Whether it mentions this client's member: by id, by one of its roles, or `@everyone`. */
  readonly mentionsMe: boolean;
  /** Sent with SuppressNotifications: its mentions notify nobody. */
  readonly silent: boolean;
  /** Clicks a button, or chooses `values` in a select; resolves with the interaction id. */
  click(customId: string, values?: string[]): Promise<string>;
  reply(options: MessageOptions): Promise<Message>;
  /** Resolves with this message, its `content`, `embeds` and (when the edit named any)
   * `mentions` as sent. */
  edit(options: MessageEditOptions): Promise<Message>;
  delete(): Promise<void>;
  react(emoji: string): Promise<void>;
  unreact(emoji: string): Promise<void>;
  /** Reacts with a community emoji (`<:name:id>`) or a Unicode emoji. */
  reactWith(emoji: Expression | string): Promise<void>;
  /** Sticker ids, in order. */
  readonly stickerIds: string[];
  /** Each sticker from the catalogue; null for a deleted one (show a placeholder). */
  readonly stickers: Array<Expression | null>;
}

export class Member {
  readonly avatar: Avatar | null;
  /** Plain text (clients may render the messages' markdown); null when none. */
  readonly bio: string | null;
  readonly banner: Avatar | null;
  /** 0 (top) – 100 (bottom): the part of the banner shown in a wider strip; 50 by default. */
  readonly bannerFocus: number;
  bannerBytes(): Promise<Uint8Array | null>;
  bannerUrl(): Promise<string | null>;
  /** MANAGE_NICKNAMES, above the member; audited. */
  resetProfile(options: { bio?: boolean; banner?: boolean; reason?: string }): Promise<unknown>;
  resetAvatar(reason?: string): Promise<unknown>;
  avatarBytes(): Promise<Uint8Array | null>;
  /** Uses the expression URL cache; releaseExpressionUrls frees these URLs too. */
  avatarUrl(): Promise<string | null>;
  readonly client: Client;
  readonly community: Community;
  readonly id: string;
  /** The cache does not have this member yet (`community.members.fetch()`). */
  readonly partial: boolean;
  readonly displayName: string;
  readonly joinedAt: Date | null;
  readonly timedOutUntil: Date | null;
  readonly isTimedOut: boolean;
  /** presence: status and activity (`offline` when unknown). */
  readonly presence: Presence;
  /** Custom status text and emoji, if set. */
  readonly statusText: string | null;
  readonly statusEmoji: string | null;
  readonly isMe: boolean;
  readonly roles: Collection<string, Role> & { add(role: Role | string): Promise<void>; remove(role: Role | string): Promise<void> };
  readonly data: any;
  permissions(channel?: Channel | string): Permissions;
  /** The bot this member is, if it is one. */
  readonly botId: string | null;
  readonly isBot: boolean;
  /** Whether this member may use bot `command` in `channel`, as the cache sees it. */
  canUse(command: ApplicationCommandData, channel?: Channel | string): boolean;
  kick(reason?: string): Promise<void>;
  ban(reason?: string): Promise<void>;
  /** For `ms` milliseconds; `null` lifts it. */
  timeout(ms: number | null, reason?: string): Promise<void>;
  fingerprint(): string | null;
  /** `<@id>`: the text that shows a mention of this member. */
  mention(): string;
  /** DM: the direct message with this member, opened if needed. Rejects with
   * `FORBIDDEN` (`dms_closed`) or `RATE_LIMITED` (`dms`). */
  dm(): Promise<Channel>;
  /** DM: sends this member a direct message. */
  send(options: MessageOptions): Promise<Message>;
}

export class Role {
  readonly community: Community;
  readonly id: string;
  readonly name: string;
  readonly color: number | null;
  readonly position: number;
  readonly permissions: Permissions;
  /** The bot whose managed role this is. */
  readonly managedBy: string | null;
  /** `<@&id>`: the text that shows a mention of this role. */
  mention(): string;
  delete(): Promise<void>;
}

export interface VoiceEvents {
  joined: [participant: any];
  updated: [participant: any];
  left: [event: { member: Member; reason: unknown }];
  connected: [event: { member: Member }];
  /** Browsers: a participant's audio, to play. */
  track: [event: { member: Member; stream: MediaStream }];
  /** Browsers: a participant's camera or screen share started (`stream`, its one video
   * track, once its first frame opened), or ended (null: its flag went off, it left, or the
   * connection closed). Only from a participant whose `self_video` (camera) or `self_stream`
   * (screen) is on; frames that come without it are dropped unopened. */
  video: [event: { member: Member; kind: "camera" | "screen"; stream: MediaStream | null }];
  /** Node.js and Bun: one opened Opus frame (48 kHz) from a participant. */
  audio: [event: { member: Member; frame: Uint8Array }];
  rekeyed: [event: { epoch: number }];
  /** The channel's Opus bitrate changed (bits per second); a browser already encodes at it. */
  bitrate: [event: { bitrate: number }];
  keyChanged: [event: { member: Member }];
  ended: [event: { reason: unknown; moved_to: string | null }];
  warning: [event: { detail: string }];
}

export class VoiceConnection {
  readonly channel: Channel;
  readonly community: Community;
  readonly canSend: boolean;
  /** The channel's Opus bitrate in bits per second: a browser encodes its track at it; Node.js
   * and Bun encode what they send at it. */
  readonly bitrate: number;
  /** Audio frames sealed and sent, opened and refused since the join; `video*` count camera
   * and screen frames together. */
  stats(): {
    sent: number;
    received: number;
    refused: number;
    videoSent: number;
    videoReceived: number;
    videoRefused: number;
  };
  on<E extends keyof VoiceEvents>(name: E, f: (...args: VoiceEvents[E]) => void): this;
  off<E extends keyof VoiceEvents>(name: E, f: (...args: VoiceEvents[E]) => void): this;
  /** Browsers: sends `track`, or nothing with null. */
  setTrack(track: MediaStreamTrack | null): void;
  /** Node.js and Bun: sends one Opus packet, sealed for each peer, in real time; returns to
   * how many peers it went. */
  sendAudio(frame: Uint8Array): number;
  /** Node.js and Bun: plays an Ogg Opus file (bytes, or a path in Node.js) in real time. */
  play(file: Uint8Array | string): { finished: Promise<void>; stop(): void };
  /** Announces flags only (`self_video`, `self_stream`); turning one off also stops what
   * `setVideoTrack` sends for it. */
  setVideo(options?: { video?: boolean | null; stream?: boolean | null }): Promise<void>;
  /** Browsers: sends `track` as this member's camera or screen share (sealed for each peer,
   * like audio), or stops it with null. Announces the matching flag first (self_video /
   * self_stream); rejects with the host's error (e.g. FORBIDDEN without the Video
   * permission) and sends nothing. A track that ends (the browser's "Stop sharing", an
   * unplugged camera) stops it as null would. The host clearing the flag (Video lost) stops
   * it too, with an `updated` event for this member. Peers on zaun-client 0.11.0 or older and
   * bots are sent no video. */
  setVideoTrack(kind: "camera" | "screen", track: MediaStreamTrack | null): Promise<void>;
  mute(on?: boolean): Promise<void>;
  unmute(): Promise<void>;
  deafen(on?: boolean): Promise<void>;
  undeafen(): Promise<void>;
  disconnect(): Promise<void>;
}

export interface VoiceState {
  member: Member;
  channel: Channel | null;
  joined: boolean;
  left: boolean;
  /** Why they left; null unless `left`. */
  reason: string | null;
  /** Where a moderator moved them; null unless `left`. */
  movedTo: Channel | null;
  /** Mute and deafen: null when they left (a leave does not say). */
  selfMute: boolean | null;
  selfVideo: boolean | null;
  selfStream: boolean | null;
  selfDeaf: boolean | null;
  serverMute: boolean | null;
  serverDeaf: boolean | null;
}

export interface ClientEvents {
  pinsUpdated: [event: { community: Community; channel: Channel; message_id: string; pinned: boolean; pinned_at?: number; pinned_by?: string }];
  memberBanned: [event: CommunityToolEvent<{ member_id: string; reason?: string }>];
  memberUnbanned: [event: CommunityToolEvent<{ member_id: string; reason?: string }>];
  inviteCreated: [event: CommunityToolEvent<{ invite_id: string; channel_id?: string; max_uses?: number; expires_at?: number }>];
  inviteUsed: [event: CommunityToolEvent<{ invite_id: string; member_id: string }>];
  automodRulesUpdated: [event: CommunityToolEvent<{ rule_id: string; rule?: AutomodRule }>];
  automodAlert: [event: CommunityToolEvent<{ rule_id: string; rule_name: string; trigger: AutomodTrigger["t"]; member_id: string; source: string; source_channel_id?: string; message_id?: string; matched: string; actions: string[]; timeout_until?: number }>];
  commandPermissionsUpdated: [event: CommunityToolEvent<CommandPermissions>];
  /** The host's raid or repeated-abuse notice, delivered to the owner and safety managers. */
  safetyAlert: [event: CommunityToolEvent<{ kind: "raid" | "abuse"; member_id?: string; count: number; window_s: number; until: number; suggestion?: string }>];
  ready: [community: Community];
  messageCreate: [message: Message];
  messageUpdate: [message: Message];
  messageDelete: [message: Message, by: Member | null];
  messageDeleteBulk: [messages: Message[], channel: Channel | null];
  messageReactionAdd: [reaction: { emoji: string; message: Message }, member: Member];
  messageReactionRemove: [reaction: { emoji: string; message: Message }, member: Member];
  channelCreate: [channel: Channel];
  channelUpdate: [channel: Channel];
  channelDelete: [channel: Channel];
  roleCreate: [role: Role];
  roleUpdate: [role: Role];
  roleDelete: [role: Role];
  memberAdd: [member: Member];
  memberUpdate: [member: Member];
  memberRemove: [member: Member, reason: unknown];
  communityUpdate: [community: Community];
  /** This member left, or was kicked or banned, and the community is forgotten here. A
   * removal while this client was away arrives on its next session (a host after 0.4.0 says
   * it again after the welcome; a 0.4.0 host does not, and the community stays unreachable
   * until it is joined again). `reason.t`: `"left"`, `"kicked"`, `"banned"`, `"rejected"`, `"expired"`. */
  communityDelete: [community: Community, reason: { t: "kicked" | "banned" | "left" | "rejected" | "expired" }];
  voiceStateUpdate: [state: VoiceState];
  /** Who else is typing: the host's whole list, which replaces the one shown (never merge).
   * `members` in a named channel; in an anonymous one `members` is empty and `count` is 0 to 3
   * (three or more). Empty (`count` 0) when nobody types any more. `seq` grows with every list;
   * an older one is never emitted. Clear a member's typing yourself on its `messageCreate`. */
  typingStart: [typing: { channel: Channel; anonymous: boolean; count: number; members: Member[]; seq: number }];
  communityMoving: [community: Community, host: string];
  communityMoved: [community: Community, host: string];
  communityMoveRefused: [community: Community, code: string];
  disconnect: [community: Community];
  /** The host that answered for a community is not delegated the address dialled: it may be
   * relaying or impersonating the community's host. Nothing secret was sent and it is not
   * tried again (until a restart); tell the user. A join or creation rejects with code
   * `host_not_delegated` instead. */
  hostNotDelegated: [community: Community];
  /** Something is wrong with a community's connection that waiting alone may not mend: no
   * welcome from its host for a minute while relays are reachable (most often a ratchet out
   * of step after this browser restored an older copy of its store), the host's messages fail
   * to decrypt, post-quantum did not come back after a re-sync, or SimpleX refused to send.
   * Told once, until `connectionRepaired`; repairs follow by themselves. */
  connectionProblem: [problem: { community: Community; problem: ConnectionProblem }];
  /** A repair started: a new ratchet with the host, then a new hello. `attempt` counts the
   * repairs since the connection last worked; `manual` for `repairConnection()`. */
  connectionRepairing: [repair: { community: Community; manual: boolean; attempt: number }];
  /** A repair did not bring the welcome back in time, or could not start; another follows
   * (each later than the last, up to an hour apart). `detail` is for people and logs. */
  connectionBroken: [broken: { community: Community; detail: string }];
  /** The connection works again (its welcome verified) after a problem was told. */
  connectionRepaired: [community: Community];
  /** DM: a direct message became known (opened by either side, or on load). */
  dmCreate: [channel: Channel, recipient: Member];
  /** DM: this member closed a direct message. */
  dmDelete: [channel: Channel];
  /** The channel's events were older than the host keeps (`RESYNC_REQUIRED`): new ones arrive
   * again, but what came in between is only in its history. Drop what was shown of it and
   * page `channel.messages.fetch()` again. */
  channelResync: [channel: Channel];
  offline: [];
  online: [];
  warning: [warning: { detail: string }];
  change: [];
  raw: [update: { community: string; channel: string | null; actor: string | null; type: string; event: unknown }];
  /** The community's bots and their commands loaded (just after `ready`). */
  appsReady: [community: Community];
  /** presence: who is online loaded (after `ready`). */
  presencesReady: [community: Community];
  /** presence: a member's status or activity changed. */
  presenceUpdate: [presence: Presence & { member: Member }];
  commandsUpdate: [community: Community, botId: string];
  botUpdate: [community: Community, card: BotCard];
  botRemove: [community: Community, botId: string, member: Member];
  /** A custom emoji or sticker was created or changed (`community.expressions` has it). */
  expressionCreate: [community: Community, expression: Expression];
  expressionUpdate: [community: Community, expression: Expression];
  /** Deleted: messages keep its id (`:name:` text for an emoji, a sticker placeholder). */
  expressionDelete: [community: Community, expressionId: string, kind: "emoji" | "sticker" | null];
  /** As a bot: someone used one of this bot's commands, components or modals. */
  interactionCreate: [interaction: Interaction];
  /** A bot's ephemeral reply: only this member sees it, nothing keeps it; key by `message.id`.
   * A slow bot's "thinking…" comes as one (`op: "created"`, flags `EPHEMERAL | LOADING`); when
   * its answer is public, that answer arrives as a `messageCreate` and the placeholder as
   * `op: "deleted"`. */
  interactionReply: [reply: { community: Community; channel: Channel | null; interaction: string; op: "created" | "updated" | "deleted"; message: Message | null; data: any }];
  modalOpen: [modal: { community: Community; channel: Channel | null; interaction: string; customId: string; title: string; components: ComponentData[] }];
  autocomplete: [suggestions: { community: Community; channel: Channel | null; interaction: string; choices: { name: string; value: string | number }[] }];
  /** An attachment changed: kept for good (`stored`, told to everyone who reads the channel),
   * keeping it failed (still `relay`, with `failure`, the keeper only), or a kept upload's
   * verdict (the uploader only). Messages shown with it take it with
   * `message.applyAttachmentUpdate(update.data)`. */
  attachmentUpdate: [update: { community: Community; channel: Channel | null; data: AttachmentData }];
  /** A user action was refused for now by a rate limit or slowmode, or this client holds it
   * back so the host does not refuse it: it waits in the client (an outbox post's
   * `state.hold` says so too) and goes, in order, once the hold passes. Show "you can send
   * again in …" counting down to `hold.until`; keep the draft. Background reading (history,
   * member lists, sync) waits quietly and is not reported. */
  rateLimited: [hold: RateHold];
  /** A hold reported by `rateLimited` passed: what it held goes now. */
  rateLimitCleared: [hold: RateHold];
  /** Part of an attachment this client is downloading arrived: `received` of `total` bytes
   * (each change of its percentage). The file is still checked once whole. */
  downloadProgress: [progress: { community: Community; attachment: string; received: number; total: number }];
  interactionFail: [failure: { community: Community; channel: Channel | null; interaction: string; reason: "timeout" | "bot_error" | "bot_unavailable" }];
}

export class Client {
  readonly linkEmbeds: true;
  /** This SDK carries end-to-end encrypted camera and screen video in voice
   * (`VoiceConnection.setVideoTrack`, the `video` event); `videoSupport()` says whether this
   * runtime can. */
  readonly voiceVideo: true;
  /** Connection problems are told and repaired (`connectionProblem`, `connectionRepairing`,
   * `connectionBroken`, `connectionRepaired`; `Community.repairConnection()`,
   * `Community.connectionDetails()`). */
  readonly connectionRepair: true;
  static start(options: StartOptions): Promise<Client>;
  /** presence: status and activity in every community; `false` when either is not valid. */
  setPresence(status: "online" | "idle" | "dnd" | "invisible", activity?: Activity | null): boolean;
  /** The channel this client views in `community`, or `null` for none (say it while the page
   * is hidden). The host pushes a channel's events in full only while it is viewed (and
   * mentions anywhere); the others come as unread counts (`channel.unread`) and are read when
   * viewed. It forwards typing only to viewers and tells no one else what a member views;
   * the latest view (or none) is said again after each reconnection. `false` when an id is
   * not valid. */
  setViewing(community: Community | string, channel: Channel | string | null): boolean;
  /** The posts on their way and the failed ones (`channel.sendPending`), oldest first. */
  outbox(): OutboxEntry[];
  /** The rate limit holds in force now, of `community` (a `Community` or its id) or of every
   * community: refusals for now, slowmode, and this client's own pacing under the host's
   * advertised budgets (background ones included). */
  rateLimits(community?: Community | string | null): RateHold[];
  /** Sends failed post `pending` again, as a new post. */
  retryPost(pending: number): Promise<void>;
  /** Drops failed post `pending` from the outbox. */
  discardPost(pending: number): Promise<void>;
  readonly raw: RawClient;
  readonly simplex: SimplexClient;
  readonly communities: Collection<string, Community>;
  /** The communities kept in the store, known as soon as `start` resolves. */
  readonly saved: Collection<string, Community>;
  community(id: string): Community;
  join(invite: string, displayName?: string): Promise<Community>;
  createCommunity(options: { host: string; hostKey: string; name: string; displayName?: string }): Promise<Community>;
  on<E extends keyof ClientEvents>(name: E, f: (...args: ClientEvents[E]) => void): this;
  once<E extends keyof ClientEvents>(name: E, f?: (...args: ClientEvents[E]) => void): Promise<ClientEvents[E][0]>;
  off<E extends keyof ClientEvents>(name: E, f: (...args: ClientEvents[E]) => void): this;
  save(): Uint8Array;
  saveChanges(): Uint8Array;
  close(): Promise<void>;
}
