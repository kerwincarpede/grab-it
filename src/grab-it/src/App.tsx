import "./App.css";
import "./forcedColours.css";
import { lazy, Suspense } from "react";
import { routeFromHash, type Route } from "./routes";
import RegionOverlay from "./overlay/RegionOverlay";
import SettingsWindow from "./settings/SettingsWindow";
import LibraryWindow from "./library/LibraryWindow";
import QuickAccess from "./quick/QuickAccess";
import PinWindow from "./pin/PinWindow";
import WelcomeWindow from "./welcome/WelcomeWindow";
import WebcamBubble from "./webcam/WebcamBubble";
import RecordBar from "./recordbar/RecordBar";
import RecordFrame from "./recordframe/RecordFrame";
import StepsBar from "./stepsbar/StepsBar";
import ScrollBar from "./scrollbar/ScrollBar";
import TimerBar from "./timerbar/TimerBar";
import AppWindow from "./app/AppWindow";
import Hub from "./hub/Hub";
import { viewFromHash } from "./app/api";
import { iconPlace } from "./settings/api";

const EditorWindow = lazy(() => import("./editor/EditorWindow"));
const RecordingEditor = lazy(() => import("./recording/RecordingEditor"));
const DrawingWindow = lazy(() => import("./drawing/DrawingWindow"));
const GuideWindow = lazy(() => import("./guide/GuideWindow"));

interface AppProps {
  route?: Route;
}

function App({ route = routeFromHash(window.location.hash) }: AppProps) {
  switch (route) {
    case "app":
      return <AppWindow initialView={viewFromHash(window.location.hash)} />;
    case "hub":
      return <Hub />;
    case "settings":
      return <SettingsWindow />;
    case "overlay":
      return <RegionOverlay />;
    case "editor":
      return (
        <Suspense fallback={null}>
          <EditorWindow />
        </Suspense>
      );
    case "recording":
      return (
        <Suspense fallback={null}>
          <RecordingEditor />
        </Suspense>
      );
    case "library":
      return <LibraryWindow />;
    case "quick":
      return <QuickAccess />;
    case "pin":
      return <PinWindow />;
    case "welcome":
      return <WelcomeWindow />;
    case "webcam":
      return <WebcamBubble />;
    case "recordbar":
      return <RecordBar />;
    case "recordframe":
      return <RecordFrame />;
    case "stepsbar":
      return <StepsBar />;
    case "scrollbar":
      return <ScrollBar />;
    case "timerbar":
      return <TimerBar />;
    case "guide":
      return (
        <Suspense fallback={null}>
          <GuideWindow />
        </Suspense>
      );
    case "drawing":
      return (
        <Suspense fallback={null}>
          <DrawingWindow />
        </Suspense>
      );
    default:
      return (
        <main className="window home">
          <h1>Grab-it</h1>
          <p className="hint">Grab-it runs in the {iconPlace()}. Click its icon to capture or open the Grab-it window.</p>
        </main>
      );
  }
}

export default App;
