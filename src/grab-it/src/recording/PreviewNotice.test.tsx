import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LoadingNotice, UnplayableNotice } from "./PreviewNotice";

afterEach(() => vi.restoreAllMocks());

describe("LoadingNotice", () => {
  it("gives the share once it is known", () => {
    const { rerender } = render(<LoadingNotice share={null} />);
    expect(screen.getByRole("status", { name: "Preview" })).toHaveTextContent(/^Loading recording…$/);
    rerender(<LoadingNotice share={0.429} />);
    expect(screen.getByRole("status", { name: "Preview" })).toHaveTextContent("Loading recording… 42%");
  });
});

describe("UnplayableNotice", () => {
  const notice = () => screen.getByRole("region", { name: "Preview" });

  it("gives the command that installs the player", () => {
    render(<UnplayableNotice install="sudo apt install gstreamer1.0-libav" />);
    expect(notice()).toHaveTextContent("sudo apt install gstreamer1.0-libav");
    expect(notice()).toHaveTextContent("You can still edit and export it.");
  });

  it("names the plugin on a Linux it does not know, and nothing elsewhere", () => {
    const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)");
    const { rerender } = render(<UnplayableNotice install={null} />);
    expect(notice()).toHaveTextContent("Install GStreamer’s libav and “bad” plugins");
    agent.mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)");
    rerender(<UnplayableNotice install={null} key="mac" />);
    expect(notice()).not.toHaveTextContent("Install");
  });
});
