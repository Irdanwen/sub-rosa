import { type ReactNode, useEffect, useRef, useState } from "react";
import { lastSpaceVia, type Space, useSpace } from "../../lib/code/space";

/** Leaving takes 120 ms and entering 180 ms (src/styles/code-space.css). */
export const SPACE_LEAVE_MS = 120;

function reducedMotion() {
  return (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

/**
 * What the sidebar shows under the places, for the chosen space. A change by
 * pointer slides the old content out and the new one in (8 px, toward the side
 * of the space chosen). A change by keyboard, and every change under reduced
 * motion, is immediate: a gesture repeated by key is never animated.
 */
export function SpaceStage({ render }: { render: (space: Space) => ReactNode }) {
  const wanted = useSpace();
  const [shown, setShown] = useState<Space>(wanted);
  const [phase, setPhase] = useState<"rest" | "out" | "in">("rest");
  const timer = useRef<number | undefined>(undefined);

  // biome-ignore lint/correctness/useExhaustiveDependencies: it answers a change of the wanted space only
  useEffect(() => {
    if (wanted === shown && phase === "rest") return;
    window.clearTimeout(timer.current);
    if (lastSpaceVia() !== "pointer" || reducedMotion()) {
      setShown(wanted);
      setPhase("rest");
      return;
    }
    setPhase("out");
    timer.current = window.setTimeout(() => {
      setShown(wanted);
      setPhase("in");
    }, SPACE_LEAVE_MS);
    return () => window.clearTimeout(timer.current);
  }, [wanted]);

  return (
    <div
      className="space-stage"
      data-space={shown}
      data-phase={phase}
      data-toward={wanted === "code" ? "code" : "chat"}
      onAnimationEnd={() => phase === "in" && setPhase("rest")}
    >
      {render(shown)}
    </div>
  );
}
