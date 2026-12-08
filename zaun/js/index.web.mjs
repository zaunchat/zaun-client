// zaun-client for browsers and bundlers: the API of api.mjs over the WebAssembly module.
import init, * as raw from "../pkg/web/zaun_client.js";
import { create } from "./api.mjs";
export { videoSupport } from "./voice.js";

let loading;
const api = create(raw, () => (loading ??= init()));

export const {
  Client, Community, Channel, Message, Member, Role, Attachment, Embed, EmbedBuilder,
  VoiceConnection, Collection, Permissions, ZaunError, RawClient, SimplexClient, Interaction,
  ComponentType, ButtonStyle, TextInputStyle, MessageFlags, InteractionType, ApplicationCommandType,
  OptionType, ButtonBuilder, SelectBuilder, ActionRowBuilder, TextInputBuilder, ModalBuilder,
  ContainerBuilder, CommandBuilder, MessageMentions, userMention, memberMention, roleMention,
  everyoneMention, parseMentions, MentionLimits, verifyCatalog, verifyHistory, inspectPackage,
  registryKeyId, voiceConsentText, emojiMarkup, findEmoji, parseSearch, SearchResults,
} = api;
