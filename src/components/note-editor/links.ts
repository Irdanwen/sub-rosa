/**
 * What a person pastes is `example.com` more often than `https://example.com`.
 * A bare host is given https; anything already carrying a scheme the schema
 * allows is left alone, and anything else is refused rather than written as a
 * link the app would not open.
 */
export function normalizeHref(raw: string): string | null {
  const value = raw.trim();
  if (!value) return null;
  if (/^(https?:\/\/|mailto:)/i.test(value)) return value;
  if (/^[^\s:]+@[^\s:]+\.[^\s:]+$/.test(value)) return `mailto:${value}`;
  if (/^[a-z][a-z\d+.-]*:/i.test(value)) return null;
  return `https://${value}`;
}
