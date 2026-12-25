import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import Loupe from "./Loupe";

describe("Loupe", () => {
  it("shows the pixel it is given instead of the one under the cursor, when the caller maps it itself", () => {
    render(<Loupe image={null} pointer={{ x: 100, y: 50 }} scale={2} viewport={{ width: 1000, height: 800 }} pixel={{ x: 12, y: 34 }} />);
    expect(screen.getByTestId("overlay-position")).toHaveTextContent("12, 34");
  });
});
