import React from "react";
import ReactDOM from "react-dom/client";
import "@fontsource-variable/instrument-sans";
import "@fontsource-variable/geist-mono";
import App from "./App";
import { undoTypingWithKeys } from "./app/textUndo";
import { isInstantOverlay, isWindowsOverlay } from "./overlay/api";
import { routeFromHash } from "./routes";

if (isInstantOverlay() || isWindowsOverlay()) {
  document.documentElement.classList.add("overlay-clear");
}
if (routeFromHash(window.location.hash) === "pin") document.documentElement.classList.add("pin-clear");
if (window.location.hash === "#/quick?clear=1") document.documentElement.classList.add("quick-clear");

undoTypingWithKeys(navigator.platform);

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
