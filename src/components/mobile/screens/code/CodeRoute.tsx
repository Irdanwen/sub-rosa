import { CodeKeysScreen } from "./CodeKeysScreen";
import { CodeRunScreen } from "./CodeRunScreen";
import { CodeRunsScreen } from "./CodeRunsScreen";

/** The phone's code supervision screens (lot C6.3), as the shell pushes them. */
export type CodeRouteSpec =
  | { view: "code-runs" }
  | { view: "code-run"; runId: string }
  | { view: "code-keys" };

/**
 * The one place the shell mounts the supervision screens. They read the
 * mirrors on mount and on `subrosa://sync-updated`, never on a clock; the
 * shell only renders this component (src/test/code-run-mirrors-no-polling).
 * Reading aloud is the shell's to give (`speak`): the voice settings live
 * there, and nothing here reaches past the closed list.
 */
export function CodeRoute({
  route,
  onBack,
  onOpen,
  speak,
  biometric = false,
}: {
  route: CodeRouteSpec;
  onBack: () => void;
  onOpen: (route: CodeRouteSpec) => void;
  speak?: (text: string) => Promise<string | null>;
  /** Whether this phone's key asks for Face ID (iOS). */
  biometric?: boolean;
}) {
  if (route.view === "code-run") {
    return (
      <CodeRunScreen
        runId={route.runId}
        onBack={onBack}
        onOpenKeys={() => onOpen({ view: "code-keys" })}
        speak={speak}
        biometric={biometric}
      />
    );
  }
  if (route.view === "code-keys") {
    return <CodeKeysScreen onBack={onBack} biometric={biometric} />;
  }
  return (
    <CodeRunsScreen
      onBack={onBack}
      onOpenRun={(runId) => onOpen({ view: "code-run", runId })}
      onOpenKeys={() => onOpen({ view: "code-keys" })}
    />
  );
}
