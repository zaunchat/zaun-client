// A stable release's entry in CHANGELOG.md, from its generated notes, in the file's own layout.
// Both products share the file:
//
//   ## [Unreleased]
//   ### simplex-client (unreleased: …)          the root crate's changes since its last release
//   ### zaun-client X.Y.Z (zaun-vX.Y.Z, …)     every zaun-client release, newest first
//   ## [X.Y.Z] - date                          simplex-client's releases, newest first
//   [X.Y.Z]: compare links                     at the end
//
// so a zaun-client entry goes above the newest zaun-client one, inside Unreleased, with its
// headings one level down; a simplex-client entry goes above the newest `## [X.Y.Z]`, with a
// link at the end. An entry the maintainer already wrote (a heading naming the tag or
// `[X.Y.Z]`) is left as it is.
//
//   node .github/scripts/changelog.mjs <zaun-client|simplex-client> <version> <previous tag> <notes.md>

import fs from "node:fs";

const [product, version, previous, notesFile] = process.argv.slice(2);
const FILE = process.env.CHANGELOG ?? "CHANGELOG.md";
const date = process.env.RELEASE_DATE ?? new Date().toISOString().slice(0, 10);
const repo = `https://github.com/${process.env.GITHUB_REPOSITORY || "zaunchat/zaun-client"}`;
if (!["zaun-client", "simplex-client"].includes(product) || !/^\d+\.\d+\.\d+$/.test(version ?? ""))
  throw new Error("usage: changelog.mjs <zaun-client|simplex-client> <X.Y.Z> <previous tag> <notes.md>");

const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const lines = fs.readFileSync(FILE, "utf8").split("\n");
const headings = lines.filter((l) => /^#{2,4} /.test(l));

// `zaun-v0.12.2` but not `zaun-v0.12.20`; for simplex-client, `v0.7.0` but not `zaun-v0.7.0`.
const tag = product === "zaun-client" ? `zaun-v${version}` : `v${version}`;
const tagRe = new RegExp(`(?<![\\w-])${esc(tag)}(?![\\w-]|\\.\\d)`);
const has = (l) => tagRe.test(l) || (product === "simplex-client" && l.includes(`[${version}]`));
if (headings.some(has)) {
  console.log(`${FILE} already has an entry for ${product} ${version}; left as it is`);
  process.exit(0);
}

// The notes as an entry: no compare link (the release page has it), headings one level down
// inside Unreleased.
const shift = product === "zaun-client" ? "#" : "";
const body = fs
  .readFileSync(notesFile, "utf8")
  .split("\n")
  .filter((l) => !/^\*\*Full changes:\*\*/.test(l))
  .map((l) => (/^#{2,5} /.test(l) ? shift + l : l))
  .join("\n")
  .trim();

const at = (re, from = 0) => {
  const i = lines.findIndex((l, n) => n >= from && re.test(l));
  return i < 0 ? null : i;
};
const unreleased = at(/^## \[Unreleased\]/i);
const firstRelease = at(/^## \[\d/);
let where, entry;
if (product === "zaun-client") {
  const since = previous ? `, since ${previous}` : "";
  const heading = `### zaun-client ${version} (${tag}, ${date}: the \`zaun\` crate and its JS package${since})`;
  entry = [heading, "", body, ""];
  // Above the newest zaun-client entry; else at the end of Unreleased; else above the newest
  // release.
  where = at(/^### zaun-client \d/) ?? firstRelease ?? at(/^## /) ?? lines.length;
} else {
  entry = [`## [${version}] - ${date}`, "", body, ""];
  where = firstRelease ?? (unreleased === null ? at(/^## /) : null) ?? at(/^\[[^\]]+\]: /) ?? lines.length;
}
lines.splice(where, 0, ...entry);

// simplex-client's links at the end: Unreleased compares from this release, and this release
// from the one before it.
if (product === "simplex-client") {
  const link = previous ? `${repo}/compare/${previous}...${tag}` : `${repo}/releases/tag/${tag}`;
  const u = at(/^\[Unreleased\]: /i);
  if (u !== null) {
    lines[u] = `[Unreleased]: ${repo}/compare/${tag}...HEAD`;
    lines.splice(u + 1, 0, `[${version}]: ${link}`);
  } else {
    const first = at(/^\[\d+\.\d+\.\d+\]: /);
    if (first !== null) lines.splice(first, 0, `[${version}]: ${link}`);
  }
}

fs.writeFileSync(FILE, lines.join("\n"));
console.log(`${FILE}: ${product} ${version} added at line ${where + 1}`);
