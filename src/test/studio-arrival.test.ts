/**
 * A render arriving in the media is shown and, unless the person turned it
 * off, heard (ADR-0170, B5): once per arrival, quiet, off by default when the
 * system reduces motion, and never for opening the media or importing a file.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ARRIVAL_SOUND_KEY,
  ARRIVAL_WINDOW_MS,
  CHIME_GAP_MS,
  announceArrival,
  arrivalSoundOn,
  arrivals,
  setArrivalSound,
} from "../lib/studio/arrival";

const play = vi.fn(async () => {});
let reduce = false;

beforeEach(() => {
  window.localStorage.clear();
  reduce = false;
  play.mockClear();
  vi.stubGlobal(
    "Audio",
    class {
      volume = 1;
      play = play;
    },
  );
  window.matchMedia = ((query: string) => ({
    matches: query.includes("reduce") && reduce,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
});
afterEach(() => vi.unstubAllGlobals());

describe("the arrival chime setting", () => {
  it("is on by default, and off by default when the system reduces motion", () => {
    expect(arrivalSoundOn()).toBe(true);
    reduce = true;
    expect(arrivalSoundOn()).toBe(false);
  });

  it("follows the person's choice over the system's", () => {
    reduce = true;
    setArrivalSound(true);
    expect(window.localStorage.getItem(ARRIVAL_SOUND_KEY)).toBe("on");
    expect(arrivalSoundOn()).toBe(true);
    reduce = false;
    setArrivalSound(false);
    expect(arrivalSoundOn()).toBe(false);
  });
});

describe("what counts as an arrival", () => {
  const now = 1_000_000_000;
  const file = (id: string, model: string, age: number) => ({ id, model, createdAt: now - age });

  it("is nothing on the media's first read", () => {
    expect(arrivals(undefined, [file("a", "flux", 0)], now)).toEqual([]);
  });

  it("is a recent file a model made that was not there before", () => {
    const seen = new Set(["old"]);
    expect(
      arrivals(
        seen,
        [
          file("old", "flux", 0),
          file("render", "flux", 1000),
          // The person's own import: already seen.
          file("import", "", 1000),
          // The person's own export from the timeline: not news to them.
          file("export", "assembly", 1000),
          // Found, not arriving: synced from another device long after.
          file("synced", "flux", ARRIVAL_WINDOW_MS + 1),
        ],
        now,
      ),
    ).toEqual(["render"]);
  });
});

describe("the chime", () => {
  it("plays once for arrivals close together, quietly", () => {
    const at = 5_000_000;
    expect(announceArrival(at)).toBe(true);
    expect(announceArrival(at + 200)).toBe(false);
    expect(play).toHaveBeenCalledTimes(1);
    expect(announceArrival(at + CHIME_GAP_MS + 1)).toBe(true);
    expect(play).toHaveBeenCalledTimes(2);
  });

  it("stays silent when turned off", () => {
    setArrivalSound(false);
    expect(announceArrival(9_000_000)).toBe(false);
    expect(play).not.toHaveBeenCalled();
  });
});
