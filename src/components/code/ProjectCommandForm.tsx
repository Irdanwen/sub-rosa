import { IconConsoleSimple } from "central-icons/IconConsoleSimple";
import { IconFileText } from "central-icons/IconFileText";
import { useState } from "react";
import {
  type ProjectCommand,
  type ProjectCommandParam,
  paramProblem,
  useProjectCommandRequest,
} from "../../lib/code/project-commands";
import { visible } from "../../lib/code/project-trust";
import { t } from "../../lib/i18n";
import { Dialog } from "../ui/Dialog";

/**
 * What the composer asks while it prepares a folder's command (lot C3.3):
 * the command's typed fields when a required one is missing, and the files
 * out of the folder it would include, which the rules ask about. Mounted
 * with the session bar's trust chip, while Code mode is on.
 */
export function ProjectCommandDialogs() {
  const request = useProjectCommandRequest();
  if (!request) return null;
  if (request.kind === "form") {
    return (
      <ProjectCommandForm
        command={request.command}
        initial={request.values}
        onDone={request.resolve}
      />
    );
  }
  return (
    <Dialog
      open
      onClose={() => request.resolve(false)}
      className="code-trust-dialog"
      leading={<IconFileText size={16} aria-hidden />}
      title={t("Include files from outside this folder?")}
      description={t(
        "/{name} includes these files in the message it sends. Your rules, or the kind of file, ask you before they are read.",
        { name: request.command.name },
      )}
      footer={
        <>
          <button
            type="button"
            className="btn btn-secondary"
            onClick={() => request.resolve(false)}
          >
            {t("Do not send")}
          </button>
          <button type="button" className="btn btn-primary" onClick={() => request.resolve(true)}>
            {t("Include them")}
          </button>
        </>
      }
    >
      <ul className="code-command-paths">
        {request.paths.map((path) => (
          <li key={path}>
            <code>{visible(path)}</code>
            {request.secret.includes(path) ? (
              <span className="code-command-secret">
                {t("An environment file: its content goes to the model.")}
              </span>
            ) : null}
          </li>
        ))}
      </ul>
    </Dialog>
  );
}

/** The command's typed fields: text, number, a list of choices, or a file. */
export function ProjectCommandForm({
  command,
  initial,
  onDone,
}: {
  command: ProjectCommand;
  initial: Record<string, string>;
  onDone: (values: Record<string, string> | null) => void;
}) {
  const [values, setValues] = useState<Record<string, string>>(initial);
  const [tried, setTried] = useState(false);
  const problems = Object.fromEntries(
    command.params.map((param) => [param.key, paramProblem(param, values[param.key] ?? "")]),
  );
  const valid = Object.values(problems).every((problem) => problem === null);
  const submit = () => {
    setTried(true);
    if (valid) onDone(values);
  };
  return (
    <Dialog
      open
      onClose={() => onDone(null)}
      className="code-trust-dialog"
      leading={<IconConsoleSimple size={16} aria-hidden />}
      title={t("Fill in /{name}", { name: command.name })}
      description={command.description || undefined}
      initialFocusSelector=".code-command-field input, .code-command-field select"
      footer={
        <>
          <button type="button" className="btn btn-secondary" onClick={() => onDone(null)}>
            {t("Cancel")}
          </button>
          <button
            type="submit"
            form="code-command-form"
            className="btn btn-primary"
            disabled={tried && !valid}
          >
            {t("Send")}
          </button>
        </>
      }
    >
      <form
        id="code-command-form"
        className="code-command-form"
        onSubmit={(event) => {
          event.preventDefault();
          submit();
        }}
      >
        {command.params.map((param) => (
          <Field
            key={param.key}
            param={param}
            value={values[param.key] ?? ""}
            problem={tried ? problems[param.key] : null}
            onChange={(value) => setValues((current) => ({ ...current, [param.key]: value }))}
          />
        ))}
      </form>
    </Dialog>
  );
}

function Field({
  param,
  value,
  problem,
  onChange,
}: {
  param: ProjectCommandParam;
  value: string;
  problem: string | null | undefined;
  onChange: (value: string) => void;
}) {
  const id = `code-command-${param.key}`;
  return (
    <div className="code-command-field">
      <label htmlFor={id}>
        {param.key}
        {param.required ? null : <span className="code-command-optional"> {t("(optional)")}</span>}
      </label>
      {param.inputType === "select" ? (
        <select id={id} value={value} onChange={(event) => onChange(event.target.value)}>
          <option value="">{t("Choose")}</option>
          {(param.options ?? []).map((option) => (
            <option key={option} value={option}>
              {option}
            </option>
          ))}
        </select>
      ) : (
        <input
          id={id}
          type={param.inputType === "number" ? "number" : "text"}
          value={value}
          placeholder={param.inputType === "file" ? t("Path to a file") : undefined}
          aria-invalid={problem ? true : undefined}
          onChange={(event) => onChange(event.target.value)}
        />
      )}
      {param.description ? <p className="code-trust-note">{param.description}</p> : null}
      {problem ? <p className="code-trust-error">{problem}</p> : null}
    </div>
  );
}
