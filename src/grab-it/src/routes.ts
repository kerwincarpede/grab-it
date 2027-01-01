export type Route =
  | "app"
  | "hub"
  | "settings"
  | "overlay"
  | "editor"
  | "recording"
  | "library"
  | "quick"
  | "pin"
  | "welcome"
  | "webcam"
  | "recordbar"
  | "recordframe"
  | "stepsbar"
  | "scrollbar"
  | "timerbar"
  | "guide"
  | "drawing"
  | "home";

const ROUTES: readonly Route[] = ["app", "hub", "settings", "overlay", "editor", "recording", "library", "quick", "pin", "welcome", "webcam", "recordbar", "recordframe", "stepsbar", "scrollbar", "timerbar", "guide", "drawing"];

export function routeHasFlag(hash: string, flag: string): boolean {
  const query = hash.split("?")[1] ?? "";
  return query.split("&").includes(flag);
}

export function routeFromHash(hash: string): Route {
  const path = hash.replace(/^#\/?/, "").split(/[?/]/)[0];
  return ROUTES.find((route) => route === path) ?? "home";
}
