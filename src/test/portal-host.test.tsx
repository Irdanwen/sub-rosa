import { fireEvent, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { describe, expect, it } from "vitest";
import { Dialog } from "../components/ui/Dialog";
import { HoverTip } from "../components/ui/HoverTip";
import { Popover } from "../components/ui/Popover";
import { PortalHost } from "../components/ui/PortalHost";

function Surfaces() {
  const anchor = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={anchor} type="button">
        anchor
      </button>
      <Popover anchorRef={anchor} open onClose={() => undefined} label="Menu" role="menu">
        <p>in the popover</p>
      </Popover>
      <Dialog open onClose={() => undefined} title="A dialog">
        <p>in the dialog</p>
      </Dialog>
    </>
  );
}

describe("where a portaled surface lands", () => {
  it("lands at the end of the body when nothing grounds a palette", () => {
    render(<Surfaces />);
    expect(screen.getByRole("dialog").parentElement?.parentElement).toBe(document.body);
    expect(screen.getByText("in the popover").closest(".popover")?.parentElement).toBe(
      document.body,
    );
  });

  it("lands in the host of a view that grounds its own palette, and the host goes with it", () => {
    const view = render(
      <PortalHost className="studio-scope">
        <Surfaces />
      </PortalHost>,
    );
    const host = document.querySelector('[data-portal-host="true"]');
    expect(host).toHaveClass("studio-scope");
    expect(host?.parentElement).toBe(document.body);
    expect(host?.contains(screen.getByRole("dialog"))).toBe(true);
    expect(host?.contains(screen.getByText("in the popover"))).toBe(true);
    view.unmount();
    expect(document.querySelector('[data-portal-host="true"]')).toBeNull();
  });

  it("gives a dialog open on the first render its focus, as it would have in the body", () => {
    render(
      <PortalHost className="studio-scope">
        <Dialog open onClose={() => undefined} title="A dialog">
          <p>in the dialog</p>
        </Dialog>
      </PortalHost>,
    );
    const dialog = screen.getByRole("dialog");
    expect(document.activeElement).not.toBe(document.body);
    expect(dialog.contains(document.activeElement)).toBe(true);
  });

  it("takes the tooltips along", () => {
    render(
      <PortalHost className="studio-scope">
        <HoverTip tip="A tip">
          <button type="button">hover me</button>
        </HoverTip>
      </PortalHost>,
    );
    fireEvent.focus(screen.getByRole("button", { name: "hover me" }));
    const tip = screen.getByRole("tooltip");
    expect(tip.parentElement).toBe(document.querySelector('[data-portal-host="true"]'));
  });
});
