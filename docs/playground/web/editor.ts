// The editor of the page with only the languages it shows: YAML and JSON descriptions, Cargo.toml and Rust.
import * as monaco from "monaco-editor/editor/editor.api";
// The features of an editor of descriptions: search, go to line, the messages of the marks and plain editing.
import "monaco-editor/features/codicon/register";
import "monaco-editor/features/find/register";
import "monaco-editor/features/gotoLine/register";
import "monaco-editor/features/hover/register";
import "monaco-editor/features/gotoError/register";
import "monaco-editor/features/bracketMatching/register";
import "monaco-editor/features/clipboard/register";
import "monaco-editor/features/comment/register";
import "monaco-editor/features/contextmenu/register";
import "monaco-editor/features/cursorUndo/register";
import "monaco-editor/features/folding/register";
import "monaco-editor/features/indentation/register";
import "monaco-editor/features/lineSelection/register";
import "monaco-editor/features/linesOperations/register";
import "monaco-editor/features/multicursor/register";
import "monaco-editor/features/smartSelect/register";
import "monaco-editor/features/wordHighlighter/register";
import "monaco-editor/features/wordOperations/register";
import "monaco-editor/features/caretOperations/register";
import "monaco-editor/features/dnd/register";
// Ctrl+M, or Ctrl+Shift+M on a Mac, lets Tab move the focus out of an editor instead of indenting.
import "monaco-editor/features/toggleTabFocusMode/register";
import "monaco-editor/languages/definitions/yaml/register";
import "monaco-editor/languages/definitions/javascript/register";
import "monaco-editor/languages/definitions/ini/register";
import "monaco-editor/languages/definitions/rust/register";
import EditorWorker from "monaco-editor/editor/editor.worker?worker";

export { monaco };

self.MonacoEnvironment = { getWorker: () => new EditorWorker() };

// The palette of the page, light and dark, as the editor needs it: hex colours, not CSS variables.
const PALETTES = {
  light: {
    base: "vs",
    bg: "#ffffff",
    panel: "#f6f7f9",
    line: "#e2e4e8",
    fg: "#1d1f23",
    muted: "#646a73",
    accentSoft: "#fff1e8",
    key: "#cf222e",
    str: "#032f62",
    num: "#005cc5",
    com: "#636c76",
    prop: "#005cc5",
    type: "#6f42c1",
  },
  dark: {
    base: "vs-dark",
    bg: "#15171a",
    panel: "#1c1f23",
    line: "#2c3036",
    fg: "#e6e8eb",
    muted: "#9aa1ab",
    accentSoft: "#34200f",
    key: "#ff7b72",
    str: "#a5d6ff",
    num: "#79c0ff",
    com: "#8b949e",
    prop: "#79c0ff",
    type: "#d2a8ff",
  },
} as const;

for (const [name, p] of Object.entries(PALETTES)) {
  const hex = (c: string) => c.slice(1);
  monaco.editor.defineTheme(`honig-${name}`, {
    base: p.base,
    inherit: true,
    rules: [
      { token: "", foreground: hex(p.fg) },
      { token: "keyword", foreground: hex(p.key) },
      { token: "string", foreground: hex(p.str) },
      { token: "number", foreground: hex(p.num) },
      { token: "comment", foreground: hex(p.com) },
      // A YAML key, an INI key and a Rust type are all `type` tokens.
      { token: "type", foreground: hex(p.prop) },
      { token: "type.identifier", foreground: hex(p.type) },
    ],
    colors: {
      "editor.background": p.bg,
      "editor.foreground": p.fg,
      "editorGutter.background": p.panel,
      "editorLineNumber.foreground": p.muted,
      "editorLineNumber.activeForeground": p.fg,
      "editor.selectionBackground": p.accentSoft,
      "editor.lineHighlightBorder": "#00000000",
      "editorOverviewRuler.border": "#00000000",
      "editorWidget.background": p.panel,
      "editorWidget.border": p.line,
    },
  });
}

const dark = matchMedia("(prefers-color-scheme: dark)");
const applyTheme = () => monaco.editor.setTheme(dark.matches ? "honig-dark" : "honig-light");
dark.addEventListener("change", applyTheme);

const TOGGLE_TAB = /Mac/.test(navigator.platform) ? "Control+Shift+M" : "Control+M";

/**
 * Creates an editor in `parent` with the look of the page: no wrapping, no minimap, scrollbars that always show and jump
 * on a click. Tab indents in an editor that you type in, until the shortcut that its label names.
 */
export function createEditor(
  parent: HTMLElement,
  options: monaco.editor.IStandaloneEditorConstructionOptions = {},
): monaco.editor.IStandaloneCodeEditor {
  const editor = monaco.editor.create(parent, {
    automaticLayout: true,
    fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
    fontSize: 13,
    lineHeight: 20,
    minimap: { enabled: false },
    scrollBeyondLastLine: false,
    stickyScroll: { enabled: false },
    tabSize: 2,
    insertSpaces: true,
    wordWrap: "off",
    scrollbar: { vertical: "visible", horizontal: "visible" },
    // The gutter as wide as the line numbers need, and on a touch screen, where no pointer hovers to show the folding
    // arrows, without them: a phone keeps its width for the code.
    lineNumbersMinChars: 3,
    folding: !matchMedia("(pointer: coarse)").matches,
    ...(options.readOnly
      ? {}
      : { ariaLabel: `Editor. ${TOGGLE_TAB} lets Tab move the focus out of it.` }),
    ...options,
  });
  applyTheme();
  return editor;
}

/** The language of a file of the crate: by its name, else JSON when its text starts as an object or a list. */
export function languageOf(name: string, text = ""): string {
  if (name.endsWith(".toml")) return "ini";
  return /^\s*[{[]/.test(text) || name.endsWith(".json") ? "javascript" : "yaml";
}

/** Lets `button` select the whole text of `editor`. */
export function selectAll(button: HTMLElement, editor: monaco.editor.IStandaloneCodeEditor) {
  button.addEventListener("click", () => {
    editor.focus();
    editor.setSelection(editor.getModel()!.getFullModelRange());
  });
}
