/**
 * The review by hunk (lot C2.2): a changed file's unified diff cut into its
 * hunks, each with what it does to the code, measured the way difftastic
 * compares trees rather than lines.
 *
 * - **Shape only.** A hunk whose removed and added sides are the same
 *   sequence of tokens (identifiers, literals, punctuation) only moved
 *   whitespace: a formatter's work, reindentation, a wrapped line. The
 *   review can hide those ("Hide shape changes").
 * - **Risk.** How many tokens of code the hunk changes, after the longest
 *   run they share is set aside: an edit of one name is small, a rewritten
 *   function large. Comments count apart: a hunk that changes only comments
 *   is low whatever its size. It is an indication of size, not a judgement
 *   of correctness.
 *
 * Rust decides what is kept or reverted (`code_review_hunk`): a hunk travels
 * there as its position and its text, and Rust refuses it when the file has
 * moved since.
 */

export type HunkLineKind = "context" | "add" | "remove" | "note";
export type HunkLine = { kind: HunkLineKind; text: string };

export type DiffHunk = {
  /** Its position among the file's hunks, from 0. */
  index: number;
  /** The `@@ -a,b +c,d @@` line. */
  header: string;
  /** From the `@@` line to its last line, as Rust wrote it. */
  text: string;
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  lines: HunkLine[];
};

const HEADER = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/;

/** The hunks of a unified diff; file headers are skipped. A hunk the diff
 * was cut inside is left out: it could not be named to Rust exactly. */
export function parseHunks(diff: string | null | undefined, cut = false): DiffHunk[] {
  if (!diff) return [];
  const hunks: DiffHunk[] = [];
  let current: DiffHunk | null = null;
  const raw = diff.split("\n");
  // The diff ends with a newline: its last, empty piece is not a line.
  if (raw.length > 0 && raw[raw.length - 1] === "") raw.pop();
  for (const line of raw) {
    const header = HEADER.exec(line);
    if (header) {
      current = {
        index: hunks.length,
        header: line,
        text: `${line}\n`,
        oldStart: Number(header[1]),
        oldLines: header[2] === undefined ? 1 : Number(header[2]),
        newStart: Number(header[3]),
        newLines: header[4] === undefined ? 1 : Number(header[4]),
        lines: [],
      };
      hunks.push(current);
      continue;
    }
    if (!current) continue;
    current.text += `${line}\n`;
    const kind: HunkLineKind = line.startsWith("+")
      ? "add"
      : line.startsWith("-")
        ? "remove"
        : line.startsWith("\\")
          ? "note"
          : "context";
    current.lines.push({ kind, text: kind === "note" ? line : line.slice(1) });
  }
  if (cut && hunks.length > 0) hunks.pop();
  return hunks;
}

/** The text of one side of a hunk: `old` (context and removed) or `new`. */
export function hunkSide(hunk: DiffHunk, side: "old" | "new"): string {
  return hunk.lines
    .filter((line) => line.kind === "context" || line.kind === (side === "old" ? "remove" : "add"))
    .map((line) => line.text)
    .join("\n");
}

type Token = { text: string; comment: boolean };

const TOKEN =
  /\/\/[^\n]*|\/\*[\s\S]*?\*\/|#(?![[!{])[^\n]*|"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'|`(?:[^`\\]|\\.)*`|[A-Za-z_$][\w$]*|\d[\w.]*|==+|!=+|<=|>=|=>|->|::|&&|\|\||\S/g;

/** The tokens of some code: whitespace never is one. A line comment
 * starting `#` is a comment except where it opens an attribute or a map. */
export function tokens(code: string): Token[] {
  const out: Token[] = [];
  for (const match of code.matchAll(TOKEN)) {
    const text = match[0];
    // A lone `#` (from the last alternative) is punctuation, not a comment.
    const comment =
      text.startsWith("//") ||
      text.startsWith("/*") ||
      (text.startsWith("#") && text.length > 1 && !/^#[[!{]/.test(text));
    out.push({ text: comment ? text.replace(/\s+/g, " ").trim() : text, comment });
  }
  return out;
}

/** The changed lines of a hunk, each side on its own. */
function changedSides(hunk: DiffHunk): { removed: string; added: string } {
  const pick = (kind: HunkLineKind) =>
    hunk.lines
      .filter((line) => line.kind === kind)
      .map((line) => line.text)
      .join("\n");
  return { removed: pick("remove"), added: pick("add") };
}

/** Tokens in one sequence and not the other, past their longest common
 * subsequence; on very long sides, a count by multiset (an upper bound
 * never lower than the true distance). */
function tokenDistance(left: string[], right: string[]): number {
  if (left.length === 0) return right.length;
  if (right.length === 0) return left.length;
  if (left.length * right.length > 4_000_000) {
    const counts = new Map<string, number>();
    for (const token of left) counts.set(token, (counts.get(token) ?? 0) + 1);
    let shared = 0;
    for (const token of right) {
      const left = counts.get(token) ?? 0;
      if (left > 0) {
        shared += 1;
        counts.set(token, left - 1);
      }
    }
    return left.length + right.length - 2 * shared;
  }
  let previous = new Array<number>(right.length + 1).fill(0);
  for (let i = 1; i <= left.length; i += 1) {
    const row = new Array<number>(right.length + 1).fill(0);
    for (let j = 1; j <= right.length; j += 1) {
      row[j] =
        left[i - 1] === right[j - 1]
          ? (previous[j - 1] ?? 0) + 1
          : Math.max(previous[j] ?? 0, row[j - 1] ?? 0);
    }
    previous = row;
  }
  return left.length + right.length - 2 * (previous[right.length] ?? 0);
}

/** The lines of each side of a file that sit in a string literal spanning
 * lines, as Rust read them from the whole file (`code_review/strings.rs`):
 * 1-based ranges, both ends included. Absent when Rust could not tell. */
export type MultilineStrings = {
  old: [number, number][];
  new: [number, number][];
};

/** Whether any changed line of the hunk sits in such a string, on its own
 * side. Fails closed: with nothing known about the file, every hunk does. */
export function touchesString(
  hunk: DiffHunk,
  strings: MultilineStrings | null | undefined,
): boolean {
  if (!strings) return true;
  const inside = (ranges: [number, number][], line: number) =>
    ranges.some(([from, to]) => line >= from && line <= to);
  let oldLine = hunk.oldStart;
  let newLine = hunk.newStart;
  for (const line of hunk.lines) {
    if (line.kind === "note") continue;
    if (line.kind === "remove" && inside(strings.old, oldLine)) return true;
    if (line.kind === "add" && inside(strings.new, newLine)) return true;
    if (line.kind !== "add") oldLine += 1;
    if (line.kind !== "remove") newLine += 1;
  }
  return false;
}

export type HunkRisk = "shape" | "low" | "medium" | "high";

export type HunkMeasure = {
  risk: HunkRisk;
  /** In a file that runs on the person's side (`.envrc`, a git hook):
   * always high, whatever changed. */
  runs: boolean;
  /** Tokens of code the hunk changes. */
  codeTokens: number;
  /** Tokens of comments it changes. */
  commentTokens: number;
};

/** At most this many changed tokens of code is a low risk. */
export const LOW_AT_MOST = 12;
/** At most this many is a medium risk; more is high. */
export const MEDIUM_AT_MOST = 60;

/**
 * What may be a shape change (audit P2, M-5, and its counter-verification).
 * A closed rule, stricter than "the tokens are the same", because a space
 * is often a token boundary (`a + ++b` against `a++ + b`, `.nav .item`
 * against `.nav.item`) and a line break is a statement's end in many
 * languages (`return` then a new line):
 * - a space in the middle of a line, between two characters that are not
 *   blank, is never shape: the line must be the same once its start and
 *   end are trimmed;
 * - joining or cutting a line is never shape: the hunk keeps the same
 *   number of lines that are not blank, each with its counterpart;
 * - the indentation at the start of a line, spaces at its end and blank
 *   lines may be shape, in ONE language: Rust (statements end with `;` or
 *   `}`). The list is closed on purpose (2026-12-03): it holds only the
 *   languages whose every way to open or close a string the app's lexer
 *   models (`code_review/strings.rs`, `LEXED_EXTENSIONS`, held equal to
 *   this list by a test on each side). Three reviews found a construct the
 *   lexers for C, C++, C#, Java and CSS did not see (the preprocessor,
 *   trigraphs, `$$"""`, `\u0022`, a backslash then blanks then a line
 *   break), and no home-made lexer sees all of a language. Python, Go,
 *   JavaScript and TypeScript stay out as well: indentation is syntax in the
 *   first, and none of the others has a lexer here (template literals with
 *   `${`, regular expression literals). A language joins the list when its
 *   lexer, its tests and its mutants do, never before;
 * - in any other language (C, C++, Objective-C, C#, Java, CSS, JSON,
 *   Python, YAML, Makefiles, JavaScript, TypeScript, Go, Kotlin, Swift,
 *   shell, an unknown one), nothing is shape;
 * - a string literal that spans lines (Rust) holds its indentation, its trailing spaces
 *   and its blank lines as CONTENT: moving them changes what the program
 *   says, not only how it looks (L31 to L33). A hunk carries no more than a
 *   few lines of the file, so it cannot tell whether its first line sits in
 *   a string opened above it. Rust reads both sides of the whole file
 *   (`code_review/strings.rs`) and says which lines sit in a string that
 *   spans lines: a hunk whose changed lines touch one, or of a file Rust
 *   could not read (a language off the list, too large, not UTF-8, a
 *   construct it does not model), is never shape. A hunk is shape only if
 *   it also looks like code from its first line to its last
 *   ({@link looksLikeCode}): each side's quotes balance, no raw string or
 *   text block opens, and every line that is
 *   not blank ends like code (a terminator, a bracket, an operator) or
 *   is a comment or an attribute. The check on the hunk's own lines
 *   stays as a second guard.
 */
const LINE_LAYOUT_FREE: Record<string, string> = {
  rs: "Rust: statements end with ; and blocks with }",
};
/** Languages named for the record: where lines or spaces carry meaning. */
const LINES_CARRY_MEANING: Record<string, string> = {
  py: "Python: indentation is nesting",
  pyi: "Python stubs",
  yaml: "YAML: indentation is nesting",
  yml: "YAML",
  js: "JavaScript: automatic semicolons",
  jsx: "JSX",
  mjs: "JavaScript",
  cjs: "JavaScript",
  ts: "TypeScript: automatic semicolons",
  tsx: "TSX",
  mts: "TypeScript",
  cts: "TypeScript",
  go: "Go: automatic semicolons",
  kt: "Kotlin: a line break ends a statement",
  kts: "Kotlin scripts",
  swift: "Swift: a line break ends a statement",
  scss: "SCSS: nesting by selector, indentation in its .sass form",
  less: "Less",
  mk: "Makefile: a recipe starts with a tab",
};

/** The closed list of languages that can be shape only (by extension). */
export const SHAPE_LANGUAGES: readonly string[] = Object.keys(LINE_LAYOUT_FREE);

export type LayoutRule = "free" | "lines" | "unknown";

/** How whitespace counts in the file at `path`. */
export function layoutOf(path: string | undefined): LayoutRule {
  if (!path) return "unknown";
  const base = path.split("/").pop() ?? path;
  if (/^(GNU)?makefile$/i.test(base)) return "lines";
  const dot = base.lastIndexOf(".");
  if (dot <= 0) return "unknown";
  const extension = base.slice(dot + 1).toLowerCase();
  if (Object.hasOwn(LINE_LAYOUT_FREE, extension)) return "free";
  if (Object.hasOwn(LINES_CARRY_MEANING, extension)) return "lines";
  return "unknown";
}

/** The opening of a raw string, a text block or a verbatim string, by any
 * prefix (`r#"`, `br#"`, `R"`, `u8R"`, `LR"`, `@"`, `@$"`, `$@"`, `"""`):
 * not tied to a word boundary, so no prefix can slip past it. */
const STRING_OPENERS = /(?:^|[^A-Za-z0-9_])(?:b?r#*"|(?:u8|u|U|L)?R#*"|@\$?"|\$@")|"""/;

/** A line that ends like code, or is a comment or an attribute. */
const CODE_END = /[;{}()[\],>=+\-*/|&]$/;
const CODE_START = /^(?:\/\/|\/\*|\*|#|@)/;

/** The quotes of a line that open or close a string: char literals such as
 * `'"'` and escaped quotes are not counted. */
function quotesIn(line: string): number {
  const bare = line.replace(/'(?:\\.|[^'\\])'/g, "").replace(/\\./g, "");
  return (bare.match(/"/g) ?? []).length;
}

/** Whether every line of the hunk, both sides, reads as code and not as
 * the inside of a string literal that began above the hunk (see the rule
 * about multi-line strings above). */
export function looksLikeCode(hunk: DiffHunk): boolean {
  const lines = hunk.lines.filter((line) => line.kind !== "note");
  for (const side of ["remove", "add"] as const) {
    const own = lines.filter((line) => line.kind === "context" || line.kind === side);
    if (own.reduce((sum, line) => sum + quotesIn(line.text), 0) % 2 !== 0) return false;
  }
  for (const { text } of lines) {
    if (STRING_OPENERS.test(text)) return false;
    const line = text.trim();
    if (line === "") continue;
    if (!CODE_END.test(line) && !CODE_START.test(line)) return false;
  }
  return true;
}

/** Whether the change only moved whitespace, by the closed rule above. */
function onlyShape(
  hunk: DiffHunk,
  path: string | undefined,
  sameTokens: boolean,
  strings: MultilineStrings | null | undefined,
): boolean {
  if (!sameTokens) return false;
  if (layoutOf(path) !== "free") return false;
  // The whole file decides whether a changed line sits in a string that
  // opened above the hunk; what the app does not know is never shape.
  if (touchesString(hunk, strings)) return false;
  // Whatever the language of the list: not hiding a change from the review
  // outweighs the list's being complete (a raw string in a `.h`, a prefix
  // the pattern does not know).
  if (!looksLikeCode(hunk)) return false;
  const written = (kind: "remove" | "add") =>
    hunk.lines
      .filter((line) => line.kind === kind)
      .map((line) => line.text.trim())
      .filter((line) => line !== "");
  const removed = written("remove");
  const added = written("add");
  if (removed.length !== added.length) return false;
  return removed.every((line, index) => line === added[index]);
}

/** What a hunk does to the code, measured on tokens; whether it is shape
 * only depends on the language of `path` (see above). In a file that `runs`
 * on the person's side, every hunk is a high risk, never shape. */
export function measureHunk(
  hunk: DiffHunk,
  path?: string,
  runs = false,
  strings?: MultilineStrings | null,
): HunkMeasure {
  const { removed, added } = changedSides(hunk);
  const before = tokens(removed);
  const after = tokens(added);
  const code = (list: Token[]) => list.filter((token) => !token.comment).map((t) => t.text);
  const comments = (list: Token[]) => list.filter((token) => token.comment).map((t) => t.text);
  const codeTokens = tokenDistance(code(before), code(after));
  const commentTokens = tokenDistance(comments(before), comments(after));
  const sameTokens = codeTokens === 0 && commentTokens === 0;
  let risk: HunkRisk;
  if (runs) risk = "high";
  else if (onlyShape(hunk, path, sameTokens, strings)) risk = "shape";
  else if (codeTokens <= LOW_AT_MOST) risk = "low";
  else if (codeTokens <= MEDIUM_AT_MOST) risk = "medium";
  else risk = "high";
  return { risk, runs, codeTokens, commentTokens };
}

/** Whether a hunk of the file at `path` only moved whitespace, as its
 * language reads it. */
export function isShapeOnly(
  hunk: DiffHunk,
  path?: string,
  strings?: MultilineStrings | null,
): boolean {
  return measureHunk(hunk, path, false, strings).risk === "shape";
}

/** A file's hunks with their measures. */
export type ReviewedHunk = DiffHunk & HunkMeasure & { path: string };

export function reviewHunks(
  path: string,
  diff: string | null | undefined,
  cut = false,
  runs = false,
  strings?: MultilineStrings | null,
) {
  return parseHunks(diff, cut).map(
    (hunk): ReviewedHunk => ({ ...hunk, ...measureHunk(hunk, path, runs, strings), path }),
  );
}

/** The hunks the review shows, in order, shape-only ones left out when
 * the person hides them. */
export function visibleHunks(hunks: ReviewedHunk[], hideShape: boolean): ReviewedHunk[] {
  return hideShape ? hunks.filter((hunk) => hunk.risk !== "shape") : hunks;
}

/** The next position in a list of `count` items from `current` (`-1` when
 * none is chosen yet), stopping at both ends. */
export function step(current: number, count: number, by: 1 | -1): number {
  if (count === 0) return -1;
  if (current < 0) return by === 1 ? 0 : count - 1;
  return Math.min(count - 1, Math.max(0, current + by));
}

/** A comment the person left on a hunk, sent to the agent with the rest. */
export type HunkComment = {
  path: string;
  header: string;
  /** The lines of the new side the hunk covers, for the agent to find it. */
  lines: { start: number; end: number };
  excerpt: string;
  text: string;
};

/** The lines of the new side a hunk covers. */
export function newLines(hunk: DiffHunk): { start: number; end: number } {
  const start = hunk.newStart;
  return { start, end: Math.max(start, start + hunk.newLines - 1) };
}

/** At most this many lines of each hunk travel with its comment. */
const EXCERPT_LINES = 12;

export function commentOn(hunk: DiffHunk & { path: string }, text: string): HunkComment {
  const shown = hunk.lines.filter((line) => line.kind !== "note").slice(0, EXCERPT_LINES);
  const excerpt = shown
    .map((line) => `${line.kind === "add" ? "+" : line.kind === "remove" ? "-" : " "}${line.text}`)
    .join("\n");
  return {
    path: hunk.path,
    header: hunk.header,
    lines: newLines(hunk),
    excerpt,
    text: text.trim(),
  };
}
