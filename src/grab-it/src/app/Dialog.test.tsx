import { useState } from "react";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import Dialog from "./Dialog";

function Page() {
  const [open, setOpen] = useState(false);
  const [asking, setAsking] = useState(false);
  const [deleted, setDeleted] = useState(false);
  const [sent, setSent] = useState(false);
  const [later, setLater] = useState(false);
  return (
    <div>
      <button type="button" onClick={() => setDeleted(true)}>
        {deleted ? "Gone" : "Delete permanently"}
      </button>
      <main>
        <button type="button" onClick={() => setOpen(true)}>
          Open
        </button>
        {open && (
          <Dialog title="Outer" onClose={() => setOpen(false)}>
            <button type="button">First</button>
            <button type="button" onClick={() => setAsking(true)}>
              Ask
            </button>
            <button type="button" disabled={sent} onClick={() => setSent(true)}>
              Send
            </button>
            <button type="button" onClick={() => setLater(true)}>
              Last
            </button>
            {asking && (
              <Dialog title="Inner" onClose={() => setAsking(false)}>
                <p>Sure?</p>
              </Dialog>
            )}
          </Dialog>
        )}
        {later && (
          <Dialog title="Later" onClose={() => setLater(false)}>
            <button type="button" onClick={() => setOpen(false)}>
              Close the other
            </button>
          </Dialog>
        )}
      </main>
    </div>
  );
}

const button = (name: string) => screen.getByText(name);
const reachable = (name: string) => button(name).closest("[inert]") === null;

describe("Dialog", () => {
  it("keeps Tab inside, puts what is behind out of reach, and gives the focus back", async () => {
    const user = userEvent.setup({ delay: null });
    render(<Page />);
    await user.click(button("Open"));
    expect(screen.getByRole("dialog", { name: "Outer" })).toHaveFocus();
    expect([reachable("Delete permanently"), reachable("Open"), reachable("First")]).toEqual([false, false, true]);
    await user.tab({ shift: true });
    expect(button("Last")).toHaveFocus();
    await user.tab();
    expect(button("First")).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(button("Open")).toHaveFocus();
    expect([reachable("Delete permanently"), reachable("Open")]).toEqual([true, true]);
  });

  it("does the same for a dialog opened from a dialog, one without controls too", async () => {
    const user = userEvent.setup({ delay: null });
    render(<Page />);
    await user.click(button("Open"));
    await user.click(button("Ask"));
    const inner = screen.getByRole("dialog", { name: "Inner" });
    expect([reachable("Delete permanently"), reachable("First"), reachable("Sure?")]).toEqual([false, false, true]);
    await user.tab();
    await user.tab({ shift: true });
    expect(inner).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(inner).not.toBeInTheDocument();
    expect(button("Ask")).toHaveFocus();
    expect([reachable("Delete permanently"), reachable("First")]).toEqual([false, true]);
  });

  it("goes on from a control that lost the focus by turning itself off", async () => {
    const user = userEvent.setup({ delay: null });
    render(<Page />);
    await user.click(button("Open"));
    await user.click(button("Send"));
    await user.tab();
    expect(button("Last")).toHaveFocus();
  });

  it("keeps the page out of reach when the dialog below closes first", async () => {
    const user = userEvent.setup({ delay: null });
    render(<Page />);
    await user.click(button("Open"));
    await user.click(button("Last"));
    expect([reachable("First"), reachable("Close the other")]).toEqual([false, true]);
    await user.click(button("Close the other"));
    expect(screen.queryByRole("dialog", { name: "Outer" })).not.toBeInTheDocument();
    expect([reachable("Delete permanently"), reachable("Close the other")]).toEqual([false, true]);
    await user.keyboard("{Escape}");
    expect(reachable("Delete permanently")).toBe(true);
  });
});
