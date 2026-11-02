import "../../styles/code-guards.css";
import { useState } from "react";
import { codeFullOutput, type FullOutput as Output } from "../../lib/code/guards";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";

/**
 * "See the full output" on a tool row whose result the runtime kept in a file
 * because it was too long (lot C1.6): the model read a preview, the file has
 * everything. Rust reads it confined and at most 1 MB of it
 * (`code_full_output`); it is fetched only when asked.
 */
export function FullOutputLink({ toolCallId }: { toolCallId: string }) {
  const [state, setState] = useState<
    | { kind: "closed" }
    | { kind: "loading" }
    | { kind: "shown"; output: Output }
    | { kind: "gone" }
    | { kind: "failed"; message: string }
  >({ kind: "closed" });

  const toggle = () => {
    if (state.kind === "shown") {
      setState({ kind: "closed" });
      return;
    }
    setState({ kind: "loading" });
    void codeFullOutput(toolCallId)
      .then((output) => setState(output ? { kind: "shown", output } : { kind: "gone" }))
      .catch((cause) => setState({ kind: "failed", message: messageFromError(cause) }));
  };

  return (
    <div className="code-full-output">
      <button
        type="button"
        className="code-full-output-toggle"
        aria-expanded={state.kind === "shown"}
        disabled={state.kind === "loading"}
        onClick={toggle}
      >
        {state.kind === "shown" ? t("Hide the full output") : t("See the full output")}
      </button>
      {state.kind === "shown" ? (
        <>
          <pre className="code-full-output-text">{state.output.text}</pre>
          {state.output.truncated ? (
            <span className="code-full-output-note">{t("Only the first megabyte is shown.")}</span>
          ) : null}
        </>
      ) : null}
      {state.kind === "gone" ? (
        <span className="code-full-output-note">
          {t("The full output is no longer kept on this computer.")}
        </span>
      ) : null}
      {state.kind === "failed" ? (
        <span className="code-full-output-note" role="alert">
          {state.message}
        </span>
      ) : null}
    </div>
  );
}
