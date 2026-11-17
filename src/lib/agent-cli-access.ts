/** The literal token an earlier soul told the agent to emit to request the
 * "Agent CLI access" setting. The setting is retired (lot C4.5: the coding
 * CLIs run as the engine of a code run instead), and the soul no longer
 * names the token; an old transcript's token still renders as a card that
 * says what replaced it, never as text. */
export const AGENT_CLI_ACCESS_REQUEST_TOKEN = "[REQUEST:AGENT_CLI_ACCESS]";

export function hasAgentCliAccessRequest(text: string) {
  return text.includes(AGENT_CLI_ACCESS_REQUEST_TOKEN);
}

/** Removes the request token (and the blank line it sat on) from display
 * text; the card renders in its place. */
export function stripAgentCliAccessRequest(text: string) {
  return text
    .split(AGENT_CLI_ACCESS_REQUEST_TOKEN)
    .join("")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}
