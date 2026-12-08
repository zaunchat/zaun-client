// zaun-client for Node.js and Bun: the API of api.mjs over the WebAssembly module. Voice
// needs werift (an optional peer dependency), loaded on the first join.
import * as raw from "../pkg/node/zaun_client.js";
import { create } from "./api.mjs";
import { nodeVoice } from "./voice-node.mjs";

const TRANSPORT = Symbol.for("zaun-client.voice-transport");
let voice;
const prepareVoice = () =>
  (voice ??= (async () => {
    if (typeof globalThis.RTCPeerConnection === "function" || globalThis[TRANSPORT]) return;
    try {
      globalThis[TRANSPORT] = nodeVoice(await import("werift"));
    } catch {
      globalThis[TRANSPORT] = { missing: "voice in Node.js and Bun needs werift: npm install werift@0.27" };
    }
  })());

const api = create(raw, async () => {}, prepareVoice);

/** Node.js and Bun carry voice audio only (voice.js's videoSupport in a browser). */
export const videoSupport = () => "video needs a browser's WebRTC (Node.js and Bun carry audio only)";

export const {
  Client, Community, Channel, Message, Member, Role, Attachment, Embed, EmbedBuilder,
  VoiceConnection, Collection, Permissions, ZaunError, RawClient, SimplexClient, Interaction,
  ComponentType, ButtonStyle, TextInputStyle, MessageFlags, InteractionType, ApplicationCommandType,
  OptionType, ButtonBuilder, SelectBuilder, ActionRowBuilder, TextInputBuilder, ModalBuilder,
  ContainerBuilder, CommandBuilder, MessageMentions, userMention, memberMention, roleMention,
  everyoneMention, parseMentions, MentionLimits, verifyCatalog, verifyHistory, inspectPackage,
  registryKeyId, voiceConsentText, emojiMarkup, findEmoji, parseSearch, SearchResults,
} = api;
