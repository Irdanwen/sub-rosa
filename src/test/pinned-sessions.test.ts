// The pinned chats of the sidebar (X2, pass 4 took these helpers out of
// Sidebar.tsx; pass 5, B-e gives them their own tests): what is read from
// storage, what is written back, and the order a pinned chat keeps.

import { beforeEach, describe, expect, it } from "vitest";
import {
  buildPinnedSessionOrderIndex,
  pinnedSessionOrder,
  readPinnedAgentSessionIds,
  writePinnedAgentSessionIds,
} from "../components/sidebar/pinned-sessions";

const KEY = "june:pinned-agent-session-ids";

beforeEach(() => {
  window.localStorage.clear();
});

describe("reading the pinned chats", () => {
  it("is empty when nothing was written", () => {
    expect(readPinnedAgentSessionIds().size).toBe(0);
  });

  it("reads what was written, in the order it was written", () => {
    window.localStorage.setItem(KEY, JSON.stringify(["b", "a", "c"]));
    expect([...readPinnedAgentSessionIds()]).toEqual(["b", "a", "c"]);
  });

  it("keeps only the ids that are text", () => {
    window.localStorage.setItem(KEY, JSON.stringify(["a", 3, null, { id: "x" }, "b"]));
    expect([...readPinnedAgentSessionIds()]).toEqual(["a", "b"]);
  });

  it("tells nothing for storage that is not a list or not JSON", () => {
    window.localStorage.setItem(KEY, JSON.stringify({ a: 1 }));
    expect(readPinnedAgentSessionIds().size).toBe(0);
    window.localStorage.setItem(KEY, "{not json");
    expect(readPinnedAgentSessionIds().size).toBe(0);
  });
});

describe("writing the pinned chats", () => {
  it("writes the list that reading gives back", () => {
    writePinnedAgentSessionIds(new Set(["z", "y"]));
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? "null")).toEqual(["z", "y"]);
    expect([...readPinnedAgentSessionIds()]).toEqual(["z", "y"]);
  });

  it("writes an empty list when nothing is pinned any more", () => {
    writePinnedAgentSessionIds(new Set(["a"]));
    writePinnedAgentSessionIds(new Set());
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? "null")).toEqual([]);
  });

  it("does not throw when the storage refuses the write", () => {
    const original = Storage.prototype.setItem;
    Storage.prototype.setItem = () => {
      throw new Error("quota");
    };
    try {
      expect(() => writePinnedAgentSessionIds(new Set(["a"]))).not.toThrow();
    } finally {
      Storage.prototype.setItem = original;
    }
  });
});

describe("the order of the pinned chats", () => {
  it("numbers the chats from zero, in the order of the set", () => {
    const index = buildPinnedSessionOrderIndex(new Set(["c", "a", "b"]));
    expect(pinnedSessionOrder(index, "c")).toBe(0);
    expect(pinnedSessionOrder(index, "a")).toBe(1);
    expect(pinnedSessionOrder(index, "b")).toBe(2);
    expect(index.size).toBe(3);
  });

  it("puts a chat that is not pinned after every pinned one", () => {
    const index = buildPinnedSessionOrderIndex(new Set(["a"]));
    expect(pinnedSessionOrder(index, "other")).toBe(Number.MAX_SAFE_INTEGER);
    expect(pinnedSessionOrder(index, "other")).toBeGreaterThan(pinnedSessionOrder(index, "a"));
    expect(pinnedSessionOrder(new Map(), "a")).toBe(Number.MAX_SAFE_INTEGER);
  });
});
