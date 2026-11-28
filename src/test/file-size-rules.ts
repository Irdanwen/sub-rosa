// The file-size ratchet's rule, apart from the tree it reads, so it can be
// tried on sizes made up for the purpose (src/test/file-size-ratchet.test.ts).
//
// - A file above the ceiling is held at its recorded size (`exceptions`).
// - A file held under the ceiling (`held`, lot C8.5 second pass: lib.rs and
//   its two command lists) is held at its recorded size too, and that size
//   must be its size now: a shrink lowers the entry, so it can never grow
//   back. A plain ceiling would let it regrow up to the ceiling.
// - Every other file stays under the ceiling.

export type Ratchet = {
  ceiling: number;
  exceptions: Record<string, number>;
  held?: Record<string, number>;
};

/** What breaks the ratchet: each line names the file and why. Pure. */
export function ratchetOffenders(sizes: Map<string, number>, ratchet: Ratchet): string[] {
  const offenders: string[] = [];
  const held = ratchet.held ?? {};
  for (const [path, lines] of sizes) {
    const allowed = held[path] ?? ratchet.exceptions[path] ?? ratchet.ceiling;
    if (lines > allowed) offenders.push(`${path}: ${lines} lines (allowed ${allowed})`);
  }
  for (const [path, recorded] of Object.entries(held)) {
    const lines = sizes.get(path);
    if (lines === undefined) offenders.push(`${path}: held but missing`);
    else if (recorded > ratchet.ceiling) offenders.push(`${path}: held above the ceiling`);
    else if (lines < recorded)
      offenders.push(`${path}: ${lines} lines, lower its held size from ${recorded}`);
  }
  return offenders;
}
