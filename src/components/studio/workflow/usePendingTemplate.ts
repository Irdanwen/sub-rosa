import { useEffect, useRef } from "react";

/**
 * Copies the template the Studio home's mosaic asked for, once (ADR-0170). A
 * copy is a new workflow in the library, so a second run of the effect for
 * the same request (React's development double run, or a callback whose
 * identity changed) must not make a second one. A request cleared and asked
 * again copies again.
 */
export function usePendingTemplate(
  pendingTemplateId: string | undefined,
  applyTemplate: (templateId: string) => void,
  onApplied: (() => void) | undefined,
): void {
  const applied = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (!pendingTemplateId) {
      applied.current = undefined;
      return;
    }
    if (applied.current === pendingTemplateId) return;
    applied.current = pendingTemplateId;
    applyTemplate(pendingTemplateId);
    onApplied?.();
  }, [pendingTemplateId, applyTemplate, onApplied]);
}
