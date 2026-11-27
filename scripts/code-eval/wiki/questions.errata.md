# Errata of `questions.jsonl` (lot C8.3)

The questions were frozen before the first measure (commit e0935a2c7) and stay as
they were written. A fault found since is written here, dated, never in the file.

## 2026-11-27: zustand-08, the expected answer is wrong

- **Question:** "How does the shallow function compare Maps, Sets and other iterables?"
- **Expected, as frozen:** Maps entry by entry; "other iterables (Set, arrays)" in order,
  element by element.
- **What the code does** (`src/vanilla/shallow.ts`, zustand v5.0.3): a value with an
  `entries()` method goes through `compareEntries`, and a `Set` has one, as a `Map` does.
  So a `Set` is compared by its entries, not in order with the other iterables. Arrays
  have `entries()` too; neither the expected answer nor the wiki's answer says so.
- **Correct expected answer:** values with `entries()` (a `Map`, a `Set`, an array) are
  compared entry by entry with `Object.is`; other iterables element by element in order;
  plain objects by their `Object.entries`.
- **Effect on the gate:** none on the judge's count. Its two verdicts on zustand-08
  (map off, map on) held no reply and were counted wrong. Read against the code, the
  answer is right, as the author's reading and the counter-review's found.

| Count, map off | As frozen | zustand-08 corrected | zustand-08 left out |
|---|---|---|---|
| Judge | 53/60 (88.3 %) | 53/60 (88.3 %) | 53/59 (89.8 %) |
| Read against the code | 56/60 (93.3 %) | 56/60 (93.3 %) | 55/59 (93.2 %) |

## 2026-11-27: chi-10 is arguable

chi's own comments disagree: the interface (`chi.go:76-77`) says a group gets a "fresh
middleware stack", the code (`With`, `mux.go:249-255`) copies the stack only for an
inline parent, and `mux.go:265` says "copy". The author counted the answer ("fresh")
wrong; the counter-review counts it rather right. The question stays; read as right,
the count read against the code is 57/60.
