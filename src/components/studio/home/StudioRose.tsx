// The Studio's home opens on the rose (ADR-0170, B5). It blooms the first time
// the home is shown in a session and then simply stands: something seen every
// time the Studio opens gets no motion after the first. With reduced motion
// it never moves.
//
// The path is the brand's rose (`ROSE_MARK_PATH`, twelve crescent petals on
// the golden angle): the home draws large, so it takes the full cut.

import { useEffect, useState } from "react";
import { ROSE_MARK_PATH, ROSE_MARK_VIEWBOX } from "../../brand/roseMark";

export const ROSE_BLOOMED_KEY = "os-june:studio-rose-bloomed";

function bloomedAlready(): boolean {
  try {
    return window.sessionStorage.getItem(ROSE_BLOOMED_KEY) === "1";
  } catch {
    return true;
  }
}

export function StudioRose() {
  // Read once, written after: a remount in the same session stands still.
  const [bloom] = useState(() => !bloomedAlready());
  useEffect(() => {
    try {
      window.sessionStorage.setItem(ROSE_BLOOMED_KEY, "1");
    } catch {
      // Without storage the rose blooms on each visit; it is still once a view.
    }
  }, []);
  return (
    <svg
      className="studio-home-rose"
      data-bloom={bloom ? "true" : undefined}
      viewBox={ROSE_MARK_VIEWBOX}
      aria-hidden="true"
      focusable="false"
    >
      <path d={ROSE_MARK_PATH} />
    </svg>
  );
}
