// zaun-client's JavaScript API (see api.mjs). Ids are base64url strings; data objects use the
// protocol's snake_case names.

import type { RawClient, SimplexClient } from "../pkg/web/zaun_client.js";
export { RawClient, SimplexClient };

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
}

export class ZaunError extends Error {
  /** Lowercase for a local failure (`timeout`, `closed`, `bad_link`, `unsupported`, …), or
   * the host's own code (`FORBIDDEN`, `RATE_LIMITED`, …). */
  code: string;
  /** The command the host refused. */
  command?: string;
  body?: unknown;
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
  | "MuteMembers" | "DeafenMembers" | "MoveMembers" | "ManageReports" | "ManageSafety";
export type PermissionResolvable = bigint | string | Permissions | PermissionResolvable[];

export class Permissions {
  static Flags: Record<PermissionFlag, bigint>;
  static resolve(p: PermissionResolvable): bigint;
  constructor(bits?: PermissionResolvable);
  bitfield: bigint;
  has(flag: PermissionResolvable): boolean;
  toArray(): PermissionFlag[];
}

export class Community {
  readonly client: Client;
  readonly id: string;
  readonly name: string;
  readonly description: string | null;
  readonly isOwner: boolean;
  readonly me: Member | null;
  readonly channels: Collection<string, Channel> & {
    create(name: string, options?: { type?: "text" | "announcement" | "voice" | "category"; parent?: Channel | string }): Promise<Channel>;
  };
  readonly roles: Collection<string, Role> & {
    create(name: string, options?: { permissions?: PermissionResolvable }): Promise<Role>;
  };
  readonly members: Collection<string, Member> & { fetch(): Promise<Collection<string, Member>> };
  /** The cache as plain data. */
  readonly data: any;
  channel(id: string): Channel;
  member(id: string): Member;
  role(id: string): Role;
  createInvite(options?: { maxUses?: number; expiresIn?: number }): Promise<string>;
  leave(): Promise<void>;
  /** DM: this member's open direct messages with bots, from the cache. */
  readonly dms: Channel[];
  /** DM: reloads the open DMs from the host. */
  fetchDms(): Promise<Channel[]>;
  /** DM: whether bots may open DMs with this member. */
  dmSettings(): Promise<DmSettings>;
  setDmsFromBots(allow: boolean): Promise<DmSettings>;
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

export interface FileToSend {
  name: string;
  data: Uint8Array | ArrayBuffer | Blob;
  /** Guessed from the name when not given. */
  contentType?: string;
}

/** An embed's picture: a file to upload with the message (PNG, JPEG, GIF or WebP), a
 * `"attachment://name"` naming one of the message's `files`, or an attachment (an
 * Attachment, or its id). Never a URL: nothing is ever fetched from a third party. */
export type PictureSource = FileToSend | Blob | Attachment | string;

/** An embed as the protocol has it; pictures are attachment ids of the same message. */
export interface EmbedData {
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

/** A rich embed, built like discord.js's. Up to 10 per message; limits as the protocol's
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
      files?: (FileToSend | Blob)[];
      reply?: Message | string;
    };

/** New text, an embed, or `{ content?, embeds? }`: text not given stays; `embeds` replaces
 * them all (`[]` removes them) and may show only attachments the message has. */
export type MessageEditOptions =
  | string
  | EmbedBuilder
  | { content?: string; embeds?: (EmbedBuilder | EmbedData)[] | null };

export class Channel {
  readonly client: Client;
  readonly community: Community;
  readonly id: string;
  readonly name: string;
  readonly type: "text" | "announcement" | "voice" | "category" | "forum" | "stage";
  readonly topic: string | null;
  readonly position: number;
  readonly parent: Channel | null;
  /** Who is in this voice channel now. */
  readonly members: Collection<string, Member>;
  readonly messages: { fetch(options?: { before?: number; limit?: number }): Promise<Collection<string, Message>> };
  readonly data: any;
  isText(): boolean;
  isVoice(): boolean;
  isCategory(): boolean;
  send(options: MessageOptions): Promise<Message>;
  /** Joins this voice channel (browsers with WebRTC only). Relayed through the host's TURN
   * server unless `allowDirect`, and sealed end to end. */
  join(options?: { track?: MediaStreamTrack | null; selfMute?: boolean; selfDeaf?: boolean; allowDirect?: boolean }): Promise<VoiceConnection>;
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
  /** The bytes, checked against the attachment's size and SHA3-256. */
  download(): Promise<Uint8Array>;
}

export class Message {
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
  /** Its embeds; on a partial message `null` when the event did not say (an edit that left
   * them as they were). */
  embeds: Embed[] | null;
  /** Known only by what an event said (no history is kept): its id, and for an edit its new
   * text and author. It still acts: reply, edit, delete, react. */
  readonly partial: boolean;
  reply(options: MessageOptions): Promise<Message>;
  edit(options: MessageEditOptions): Promise<Message>;
  delete(): Promise<void>;
  react(emoji: string): Promise<void>;
  unreact(emoji: string): Promise<void>;
}

export class Member {
  readonly client: Client;
  readonly community: Community;
  readonly id: string;
  /** The cache does not have this member yet (`community.members.fetch()`). */
  readonly partial: boolean;
  readonly displayName: string;
  readonly joinedAt: Date | null;
  readonly timedOutUntil: Date | null;
  readonly isTimedOut: boolean;
  readonly isMe: boolean;
  readonly roles: Collection<string, Role> & { add(role: Role | string): Promise<void>; remove(role: Role | string): Promise<void> };
  readonly data: any;
  permissions(channel?: Channel | string): Permissions;
  kick(reason?: string): Promise<void>;
  ban(reason?: string): Promise<void>;
  /** For `ms` milliseconds; `null` lifts it. */
  timeout(ms: number | null, reason?: string): Promise<void>;
  fingerprint(): string | null;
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
  delete(): Promise<void>;
}

export interface VoiceEvents {
  joined: [participant: any];
  updated: [participant: any];
  left: [event: { member: Member; reason: unknown }];
  connected: [event: { member: Member }];
  /** Browsers: a participant's audio, to play. */
  track: [event: { member: Member; stream: MediaStream }];
  /** Node.js and Bun: one opened Opus frame (48 kHz) from a participant. */
  audio: [event: { member: Member; frame: Uint8Array }];
  rekeyed: [event: { epoch: number }];
  keyChanged: [event: { member: Member }];
  ended: [event: { reason: unknown; moved_to: string | null }];
  warning: [event: { detail: string }];
}

export class VoiceConnection {
  readonly channel: Channel;
  readonly community: Community;
  readonly canSend: boolean;
  stats(): { sent: number; received: number; refused: number };
  on<E extends keyof VoiceEvents>(name: E, f: (...args: VoiceEvents[E]) => void): this;
  off<E extends keyof VoiceEvents>(name: E, f: (...args: VoiceEvents[E]) => void): this;
  /** Browsers: sends `track`, or nothing with null. */
  setTrack(track: MediaStreamTrack | null): void;
  /** Node.js and Bun: sends one Opus packet, sealed for each peer, in real time; returns to
   * how many peers it went. */
  sendAudio(frame: Uint8Array): number;
  /** Node.js and Bun: plays an Ogg Opus file (bytes, or a path in Node.js) in real time. */
  play(file: Uint8Array | string): { finished: Promise<void>; stop(): void };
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
  selfDeaf: boolean | null;
  serverMute: boolean | null;
  serverDeaf: boolean | null;
}

export interface ClientEvents {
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
  communityDelete: [community: Community, reason: unknown];
  voiceStateUpdate: [state: VoiceState];
  communityMoving: [community: Community, host: string];
  communityMoved: [community: Community, host: string];
  communityMoveRefused: [community: Community, code: string];
  disconnect: [community: Community];
  /** DM: a direct message became known (opened by either side, or on load). */
  dmCreate: [channel: Channel, recipient: Member];
  /** DM: this member closed a direct message. */
  dmDelete: [channel: Channel];
  offline: [];
  online: [];
  warning: [warning: { detail: string }];
  change: [];
  raw: [update: { community: string; channel: string | null; actor: string | null; type: string; event: unknown }];
}

export class Client {
  static start(options: StartOptions): Promise<Client>;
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
