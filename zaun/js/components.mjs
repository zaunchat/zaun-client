// Builders for bot messages, modals and commands (specification §8.14), named as in
// discord.js and the zaun-bot SDKs. Each `toJSON()` gives the wire object; anything that takes
// a component or command also takes a builder.

export const ComponentType = {
  ActionRow: 1, Button: 2, StringSelect: 3, TextInput: 4, UserSelect: 5, RoleSelect: 6,
  MentionableSelect: 7, ChannelSelect: 8, Section: 9, TextDisplay: 10, Thumbnail: 11,
  MediaGallery: 12, File: 13, Separator: 14, Container: 17, Label: 18, FileUpload: 19,
  RadioGroup: 21, CheckboxGroup: 22, Checkbox: 23,
};
export const ButtonStyle = { Primary: 1, Secondary: 2, Success: 3, Danger: 4, Link: 5 };
export const TextInputStyle = { Short: 1, Paragraph: 2 };
export const MessageFlags = {
  SuppressEmbeds: 4, Ephemeral: 64, Loading: 128, SuppressNotifications: 4096, IsComponentsV2: 32768,
};
export const InteractionType = { ApplicationCommand: 2, MessageComponent: 3, Autocomplete: 4, ModalSubmit: 5 };
export const ApplicationCommandType = { ChatInput: 1, User: 2, Message: 3 };
export const OptionType = {
  SubCommand: 1, SubCommandGroup: 2, String: 3, Integer: 4, Boolean: 5, User: 6, Channel: 7,
  Role: 8, Mentionable: 9, Number: 10, Attachment: 11,
};

/** A builder's wire object, or the object itself. */
export const json = (x) => (x && typeof x.toJSON === "function" ? x.toJSON() : x);

class Builder {
  constructor(data) {
    this.data = data;
  }
  toJSON() {
    return JSON.parse(JSON.stringify(this.data));
  }
}

export class ButtonBuilder extends Builder {
  constructor(data = {}) {
    super({ type: ComponentType.Button, style: ButtonStyle.Primary, ...data });
  }
  setStyle(style) { this.data.style = style; return this; }
  setLabel(label) { this.data.label = label; return this; }
  setEmoji(emoji) { this.data.emoji = emoji; return this; }
  setCustomId(id) { this.data.custom_id = id; delete this.data.url; return this; }
  /** A link button (`https://` only); readers confirm before it opens. */
  setURL(url) { this.data.url = url; this.data.style = ButtonStyle.Link; delete this.data.custom_id; return this; }
  setDisabled(disabled = true) { this.data.disabled = disabled; return this; }
}

export class SelectBuilder extends Builder {
  /** `type`: ComponentType.StringSelect (default) or an entity select. */
  constructor(type = ComponentType.StringSelect, data = {}) {
    super({ type, ...data });
    if (type === ComponentType.StringSelect) this.data.options ??= [];
  }
  setCustomId(id) { this.data.custom_id = id; return this; }
  setPlaceholder(text) { this.data.placeholder = text; return this; }
  setRange(min, max) { this.data.min_values = min; this.data.max_values = max; return this; }
  /** `(label, value, { description, emoji, default })`. */
  addOption(label, value, more = {}) { this.data.options.push({ label, value, ...more }); return this; }
}

export class ActionRowBuilder extends Builder {
  constructor(components = []) {
    super({ type: ComponentType.ActionRow, components: components.map(json) });
  }
  addComponents(...components) { this.data.components.push(...components.flat().map(json)); return this; }
}

export class TextInputBuilder extends Builder {
  constructor(data = {}) {
    super({ type: ComponentType.TextInput, style: TextInputStyle.Short, ...data });
  }
  setCustomId(id) { this.data.custom_id = id; return this; }
  setStyle(style) { this.data.style = style; return this; }
  setLength(min, max) { this.data.min_length = min; this.data.max_length = max; return this; }
  setRequired(required = true) { this.data.required = required; return this; }
  setPlaceholder(text) { this.data.placeholder = text; return this; }
  setValue(text) { this.data.value = text; return this; }
}

export class ModalBuilder extends Builder {
  constructor(data = {}) {
    super({ custom_id: "", title: "", components: [], ...data });
  }
  setCustomId(id) { this.data.custom_id = id; return this; }
  setTitle(title) { this.data.title = title; return this; }
  /** An input (text input, select, radio or checkbox group, checkbox, file upload) under `label`. */
  addField(label, input, description) {
    this.data.components.push({ type: ComponentType.Label, label, description, component: json(input) });
    return this;
  }
  addText(content) { this.data.components.push({ type: ComponentType.TextDisplay, content }); return this; }
}

/** Components V2: a box of text, sections, galleries, files, separators and rows. */
export class ContainerBuilder extends Builder {
  constructor(data = {}) {
    super({ type: ComponentType.Container, components: [], ...data });
  }
  setAccentColor(rgb) { this.data.accent_color = rgb; return this; }
  addText(content) { this.data.components.push({ type: ComponentType.TextDisplay, content }); return this; }
  addSeparator(spacing = 1) { this.data.components.push({ type: ComponentType.Separator, spacing }); return this; }
  addComponents(...components) { this.data.components.push(...components.flat().map(json)); return this; }
}

export class CommandBuilder extends Builder {
  constructor(data = {}) {
    super({ type: ApplicationCommandType.ChatInput, name: "", description: "", options: [], ...data });
  }
  setName(name) { this.data.name = name; return this; }
  setDescription(text) { this.data.description = text; return this; }
  setType(type) { this.data.type = type; if (type !== ApplicationCommandType.ChatInput) this.data.description = ""; return this; }
  /** Bits the invoker needs (decimal string or bigint); `"0"` is the owner only. */
  setDefaultMemberPermissions(bits) { this.data.default_member_permissions = String(bits); return this; }
  /** `{ type, name, description, required, choices, autocomplete, … }`. */
  addOption(option) { this.data.options.push(json(option)); return this; }
}
