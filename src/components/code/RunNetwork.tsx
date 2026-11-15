import "../../styles/code-guards.css";
import { IconGlobe } from "central-icons/IconGlobe";
import { type FormEvent, useCallback, useEffect, useRef, useState } from "react";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import { useModalFocus } from "../../lib/modal-focus";
import {
  allowHostForRun,
  codeRunNetwork,
  type RunNetwork as Network,
  type RunNetworkRefusal,
} from "../../lib/code/network";

/** How often an open card reads the run's network again. */
const REFRESH_MS = 4000;

/**
 * The run's network in the run bar (lot C4.1, ADR-0127): what its own
 * proxy may open, the hosts it opened, its recent refusals, and "Allow for
 * this run", which never reaches beyond the run. Without a jail there is no
 * proxy to impose, and the label says so.
 */
export function RunNetwork({ sessionId }: { sessionId: string }) {
  const [network, setNetwork] = useState<Network | null>(null);
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);
  const card = useRef<HTMLSpanElement>(null);
  useModalFocus(card, { open, onClose: () => setOpen(false) });

  const load = useCallback(() => {
    codeRunNetwork(sessionId)
      .then(setNetwork)
      .catch(() => setNetwork(null));
  }, [sessionId]);

  useEffect(() => {
    load();
    if (!open) return;
    const timer = window.setInterval(load, REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [load, open]);

  if (!network) return null;

  const allow = (host: string) => {
    setError(null);
    // The run the card shows: Rust refuses if it is no longer the chat's.
    const runId = network.runId;
    if (!runId) return;
    allowHostForRun(sessionId, runId, host)
      .then((next) => {
        setNetwork(next);
        setDraft("");
      })
      .catch((cause) => setError(messageFromError(cause)));
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (draft.trim()) allow(draft.trim());
  };

  return (
    <span className="code-guards">
      <button
        type="button"
        className="code-mode-toggle"
        data-network={network.state}
        aria-expanded={open}
        title={titleOf(network)}
        onClick={() => setOpen((value) => !value)}
      >
        <IconGlobe size={13} aria-hidden />
        {labelOf(network)}
      </button>
      {open ? (
        <span className="code-guards-cards">
          <span
            ref={card}
            className="code-guards-card code-network-card"
            role="dialog"
            aria-label={t("Run network")}
          >
            <span className="code-guards-card-text">
              <span className="code-guards-card-title">{t("Run network")}</span>
              <span className="code-guards-card-body">{titleOf(network)}</span>
              {network.ledgerUnavailable ? (
                <span className="code-guards-error" role="alert">
                  {network.lost === 1
                    ? t(
                        "The run's egress ledger cannot be written: every connection is refused, and 1 row was lost.",
                      )
                    : t(
                        "The run's egress ledger cannot be written: every connection is refused, and {count} rows were lost.",
                        {
                          count: network.lost,
                        },
                      )}
                </span>
              ) : null}
              {network.state === "filtered" ? (
                <>
                  <span className="code-network-heading">{t("Hosts this run may open")}</span>
                  {network.hosts.length ? (
                    <span className="code-network-list">
                      {network.hosts.map((host) => (
                        <span key={host} className="code-network-host">
                          {host}
                          {openedCount(network, host)}
                        </span>
                      ))}
                    </span>
                  ) : (
                    <span className="code-guards-card-body">
                      {t("None yet: every host is refused.")}
                    </span>
                  )}
                  <span className="code-network-heading">{t("Recent refusals")}</span>
                  {network.refusals.length ? (
                    <span className="code-network-list">
                      {network.refusals
                        .slice()
                        .reverse()
                        .map((refusal) => (
                          <Refusal
                            key={`${refusal.at}-${refusal.host}`}
                            refusal={refusal}
                            onAllow={() => allow(refusal.host)}
                          />
                        ))}
                    </span>
                  ) : (
                    <span className="code-guards-card-body">{t("Nothing was refused.")}</span>
                  )}
                  <form className="code-guards-budget-form" onSubmit={submit}>
                    <label className="code-guards-budget-label">
                      {t("Host")}
                      <input
                        className="code-guards-budget-input code-network-input"
                        type="text"
                        value={draft}
                        aria-invalid={error ? true : undefined}
                        onChange={(event) => setDraft(event.target.value)}
                      />
                    </label>
                    <button type="submit" className="code-mode-toggle">
                      {t("Allow for this run")}
                    </button>
                  </form>
                  {error ? (
                    <span className="code-guards-error" role="alert">
                      {error}
                    </span>
                  ) : null}
                </>
              ) : null}
            </span>
          </span>
        </span>
      ) : null}
    </span>
  );
}

function openedCount(network: Network, host: string): string {
  const found = network.opened.find(([name]) => name === host);
  if (!found) return "";
  return ` · ${found[1] === 1 ? t("1 connection") : t("{count} connections", { count: found[1] })}`;
}

function Refusal({ refusal, onAllow }: { refusal: RunNetworkRefusal; onAllow: () => void }) {
  return (
    <span className="code-network-refusal">
      <span className="code-network-host">
        {refusal.host}:{refusal.port}
      </span>
      <span className="code-guards-card-body">{reasonText(refusal.reason)}</span>
      {refusal.reason === "not on the run's list" ? (
        <button type="button" className="code-mode-toggle" onClick={onAllow}>
          {t("Allow for this run")}
        </button>
      ) : null}
    </span>
  );
}

function labelOf(network: Network): string {
  switch (network.state) {
    case "filtered":
      return network.hosts.length === 1
        ? t("Network: 1 host")
        : t("Network: {count} hosts", { count: network.hosts.length });
    case "unfiltered":
      return t("Network not filtered");
    default:
      return t("Without sandbox");
  }
}

function titleOf(network: Network): string {
  switch (network.state) {
    case "filtered":
      return t(
        "This run reaches the network only through a proxy of its own, which opens the hosts listed here and refuses everything else. It filters by name and address: behind a shared front such as a CDN, it does not guarantee the final site.",
      );
    case "unfiltered":
      return t(
        "This run shares the network of the app's assistant: the sandbox limits what it writes, not where it connects. A runtime of its own for Code mode comes in a later lot.",
      );
    default:
      return t("Without sandbox: nothing limits what the assistant writes or where it connects.");
  }
}

/** The proxy's reason, in words a person reads. */
function reasonText(reason: string): string {
  switch (reason) {
    case "not on the run's list":
      return t("Not on this run's list.");
    case "loopback":
    case "resolves to loopback":
      return t("Points at this machine.");
    case "private":
    case "resolves to a private address":
    case "on this machine's network":
    case "reserved-name":
    case "single-label":
      return t("Points at your local network.");
    case "link-local":
    case "resolves to link-local":
      return t("Points at a link-local address, where cloud metadata lives.");
    case "ip-literal":
      return t("An address written as one is refused unless declared.");
    case "port":
      return t("Only HTTPS on port 443 and HTTP on port 80 go through.");
    case "masked credential in clear text":
    case "masked credential to a host not approved for it":
      return t("A masked credential was in the request.");
    case "TLS name differs from the host":
    case "no readable TLS name":
      return t("The secure connection did not name the host it asked for.");
    case "this machine's networks cannot be read":
      return t("This machine's networks could not be read, so nothing is opened.");
    case "too many connections":
      return t("Too many connections at once: try again.");
    case "egress ledger unavailable":
      return t("The run's egress ledger cannot be written, so nothing is opened.");
    case "masked credential, encoded":
      return t("A masked credential was in the request.");
    case "malformed host":
    case "unreadable request":
    case "not a proxy request":
    case "a body the proxy cannot bound":
      return t("The request could not be read as one, so it was refused.");
    case "run closed":
      return t("The run had ended.");
    case "no valid run token":
      return t("The request did not carry this run's token.");
    default:
      return t("Refused by the run's network filter.");
  }
}
