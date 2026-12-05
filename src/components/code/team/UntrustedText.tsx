import { useState } from "react";
import { t } from "../../../lib/i18n";

const SHOWN = 1200;

/**
 * A model's text, shown as text and nothing more (lot C7.6). A plan, a
 * coder's reply, the proof a criterion gives: all of it was written by a
 * model, and some of it may have been written by a page the model read.
 * It is never HTML, never Markdown, never a link: a React text node inside
 * a `<pre>`, so an address in it is characters and a tag is characters.
 * Long text is cut and can be opened whole.
 */
export function UntrustedText({
  text,
  className,
  max = SHOWN,
}: {
  text: string;
  className?: string;
  max?: number;
}) {
  const [whole, setWhole] = useState(false);
  const cut = !whole && text.length > max;
  return (
    <>
      <pre className={["team-text", className].filter(Boolean).join(" ")} data-untrusted="true">
        {cut ? text.slice(0, max) : text}
      </pre>
      {cut ? (
        <button type="button" className="team-link" onClick={() => setWhole(true)}>
          {t("Show all")}
        </button>
      ) : null}
    </>
  );
}
