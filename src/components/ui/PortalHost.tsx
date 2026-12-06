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
  // The children wait for the host to be in the document: a surface open on
  // the first render takes its focus in a layout effect, which runs before
  // this one, and an element in a detached host cannot take focus. The second
  // render is synchronous and lands before paint, so nothing flashes.
  const [host] = useState(() => {
    const element = document.createElement("div");
    element.dataset.portalHost = "true";
    return element;
  });
  const [attached, setAttached] = useState(false);
  host.className = className;
  useLayoutEffect(() => {
    document.body.appendChild(host);
    setAttached(true);
    return () => {
      host.remove();
      setAttached(false);
    };
  }, [host]);
  return (
    <PortalHostContext.Provider value={host}>
      {attached ? children : null}
    </PortalHostContext.Provider>
  );
}
