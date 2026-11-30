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
}

export interface FileToSend {
  name: string;
  data: Uint8Array;
  contentType?: string;
}
export type MessageOptions = string | { content?: string; files?: FileToSend[]; reply?: Message | string };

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
  reply(options: MessageOptions): Promise<Message>;
  edit(content: string): Promise<Message>;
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
  track: [event: { member: Member; stream: MediaStream }];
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
  setTrack(track: MediaStreamTrack | null): void;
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
  selfMute: boolean;
  selfDeaf: boolean;
  serverMute: boolean;
  serverDeaf: boolean;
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
