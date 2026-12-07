// Message search (specification §8.5 `message.search`): a search bar's parsed text (from the
// module's `parseSearch`) made into a protocol body, with member and channel names looked up in
// the community cache and days taken in this machine's time zone; and the host's highlight
// offsets (Unicode scalars) as the UTF-16 ranges `String.prototype.slice` takes.

const DAY = /^(\d{4})-(\d{2})-(\d{2})$/;

/** Local midnight of `YYYY-MM-DD` plus `days`, ms (daylight saving included). */
function midnight(date, days = 0) {
  const [, y, m, d] = DAY.exec(date) ?? [];
  return new Date(Number(y), Number(m) - 1, Number(d) + days).getTime();
}

/** A local failure: `code: "search"`, the filter and why. */
function refused(token, detail) {
  return { code: "search", detail: `${token.key}:${token.raw} ${detail}`, token };
}

function named(list, field, name) {
  const want = name.toLowerCase();
  return Object.values(list ?? {}).find((x) => String(x[field] ?? "").toLowerCase() === want);
}

/** The `message.search` body `parsed` asks for in a community whose cache is `data`; `extra`
 * (`sort`, `limit`, …) is added. Throws `{ code: "search", detail, token }` for a filter that
 * names no one, is malformed, or that Zaun lacks (`pinned:`, `has:poll`), and for a prefix
 * shorter than 3 letters or digits (`ab*`). */
export function searchBody(parsed, data, extra = {}) {
  const body = {};
  if (parsed.text.trim()) body.content = parsed.text;
  const add = (field, v) => {
    const list = (body[field] ??= []);
    if (!list.includes(v)) list.push(v);
  };
  const min = (a, b) => (a == null ? b : Math.min(a, b));
  const max = (a, b) => (a == null ? b : Math.max(a, b));
  for (const t of parsed.tokens) {
    if (t.kind === "text" && t.error) {
      // `ab*`: the host refuses a prefix shorter than 3 letters or digits.
      throw { code: "search", detail: `${t.text} needs 3 letters or digits before its *`, token: t };
    }
    if (t.kind !== "filter") continue;
    if (t.error) throw refused(t, t.error === "unsupported" ? "is not supported" : "is not valid");
    const v = t.value;
    switch (t.key) {
      case "from":
      case "mentions": {
        const id = v.member_id ?? named(data.members, "display_name", v.name)?.member_id;
        if (!id) throw refused(t, "names no member");
        add(t.key === "from" ? "author_ids" : "mentions", id);
        break;
      }
      case "in": {
        const id = v.channel_id ?? named(data.channels, "name", v.name)?.channel_id;
        if (!id) throw refused(t, "names no channel");
        add("channel_ids", id);
        break;
      }
      case "has":
        add("has", v.has);
        break;
      case "authorType":
        body.author_type = v.author_type;
        break;
      case "before":
        body.before = min(body.before, midnight(v.date));
        break;
      case "after":
        body.after = max(body.after, midnight(v.date, 1) - 1);
        break;
      case "during":
        body.after = max(body.after, midnight(v.date) - 1);
        body.before = min(body.before, midnight(v.date, 1));
        break;
      default:
        // `pinned:` parses (Discord has it) but Zaun has no pins.
        throw refused(t, "is not supported");
    }
  }
  return { ...body, ...extra };
}

/** `[start, end)` ranges in Unicode scalars over `content` as UTF-16 ranges. */
export function utf16Ranges(content, ranges) {
  const at = [0];
  for (const c of content) at.push(at[at.length - 1] + c.length);
  const pos = (i) => at[Math.min(i, at.length - 1)];
  return ranges.map(([s, e]) => [pos(s), pos(e)]);
}
