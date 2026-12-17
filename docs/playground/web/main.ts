import "./style.css";
import { busyView } from "./busy.ts";
import { divider } from "./divider.ts";
import { panes } from "./panes.ts";
import { createEditor, languageOf, monaco, selectAll } from "./editor.ts";
import { seconds } from "./format.ts";
import { decode, encode } from "./link.ts";
import { addOption, listbox } from "./listbox.ts";
import { opening, ordered, tally } from "./outline.ts";
import { listed } from "./problems.ts";
import { definitions, every, narrow, skipper, type Hit } from "./search.ts";
import { around, innermost, type Source } from "./source.ts";
import init, { with_file, without_file } from "../pkg/honig_playground.js";
import { freeName, listOf } from "./files.ts";
import wasm from "../pkg/honig_playground_bg.wasm?url";
import GeneratorWorker from "./worker.ts?worker";
import internalYaml from "../../../examples/shop/internal.yaml?raw";
import publicYaml from "../../../examples/shop/public.yaml?raw";
import supportYaml from "../../../examples/shop/support.yaml?raw";

declare const __HONIG_VERSION__: string;
declare const __HONIG_BUILD__: string;

interface Item {
  kind: string;
  name: string;
  line: number;
  code: string;
  source: Source | null;
}
interface File {
  name: string;
  code: string;
  items: Item[];
  definitions: { path: string; line: number }[];
  // The id of the tab of the file.
  tab?: string;
  lines?: string[];
  lower?: string[];
  spaced?: string[];
  text?: string;
  offsets?: number[];
}
interface Place {
  file: string;
  line: number;
  ch: number | null;
}
interface Diagnostic {
  level: string;
  pointer: string;
  message: string;
  // From the generator: the line and the column count from 1.
  place: { file: string; line: number; column: number | null } | null;
}
interface Output {
  files: File[];
  diagnostics: Diagnostic[];
  operations: number;
  types: number;
  yours?: Record<string, string>;
  // Your code as the search scans it.
  mine?: File[];
  output?: string;
  settings?: string | null;
}
interface Finished {
  out?: string;
  failed?: string;
  // The bytes of memory of a generator that stopped because it ran out of them.
  exhausted?: number | null;
  unloaded?: string;
  ms: number;
}

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
// A release shows its version, `main` its commit beside it and a local build `local`.
document.querySelector(".build")!.textContent = __HONIG_BUILD__
  ? `${__HONIG_VERSION__} (${__HONIG_BUILD__})`
  : __HONIG_VERSION__;

let worker: Worker;
function startWorker() {
  worker = new GeneratorWorker();
  worker.onmessage = finished;
  // A failure that the worker cannot catch, such as a module that does not load: the run ends with it.
  worker.onerror = (e) => {
    e.preventDefault();
    finished({
      data: { unloaded: e.message || "the generator's module did not load", ms: 0 },
    });
  };
}

const KINDS = [
  {
    id: "operation",
    label: "Operations",
    hint: "One module per operation: its Params, its Response enum and their body types.",
  },
  {
    id: "struct",
    label: "Structs",
    hint: "Each object schema as a struct, with one field per property.",
  },
  {
    id: "enum",
    label: "Enums",
    hint: "Each enum schema as a Rust enum, and the OAuth scopes of the operations.",
  },
  {
    id: "union",
    label: "Unions",
    hint: "Each oneOf or anyOf as an enum with one variant per branch.",
  },
  {
    id: "newtype",
    label: "Newtypes",
    hint: "A string or number with limits (pattern, length, range) as a type that checks them.",
  },
  {
    id: "alias",
    label: "Aliases",
    hint: "A schema that is only another type under its own name.",
  },
  {
    id: "tags",
    label: "Tags",
    hint: "The operations grouped by the tags of the description, one module per tag.",
  },
  { id: "other", label: "Other", hint: "The other top-level items of the file." },
];
// What each generated file contains: the generator's own description of its files.
const FILE_HINTS: Record<string, string> = {
  "mod.rs":
    "The root of the module: it declares the other files and re-exports the client, the server and the items of Honig that the generated signatures refer to.",
  "types.rs": "The schemas of the description as Rust types: structs, enums and newtypes.",
  "operations.rs":
    "One module per operation with its Params, its Response enum and their body types.",
  "client.rs":
    "The Client with one method per operation, and the WebhookClient when the description has webhooks.",
  "server.rs":
    "The Api trait with one method per operation, the router and the Server of this API.",
  "tests.rs":
    "With tests = true: a test that decodes each example of the description into its type.",
};
// What you write around the module: built from it, and checked to compile for the examples of this page.
const YOURS = [
  {
    id: "main.rs",
    label: "main.rs",
    hint: "Runs the server with serve as its first argument, else the client once.",
  },
  { id: "server.rs", label: "server.rs", hint: "Implements the Api trait and serves it." },
  { id: "client.rs", label: "client.rs", hint: "Connects and calls one operation." },
];
const SETTINGS = "Cargo.toml";

// The text of an example of the book without the markers of its includes.
const unmarked = (text: string) =>
  text
    .split("\n")
    .filter((l) => !l.includes("# ANCHOR"))
    .join("\n");
// Each example is a crate: its descriptions by file name, built into the page or from a URL.
const EXAMPLES: { label: string; files?: Record<string, string>; url?: string }[] = [
  { label: "Honey Shop (public)", files: { "public.yaml": unmarked(publicYaml) } },
  { label: "Honey Shop (internal)", files: { "internal.yaml": unmarked(internalYaml) } },
  // An AsyncAPI channel beside the OpenAPI description: one server and one client for both.
  {
    label: "Honey Shop (public + WebSocket)",
    files: { "public.yaml": unmarked(publicYaml), "support.yaml": unmarked(supportYaml) },
  },
  // A public description: it fills the URL bar, so the source of the file stays in view.
  { label: "PokéAPI", url: "https://raw.githubusercontent.com/PokeAPI/pokeapi/master/openapi.yml" },
  {
    label: "Stripe",
    url: "https://raw.githubusercontent.com/stripe/openapi/refs/heads/master/openapi/spec3.json",
  },
];

const settingsFor = (descriptions: string[]) => `[package]
name = "playground"
edition = "2024"

[dependencies]
# The page fills in the features that the description needs. Others switch string formats to their crates: "uuid",
# "url", "ipnet", "jiff". "ureq" instead of "reqwest" makes the client blocking.
honig = { features = [] }
axum = { version = "0.8", default-features = false, features = ["http1", "tokio"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tokio = { version = "1", features = ["macros", "net", "rt-multi-thread"] }

[package.metadata.honig.api]
# Several descriptions merge into one API.
descriptions = [${descriptions.map((d) => JSON.stringify(d)).join(", ")}]
client = true
server = true
tests = false
# client = { allow_unknown_values = true }
# server = { allow_unimplemented = true }
# overlays = ["fix.overlay.yaml"]
# operations = { ids = ["listProducts"], tags = ["orders"] }
# keep_unknown_properties = true
# formats = { uuid = "crate::Id" }
# derives = { "*" = ["Hash"] }
`;

let out: Output | null = null;
let tab = "";
// The kind that narrows the list of the open tab.
let kind: string | null = null;
// The tab open before the query: clearing the query returns to it from All.
let before: string | null = null;
let selected: string | null = null;
let timer = 0;
// The files of the crate: one model each, so each keeps its own marks, and the view state of each.
let docs = new Map<string, monaco.editor.ITextModel>();
const views = new Map<string, monaco.editor.ICodeEditorViewState | null>();
let active = SETTINGS;
// The address that each file was opened from, until you edit it: a link stores the address, not the text.
const origins = new Map<string, string>();

const spec = createEditor($("spec"));
const code = createEditor($("code"), { readOnly: true, language: "rust" });
selectAll($("spec").querySelector(".select-all")!, spec);
selectAll($("code").querySelector(".select-all")!, code);
const codeModel = code.getModel()!;

function newDoc(name: string, text: string) {
  const model = monaco.editor.createModel(text, languageOf(name, text));
  // A change that the page makes with setValue does not start a run; one that you type does.
  model.onDidChangeContent((e) => {
    if (e.isFlush) return;
    origins.delete(name);
    unpick();
    schedule();
  });
  return model;
}

// The example select shows a blank entry once the files are no longer the example's.
const unpick = () => ($<HTMLSelectElement>("example").value = "");

function dropDoc(name: string) {
  docs.get(name)?.dispose();
  docs.delete(name);
  views.delete(name);
  origins.delete(name);
}

function setFiles(files: Record<string, string>) {
  for (const name of docs.keys()) dropDoc(name);
  docs = new Map(Object.entries(files).map(([name, text]) => [name, newDoc(name, text)]));
  open([...docs.keys()].find((n) => n !== SETTINGS) ?? SETTINGS);
}

function open(name: string) {
  if (docs.has(active) && spec.getModel() === docs.get(active))
    views.set(active, spec.saveViewState());
  active = name;
  spec.setModel(docs.get(name)!);
  const view = views.get(name);
  if (view) spec.restoreViewState(view);
  renderSources();
}

function renderSources() {
  const nav = $("sources");
  nav.innerHTML = "";
  for (const name of docs.keys()) {
    const b = document.createElement("button");
    b.className =
      "source" + (name === active ? " on" : "") + (name === SETTINGS ? " settings" : "");
    b.append(name);
    const level = out?.diagnostics.find((d) => d.place?.file === name)?.level;
    if (level) {
      const dot = document.createElement("span");
      dot.className = "dot " + level;
      b.append(dot);
    }
    if (name !== SETTINGS) {
      const x = document.createElement("span");
      x.className = "x";
      x.textContent = "×";
      x.title = `Remove ${name}`;
      x.onclick = async (e) => {
        e.stopPropagation();
        dropDoc(name);
        const settings = docs.get(SETTINGS)!;
        await (toml ??= init({ module_or_path: wasm }));
        settings.setValue(without_file(settings.getValue(), name));
        unpick();
        if (active === name) open(SETTINGS);
        else renderSources();
        run();
      };
      b.append(x);
    }
    b.onclick = () => open(name);
    nav.append(b);
  }
  const add = document.createElement("button");
  add.id = "add";
  add.title = "Add a file: another description to merge, or an overlay";
  add.textContent = "+";
  add.onclick = () => add.replaceWith(nameField());
  nav.append(add);
}

// The field that the + of the file strip turns into: a name adds an empty file, an address fetches one. Escape or a
// click elsewhere leaves it.
function nameField() {
  const field = document.createElement("input");
  field.id = "add-name";
  field.setAttribute("aria-label", "Name or address of the new file");
  field.placeholder = "billing.yaml, fix.overlay.yaml or a URL";
  field.onblur = renderSources;
  field.onkeydown = (e) => {
    if (e.key === "Escape") renderSources();
    if (e.key !== "Enter") return;
    const value = field.value.trim();
    unpick();
    if (/^https?:\/\//.test(value)) void addUrl(value, true);
    else if (value) void added(value, addFile(value, starter(value), true));
    else renderSources();
  };
  queueMicrotask(() => field.focus());
  return field;
}

// Where `needle` starts in `text`: 2 at a word start (`_`, `.`, `/`, `:`, a capital after a small letter), 1 inside a
// word, 0 nowhere. So `logit` finds `logit_bias` before `xlogit`.
function rank(text: string, needle: string) {
  const lower = text.toLowerCase();
  let best = 0;
  for (let at = lower.indexOf(needle); at >= 0; at = lower.indexOf(needle, at + 1)) {
    const before = text[at - 1] ?? "";
    if (
      at === 0 ||
      "_./:".includes(before) ||
      (/[a-z]/.test(before) && /[A-Z]/.test(text[at] ?? ""))
    )
      return 2;
    best = 1;
  }
  return best;
}

// The words of a name as one lowercase phrase: `BerryDetail` is `berry detail`, so a query for `berry de` finds it.
function spaced(name: string) {
  return name
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replace(/[_./:]+/g, " ")
    .toLowerCase();
}

// Whether every word of the query occurs in the line or in the name of the item that the line belongs to.
function matches(words: string[], lower: string, name: string) {
  return words.every((w) => lower.includes(w) || name.includes(w));
}

// The text in the editor of the code and the decoration of its lines found.
let shown: string | null | undefined;
let found: string[] = [];

// Shows `text` with the lines from `line` to `end`, from 0, found.
function show(text: string | null | undefined, line?: number, end = line) {
  $("empty").hidden = text != null;
  $("copy-file").hidden = text == null || !tab.startsWith("yours:");
  if (text == null) $("empty").textContent = "Nothing here for this description.";
  // Another line of a large file moves the editor: only another text fills it again.
  if (text !== shown) {
    codeModel.setValue(text ?? "");
    [shown, found] = [text, []];
  }
  found = codeModel.deltaDecorations(
    found,
    line == null
      ? []
      : [
          {
            range: new monaco.Range(line + 1, 1, end! + 1, 1),
            options: { isWholeLine: true, className: "found" },
          },
        ],
  );
  if (line == null) code.setScrollPosition({ scrollTop: 0, scrollLeft: 0 });
  else if (origin !== "code") code.revealLineNearTop(line + 1);
}

function tabButton(
  nav: HTMLElement,
  id: string,
  label: string,
  count: number | null,
  hint?: string,
) {
  const b = document.createElement("button");
  b.className = "tab" + (tab === id ? " on" : "");
  if (hint) b.title = hint;
  b.innerHTML = count == null ? "" : `<small>${count}</small>`;
  b.prepend(label);
  b.onclick = () => {
    tab = id;
    kind = null;
    selected = null;
    render();
  };
  nav.append(b);
}

// With the hits of a query, each tab counts those that it shows.
function renderTabs(hits: SearchHit[] | null) {
  const o = out!;
  const count = (id: string) => (hits ? narrow(hits, id).length : null);
  $("files").innerHTML = "";
  $("yours").innerHTML = "";
  const label = (nav: HTMLElement, text: string) =>
    nav.append(
      Object.assign(document.createElement("span"), { className: "row", textContent: text }),
    );
  if (hits) tabButton($("files"), "all", "All", hits.length);
  label($("files"), `${o.output}/ (generated)`);
  for (const f of o.files)
    tabButton($("files"), "file:" + f.name, f.name, count("file:" + f.name), FILE_HINTS[f.name]);
  if (YOURS.some((y) => o.yours?.[y.id])) label($("yours"), "src/ (your code)");
  for (const y of YOURS)
    if (o.yours?.[y.id])
      tabButton($("yours"), "yours:" + y.id, y.label, count("yours:" + y.id), y.hint);
}

// One chip per kind among `items`, with how many it has: a click narrows the list to that kind, a second one widens
// it again. One kind alone needs no chip.
function renderKinds(items: { kind: string | null }[]) {
  const kinds = tally(
    items,
    KINDS.map((k) => k.id),
  );
  if (!kinds.some(([id]) => id === kind)) kind = null;
  $("kinds").innerHTML = "";
  if (kinds.length < 2) return;
  for (const [id, n] of kinds) {
    const k = KINDS.find((k) => k.id === id)!;
    const b = document.createElement("button");
    b.className = "chip" + (kind === id ? " on" : "");
    b.setAttribute("aria-pressed", String(kind === id));
    b.title = k.hint;
    b.innerHTML = `<small>${n}</small>`;
    b.prepend(k.label);
    b.onclick = () => {
      kind = kind === id ? null : id;
      selected = null;
      render();
    };
    $("kinds").append(b);
  }
}

function listItem(
  label: string,
  hint: { kind: string; line: string } | null,
  chosen: boolean,
  onclick: () => void,
) {
  const li = document.createElement("li");
  li.title = label;
  if (hint?.kind) {
    const em = document.createElement("em");
    em.textContent = hint.kind;
    li.append(em);
  }
  li.append(label);
  if (hint?.line) {
    const s = document.createElement("span");
    s.className = "hit";
    s.textContent = hint.line;
    li.append(s);
  }
  li.onclick = onclick;
  addOption($("items"), li, chosen);
}

const keyOf = (i: Item) => `${i.kind} ${i.name}`;

// The items of `file` of the kind chosen, sorted by name, the operations last: the generator keeps the order of the
// description, which is hard to scan in a long list. The one selected is found in the file.
function renderList(file: File) {
  renderKinds(file.items);
  const items = ordered(file.items.filter((i) => kind == null || i.kind === kind));
  $("items").innerHTML = "";
  for (const i of items)
    listItem(
      i.name,
      kind == null ? { kind: i.kind, line: "" } : null,
      keyOf(i) === selected,
      () => {
        selected = keyOf(i);
        renderList(file);
        reveal(i.source);
      },
    );
  const item = items.find((i) => keyOf(i) === selected);
  if (item) show(file.code, item.line - 1, item.line + item.code.split("\n").length - 2);
  else show(file.code);
  trace(item?.source);
}

// The editor that the cursor selected an item from: it keeps its place, the other one moves to the item.
let origin: "spec" | "code" | null = null;

// The lines of a description that the item selected comes from, found there.
let traced: { model: monaco.editor.ITextModel; marks: string[] } | null = null;
function trace(source: Source | null | undefined) {
  if (traced && !traced.model.isDisposed()) traced.model.deltaDecorations(traced.marks, []);
  const model = source && docs.get(source.file);
  traced = model
    ? {
        model,
        marks: model.deltaDecorations(
          [],
          [
            {
              range: new monaco.Range(source.line, 1, source.end, 1),
              options: { isWholeLine: true, className: "found" },
            },
          ],
        ),
      }
    : null;
}

// Opens the description of `source` at its lines.
function reveal(source: Source | null) {
  if (!source || !docs.has(source.file)) return;
  if (active !== source.file) open(source.file);
  spec.revealLineInCenterIfOutsideViewport(source.line);
}

// Opens the item whose schema or operation is the innermost one around `line` of the description `file`.
function openAt(file: string, line: number) {
  const item = innermost(out?.files.flatMap((f) => f.items) ?? [], file, line);
  const owner = item && out!.files.find((f) => f.items.includes(item));
  if (!owner || (tab === "file:" + owner.name && selected === keyOf(item))) return;
  tab = "file:" + owner.name;
  kind = null;
  selected = keyOf(item);
  render();
}

// Selects the item of the open file whose code has `line`, and opens its schema or operation in the description.
function pickAt(line: number) {
  const item = around(searchable().find((f) => f.tab === tab)?.items ?? [], line);
  if (!item || selected === keyOf(item)) return;
  if (kind !== item.kind) kind = null;
  selected = keyOf(item);
  render();
  reveal(item.source);
}

interface SearchHit extends Hit {
  key: string;
  name: string;
  owner: Item | null;
  at: number;
  line: string;
  score: number;
}

// The files that the search scans: the generated ones, then your code.
function searchable() {
  const o = out!;
  for (const f of o.files) f.tab ??= "file:" + f.name;
  o.mine ??= YOURS.filter((y) => o.yours?.[y.id]).map((y) => ({
    name: "src/" + y.id,
    tab: "yours:" + y.id,
    code: o.yours![y.id]!,
    items: [],
    definitions: [],
  }));
  return [...o.files, ...o.mine];
}

// Every line of the files that matches the query, once per item: `logit_bias` finds the field, its `serde(rename)` and
// each type and operation that refers to it. A hit opens its whole file at that line.
function search(q: string) {
  const needle = q.toLowerCase().split(/\s+/).join(" ");
  const words = needle.split(" ");
  const hits: SearchHit[] = [];
  // Each file is split and lowercased once per run, not once per keystroke.
  for (const f of searchable()) {
    f.lines ??= f.code.split("\n");
    f.lower ??= f.code.toLowerCase().split("\n");
    f.spaced ??= f.items.map((i) => spaced(i.name));
    f.text ??= f.code.toLowerCase();
    if (!f.offsets) {
      let at = 0;
      f.offsets = f.lines.map((l) => {
        const start = at;
        at += l.length + 1;
        return start;
      });
    }
  }
  // A path such as `ops::pokemon_list::Request` finds where it is defined first.
  const files = searchable() as Required<File>[];
  for (const d of definitions(files, q)) {
    const f = files.find((file) => file.name === d.file)!;
    const owner = f.items.findLast((item) => item.line - 1 <= d.at) ?? null;
    hits.push({
      key: `${d.file}:${d.at}`,
      name: f.name,
      file: f.tab,
      kind: owner?.kind ?? null,
      owner,
      at: d.at,
      line: f.lines[d.at]!.trim(),
      score: 4,
    });
  }
  for (const f of files) {
    const starts = f.items.map((i) => i.line - 1);
    const scanned = { text: f.text, offsets: f.offsets, starts, names: f.spaced };
    const next = every(words.map((w) => skipper(scanned, w)));
    let last = null;
    let k = -1;
    for (let n = next(0); n < f.lines.length; n = next(n + 1)) {
      const l = f.lines[n]!;
      while (k + 1 < starts.length && starts[k + 1]! <= n) k++;
      const owner = f.items[k] ?? null;
      const name = owner ? f.spaced[k]! : "";
      if (!matches(words, f.lower[n]!, name)) continue;
      const key = `${f.name}:${owner?.name ?? n}`;
      if (key === last) continue;
      last = key;
      const score =
        owner?.name.toLowerCase() === needle || name === needle
          ? 3
          : rank(owner?.name ?? l, needle) || rank(name, needle);
      hits.push({
        key,
        name: f.name,
        file: f.tab,
        kind: owner?.kind ?? null,
        owner,
        at: n,
        line: l.trim(),
        score,
      });
    }
  }
  return hits.sort((a, b) => b.score - a.score);
}

// The hits of the open tab and of the kind chosen, at most 300 in the list.
function renderSearch(q: string, all: SearchHit[]) {
  renderKinds(narrow(all, tab));
  const hits = narrow(all, tab, kind);
  if (!hits.some((h) => h.key === selected)) selected = hits[0]?.key ?? null;
  $("items").innerHTML = "";
  for (const h of hits.slice(0, 300)) {
    listItem(
      h.owner?.name ?? `line ${h.at + 1}`,
      { kind: h.name, line: h.line },
      h.key === selected,
      () => {
        selected = h.key;
        renderSearch(q, all);
      },
    );
  }
  const pick = hits.find((h) => h.key === selected);
  trace(pick?.owner?.source);
  if (pick) show(searchable().find((f) => f.tab === pick.file)!.code, pick.at);
  else {
    show(null);
    $("empty").textContent = `Nothing here contains “${q}”.`;
  }
}

function render() {
  if (!out) return;
  $("hint").textContent = "";
  if (!out.files.length) {
    $("view").className = "view file";
    show(null);
    trace(null);
    $("empty").textContent = "No code: fix the errors under the files on the left.";
    return;
  }
  $("view").className = "view";
  const q = $<HTMLInputElement>("search").value.trim();
  // A query opens All; clearing it returns from All to the tab open before.
  if (q && before == null) [before, tab] = [tab, "all"];
  if (!q && before != null) [tab, before] = [tab === "all" ? before : tab, null];
  const tabs = searchable().map((f) => f.tab!);
  if (!(q && tab === "all") && !tabs.includes(tab)) tab = opening(tabs);
  const hits = q ? search(q) : null;
  renderTabs(hits);
  if (hits) {
    renderSearch(q, hits);
    return;
  }
  renderList(searchable().find((f) => f.tab === tab)!);
  $("hint").textContent =
    (kind
      ? KINDS.find((k) => k.id === kind)?.hint
      : tab.startsWith("file:")
        ? FILE_HINTS[tab.slice(5)]
        : YOURS.find((y) => "yours:" + y.id === tab)?.hint) ?? "";
}

// Where a diagnostic is, with the line and the column from 0 as the editor counts them.
function placeOf(d: Diagnostic): Place | null {
  const p = d.place;
  return p && docs.has(p.file)
    ? { file: p.file, line: p.line - 1, ch: p.column ? p.column - 1 : null }
    : null;
}

// The marks of every file: a squiggle with the message, a mark on the scrollbar and a tinted line per diagnostic.
const tinted = new Map<monaco.editor.ITextModel, string[]>();
function renderMarks() {
  for (const [name, model] of docs) {
    const markers: monaco.editor.IMarkerData[] = [];
    const lines: monaco.editor.IModelDeltaDecoration[] = [];
    for (const d of out?.diagnostics ?? []) {
      const p = placeOf(d);
      if (!p || p.file !== name || p.line >= model.getLineCount()) continue;
      const line = p.line + 1;
      const text = model.getLineContent(line);
      const from = (p.ch ?? text.length - text.trimStart().length) + 1;
      markers.push({
        severity: d.level === "error" ? monaco.MarkerSeverity.Error : monaco.MarkerSeverity.Warning,
        message: d.message,
        startLineNumber: line,
        startColumn: from,
        endLineNumber: line,
        endColumn: Math.max(from + 1, text.trimEnd().length + 1),
      });
      lines.push({
        range: new monaco.Range(line, 1, line, 1),
        options: { isWholeLine: true, className: "line-" + d.level },
      });
    }
    monaco.editor.setModelMarkers(model, "honig", markers);
    tinted.set(model, model.deltaDecorations(tinted.get(model) ?? [], lines));
  }
}

// The file that failed to add last, until the next run: it lists as an error beside the run's diagnostics.
let addFailure: Diagnostic | null = null;
const problems = () => [...(addFailure ? [addFailure] : []), ...(out?.diagnostics ?? [])];
function addFailed(name: string, e: unknown) {
  addFailure = {
    level: "error",
    pointer: "",
    message: `Cannot add ${name}: ${reason(e)}`,
    place: null,
  };
  renderDiags();
}
// The levels whose toggle in the problems bar is off.
const hidden = new Set<string>();

// Every problem as one line of text, errors first: its level, file and line, pointer and message.
function diagnosticsText() {
  return listed(problems(), new Set())
    .map((d) => {
      const p = placeOf(d);
      const where = [p ? `${p.file}:${p.line + 1}` : "", d.pointer].filter(Boolean).join(" ");
      return `${d.level}${where ? ` ${where}` : ""}: ${d.message}`;
    })
    .join("\n");
}

function renderDiags() {
  const all = problems();
  const box = $("diags");
  box.innerHTML = "";
  $("problems").hidden = !all.length;
  for (const toggle of document.querySelectorAll<HTMLElement>("#problems .level")) {
    const level = toggle.dataset.level!;
    const n = all.filter((d) => d.level === level).length;
    toggle.textContent = `${n} ${level}${n === 1 ? "" : "s"}`;
    toggle.setAttribute("aria-pressed", String(!hidden.has(level)));
  }
  for (const d of listed(all, hidden)) {
    const p = placeOf(d);
    const [first, ...rest] = d.message.split("\n");
    const div = document.createElement("div");
    div.className = "diag " + d.level;
    div.innerHTML = '<div class="head"><b></b><code></code><span></span></div>';
    div.querySelector("b")!.textContent = d.level;
    div.querySelector("code")!.textContent = p ? `${p.file}:${p.line + 1}` : "";
    div.querySelector("span")!.textContent = first ?? "";
    if (d.pointer) div.title = d.pointer;
    if (rest.length) {
      const pre = document.createElement("pre");
      pre.textContent = rest.join("\n");
      div.append(pre);
    }
    if (p) {
      div.onclick = () => {
        if (active !== p.file) open(p.file);
        const position = { lineNumber: p.line + 1, column: (p.ch ?? 0) + 1 };
        spec.focus();
        spec.setPosition(position);
        spec.revealPositionInCenter(position);
      };
    }
    box.append(div);
  }
  renderMarks();
  renderSources();
}

// One run at a time: a change during a run queues one more, with the files as they are when that run starts.
let busy = false;
let queued = false;
let stopCount = () => {};

function busyFor(label: string, cancel?: () => void) {
  document.body.classList.add("busy");
  stopCount();
  stopCount = busyView($("stats"), label, cancel);
}

// Ends the run now: the generator stops where it is and the next run starts a fresh one. A run that a change queued
// starts at once.
function cancelRun() {
  worker.terminate();
  startWorker();
  busy = false;
  idle();
  if (queued) {
    queued = false;
    run();
  } else {
    $("stats").textContent = "Cancelled";
  }
}

function idle() {
  stopCount();
  document.body.classList.remove("busy");
}

function schedule() {
  clearTimeout(timer);
  timer = window.setTimeout(run, 400);
}

function run() {
  if (busy) {
    queued = true;
    return;
  }
  busy = true;
  addFailure = null;
  const files = Object.fromEntries([...docs].map(([name, model]) => [name, model.getValue()]));
  const size = Object.values(files).reduce((n, t) => n + t.length, 0);
  busyFor(`Generating from ${(size / 1e6).toFixed(1)} MB…`, cancelRun);
  worker.postMessage({ files: JSON.stringify(files) });
  void link(files);
}

// The crate in the fragment of the page's address, so that a reload or a shared link opens it again. Some browsers
// keep an address only up to 1 MiB: a larger crate leaves the address without one, and the stats say so.
const LINK_LIMIT = 1_000_000;
let linked = 0;
let unlinked = false;
async function link(files: Record<string, string>) {
  const turn = ++linked;
  const fragment = await encode(
    Object.fromEntries(
      Object.entries(files).map(([name, text]) => {
        const url = origins.get(name);
        return [name, url ? { url } : text];
      }),
    ),
  );
  if (turn !== linked) return;
  unlinked = fragment.length > LINK_LIMIT;
  history.replaceState(null, "", unlinked ? location.pathname + location.search : `#${fragment}`);
}

// Opens the crate of a link: a file stored as an address is fetched again.
async function restore(fragment: string) {
  try {
    busyFor("Opening the link…");
    unpick();
    const stored = await decode(fragment);
    const files: Record<string, string> = {};
    for (const [name, file] of Object.entries(stored)) {
      if (typeof file === "string") {
        files[name] = file;
      } else {
        $<HTMLInputElement>("url").value = file.url;
        files[name] = await text(file.url);
      }
    }
    setFiles(files);
    for (const [name, file] of Object.entries(stored))
      if (typeof file !== "string") origins.set(name, file.url);
    run();
  } catch (e) {
    // The address keeps the link, so that a reload tries it again.
    idle();
    stopped(`The link did not open: ${reason(e)}.`, "The link did not open");
  }
}

function stopped(message: string, stats: string) {
  out = {
    files: [],
    diagnostics: [{ level: "error", pointer: "", message, place: null }],
    operations: 0,
    types: 0,
  };
  renderDiags();
  render();
  $("stats").textContent = stats;
}

function finished({ data }: { data: Finished }) {
  busy = false;
  idle();
  if (data.unloaded) {
    stopped(`The generator did not load: ${data.unloaded}.`, "The generator did not load");
    return;
  }
  if (data.failed) {
    // A panic leaves the module unusable: the next run starts a fresh worker.
    worker.terminate();
    startWorker();
    if (data.exhausted)
      stopped(
        `The generator ran out of memory at ${(data.exhausted / 2 ** 30).toFixed(1)} GiB: a browser gives it at most 4. Generate this description with \`cargo honig generate\`.`,
        "Out of memory",
      );
    else
      stopped(
        `The generator stopped: ${data.failed}. This is a Honig bug: please report it with the description.`,
        "The generator stopped",
      );
    return;
  }
  const o: Output = JSON.parse(data.out!);
  out = o;
  // The version and the features of a fresh crate change no generated code, so the run stands.
  if (o.settings) docs.get(SETTINGS)?.setValue(o.settings);
  showStats(Math.round(data.ms));
  renderDiags();
  render();
  if (queued) {
    queued = false;
    run();
  }
}

function showStats(ms: number) {
  const o = out!;
  const errors = o.diagnostics.filter((d) => d.level === "error").length;
  const warnings = o.diagnostics.length - errors;
  const lines = o.files.reduce((n, f) => n + f.code.split("\n").length, 0);
  const fmt = (n: number) => n.toLocaleString("en").replaceAll(",", " ");
  const count = (n: number, word: string) => `${fmt(n)} ${word}${n === 1 ? "" : "s"}`;
  const took = seconds(ms);
  $("stats").textContent =
    (o.files.length
      ? `${count(lines, "line")}, ${count(warnings, "warning")} in ${took}`
      : `${count(errors, "error")} in ${took}`) + (unlinked ? ", too large for a link" : "");
}

const text = async (src: string) => (await fetch(src)).text();
const reason = (e: unknown) => (e instanceof Error ? e.message : String(e));

function loadExample(files: Record<string, string>) {
  setFiles({ [SETTINGS]: settingsFor(Object.keys(files)), ...files });
  run();
}

// The page edits `Cargo.toml` with the module too, so that its comments and layout stay. It loads it on the first edit:
// the worker runs its own.
let toml: Promise<unknown> | undefined;

// The text of a new file: an overlay with no action, else a description with no path.
const starter = (name: string) =>
  name.includes("overlay")
    ? "overlay: 1.2.0\ninfo:\n  title: Fix\n  version: 1.0.0\nactions: []\n"
    : `openapi: 3.2.0\ninfo:\n  title: ${name.replace(/\..*$/, "")}\n  version: 1.0.0\npaths: {}\n`;

// Adds a file with `text` and lists it in Cargo.toml: an overlay under `overlays`, else under `descriptions`. With
// `keep` it joins the other files, else it replaces them. Returns its name: `name`, or `name` with `-2` when taken.
async function addFile(name: string, text: string, keep: boolean) {
  if (!docs.has(SETTINGS)) docs.set(SETTINGS, newDoc(SETTINGS, settingsFor([])));
  if (!keep) for (const other of docs.keys()) if (other !== SETTINGS) dropDoc(other);
  name = freeName(name, (n) => docs.has(n));
  docs.set(name, newDoc(name, text));
  const settings = docs.get(SETTINGS)!;
  await (toml ??= init({ module_or_path: wasm }));
  settings.setValue(with_file(settings.getValue(), listOf(text), name, keep));
  open(name);
  return name;
}

// Runs once `adding` has added the file `name`, else says why it could not.
async function added(name: string, adding: Promise<unknown>) {
  try {
    await adding;
    run();
  } catch (e) {
    addFailed(name, e);
  }
}

// Adds the file at `url` as `addFile` does.
async function addUrl(url: string, keep: boolean) {
  if (!url) return;
  const stats = $("stats").textContent;
  try {
    busyFor("Fetching…");
    const body = await text(url);
    const name = decodeURIComponent(new URL(url).pathname.split("/").pop() || "openapi.yaml");
    origins.set(await addFile(name, body, keep), url);
    busy = false;
    run();
  } catch (e) {
    idle();
    $("stats").textContent = stats;
    addFailed(url, e);
  }
}

for (const [i, e] of EXAMPLES.entries())
  $<HTMLSelectElement>("example").add(new Option(e.label, String(i)));
spec.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.Enter, run);
// The editors draw only the lines on screen, so the browser's find misses the rest: Ctrl/Cmd+F outside an editor
// opens the search of the editor of the pane clicked last.
let searched = spec;
document.addEventListener("pointerdown", (e) => {
  const pane = (e.target as Element).closest(".pane");
  if (pane) searched = pane.contains(code.getDomNode()) ? code : spec;
});
document.addEventListener("keydown", (e) => {
  if (e.defaultPrevented || !(e.metaKey || e.ctrlKey) || e.key !== "f") return;
  e.preventDefault();
  searched.focus();
  void searched.getAction("actions.find")?.run();
});
// The clipboard API needs a secure page; elsewhere a hidden text area and `copy` do it.
function copy(value: string) {
  if (navigator.clipboard && window.isSecureContext) return navigator.clipboard.writeText(value);
  const area = Object.assign(document.createElement("textarea"), { value });
  document.body.append(area);
  area.select();
  const ok = document.execCommand("copy");
  area.remove();
  return ok ? Promise.resolve() : Promise.reject(new Error("the browser refused to copy"));
}
// When the browser refuses the clipboard, the text opens selected under the list, ready for Cmd+C or Ctrl+C.
function showCopy(value: string) {
  const area = Object.assign(document.createElement("textarea"), {
    id: "copy-text",
    value,
    readOnly: true,
  });
  $("copy-text")?.remove();
  $("diags").before(area);
  area.select();
}
for (const toggle of document.querySelectorAll<HTMLElement>("#problems .level"))
  toggle.addEventListener("click", () => {
    const level = toggle.dataset.level!;
    if (!hidden.delete(level)) hidden.add(level);
    renderDiags();
  });
$("copy-all").addEventListener("click", () => {
  const all = diagnosticsText();
  const lines = all.split("\n").length;
  copy(all)
    .then(
      () => {
        $("copy-all").textContent = `Copied ${lines} ${lines === 1 ? "line" : "lines"}`;
      },
      (e: unknown) => {
        console.error("copy", e);
        $("copy-all").textContent = "Select and copy below";
        showCopy(all);
      },
    )
    .finally(() => setTimeout(() => ($("copy-all").textContent = "Copy all"), 2000));
});
// The cursor in a description selects what the schema or operation there generates, and the cursor in the code selects
// its item and opens the schema or operation of it. A query keeps its hits.
function follow(
  editor: monaco.editor.IStandaloneCodeEditor,
  from: "spec" | "code",
  select: (line: number) => void,
) {
  editor.onDidChangeCursorPosition((e) => {
    const moved = e.reason === monaco.editor.CursorChangeReason.Explicit && e.source !== "api";
    if (!moved || $<HTMLInputElement>("search").value.trim()) return;
    origin = from;
    select(e.position.lineNumber);
    origin = null;
  });
}
follow(spec, "spec", (line) => openAt(active, line));
follow(code, "code", pickAt);
$("copy-file").addEventListener("click", () => {
  const button = $("copy-file");
  copy(codeModel.getValue())
    .then(
      () => {
        button.textContent = "Copied";
      },
      (e: unknown) => {
        console.error("copy", e);
        button.textContent = "Copy refused";
      },
    )
    .finally(() => setTimeout(() => (button.textContent = "Copy"), 2000));
});
// A large module takes a while to search: wait until the typing pauses.
let typing = 0;
$("search").addEventListener("input", () => {
  clearTimeout(typing);
  typing = window.setTimeout(() => {
    selected = null;
    render();
  }, 150);
});
$<HTMLSelectElement>("example").addEventListener("change", (e) => {
  const example = EXAMPLES[Number((e.target as HTMLSelectElement).value)]!;
  if (example.url) {
    $<HTMLInputElement>("url").value = example.url;
    setFiles({ [SETTINGS]: settingsFor([]) });
    void addUrl(example.url, false);
  } else {
    loadExample(example.files!);
  }
});
$("fetch").addEventListener("click", () => {
  unpick();
  void addUrl($<HTMLInputElement>("url").value.trim(), false);
});
// A file dropped on the left pane joins the crate. In the capture phase: the editor would insert its text.
const left = $("spec").closest(".pane")!;
left.addEventListener("dragover", (e) => e.preventDefault(), true);
left.addEventListener(
  "drop",
  (e) => {
    const files = [...((e as DragEvent).dataTransfer?.files ?? [])];
    if (!files.length) return;
    e.preventDefault();
    e.stopPropagation();
    unpick();
    for (const f of files)
      void added(
        f.name,
        f.text().then((t) => addFile(f.name, t, true)),
      );
  },
  true,
);
listbox($("items"));
divider($("split"), document.querySelector("main")!);
panes($("panes"));
startWorker();
const fragment = location.hash.slice(1);
if (fragment) void restore(fragment);
else {
  $<HTMLSelectElement>("example").value = "0";
  loadExample(EXAMPLES[0]!.files!);
}
