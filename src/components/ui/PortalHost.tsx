import { createContext, type ReactNode, useContext, useLayoutEffect, useState } from "react";

/**
 * Where a portaled surface (a dialog, a popover, a tooltip) is mounted.
 *
 * A portal leaves the subtree it was opened from, and so leaves whatever that
 * subtree said about its tokens: a dialog opened in the Studio's dark room
 * (ADR-0170) would open light in the middle of it. A view that grounds its own
 * palette wraps itself in a `PortalHost` with the same class, and every
 * surface it opens lands in a container carrying that class, at the end of
 * the document body like any other portal. Outside a host, the body.
 */
const PortalHostContext = createContext<HTMLElement | null>(null);

export function usePortalHost(): HTMLElement {
  return useContext(PortalHostContext) ?? document.body;
}

export function PortalHost({ className, children }: { className: string; children: ReactNode }) {
  // Created at once, so a surface open on the first render already has its
  // home; attached before paint, removed with the view.
  const [host] = useState(() => {
    const element = document.createElement("div");
    element.dataset.portalHost = "true";
    return element;
  });
  host.className = className;
  useLayoutEffect(() => {
    document.body.appendChild(host);
    return () => host.remove();
  }, [host]);
  return <PortalHostContext.Provider value={host}>{children}</PortalHostContext.Provider>;
}
