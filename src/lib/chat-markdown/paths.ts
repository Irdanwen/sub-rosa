// File paths in a reply. The agent names the files it writes by their
// absolute path; the renderer marks them so they wrap cleanly and so a chat
// surface can turn one into a file card (plan Finition, D3) through the
// `renderPath` extension point.

/** A whole string that is an absolute path: `/…`, `~/…` or `C:\…`, with at
 * least two segments and no scheme. */
const WHOLE_PATH = /^(?:~\/|\/|[A-Za-z]:[\\/])(?:[^\s/\\]+[\\/])+[^\s/\\]*$/;

/** An absolute path inside prose, which needs a file extension to count: a
 * bare `/` in a sentence ("and/or", "km/h") must stay text. */
const PATH_IN_TEXT =
  /(^|[\s([{"'\u00AB\u201C])((?:~\/|\/)(?:[\w.@%+~-]+\/)+[\w.@%+~-]*\.[A-Za-z0-9]{1,8})(?=$|[\s)\]}"',;:!?\u00BB\u201D]|\.(?:\s|$))/g;

export function isFilePath(text: string): boolean {
  return !text.includes("://") && WHOLE_PATH.test(text.trim());
}

export type TextPiece = { kind: "text"; text: string } | { kind: "path"; text: string };

/** Splits prose into text and the absolute file paths it holds. */
export function splitPaths(text: string): TextPiece[] {
  const pieces: TextPiece[] = [];
  let last = 0;
  PATH_IN_TEXT.lastIndex = 0;
  for (let match = PATH_IN_TEXT.exec(text); match; match = PATH_IN_TEXT.exec(text)) {
    const start = match.index + match[1].length;
    if (start > last) pieces.push({ kind: "text", text: text.slice(last, start) });
    pieces.push({ kind: "path", text: match[2] });
    last = start + match[2].length;
  }
  if (last < text.length) pieces.push({ kind: "text", text: text.slice(last) });
  return pieces;
}
