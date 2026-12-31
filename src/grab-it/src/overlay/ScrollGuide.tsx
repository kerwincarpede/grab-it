import { commands } from "../app/bindings";
import { ChevronDownIcon } from "../app/icons";
import type { GuideSpot } from "./guidePlace";

export type ScrollStage = "choose" | "adjust";

interface ScrollGuideProps {
  stage: ScrollStage;
  byHand: boolean;
  onByHand: (byHand: boolean) => void;
  accessibility: boolean | null;
  open: boolean;
  onOpen: (open: boolean) => void;
  spot: GuideSpot;
  folded: boolean;
  onInUse: (inUse: boolean) => void;
  at: { left: number; top?: number; bottom?: number };
  onDocs: () => void;
}

export const SCROLL_DOCS_URL = "https://kerwincarpede.github.io/grab-it/capture/scrolling/";

const STEPS: Record<ScrollStage, string> = {
  choose: "Click a window or drag over the part that scrolls",
  adjust: "Trim the edges if you like, then press Enter",
};

const USES: Record<"auto" | "byHand", string> = {
  auto: "Hands-free. Best for most pages.",
  byHand: "For pages that load as you scroll, or apps Grab-it can't scroll.",
};

const WHAT_HAPPENS: Record<"auto" | "byHand", readonly string[]> = {
  auto: [
    "Starts from what's on screen now and scrolls down. Not at the top? Press Esc, scroll up, and start again.",
    "Hands off the mouse and trackpad. Moving them hands scrolling to you.",
    "Stops at the end and saves on its own.",
  ],
  byHand: [
    "Starts from what's on screen now.",
    "Scroll at a steady pace. If the bar says you went too fast, scroll back a little.",
    "Choose Finish on the bar at the top of the screen when you reach the end.",
  ],
};

const FIXED_PARTS = "Fixed headers and sidebars are fine. They appear once, at the top.";

export default function ScrollGuide({
  stage,
  byHand,
  onByHand,
  accessibility,
  open,
  onOpen,
  spot,
  folded,
  onInUse,
  at,
  onDocs,
}: ScrollGuideProps) {
  const blocked = accessibility === false;
  const manual = byHand || blocked;
  const who = manual ? "byHand" : "auto";
  return (
    <aside
      className="scroll-guide"
      aria-label="Scrolling capture"
      data-spot={spot}
      data-folded={folded ? "true" : "false"}
      onMouseEnter={() => onInUse(true)}
      onMouseLeave={() => onInUse(false)}
      onFocus={() => onInUse(true)}
      onBlur={() => onInUse(false)}
      style={at}
      onMouseDown={(event) => {
        event.stopPropagation();
        if ((event.target as HTMLElement).closest("button")) event.preventDefault();
      }}
    >
      <div className="scroll-guide-row">
        <p className="scroll-guide-step" role="status">
          {STEPS[stage]}
        </p>
        <span className="scroll-guide-esc">
          <kbd>Esc</kbd> Cancel
          <span className="scroll-guide-unfold">
            <ChevronDownIcon size={14} />
          </span>
        </span>
      </div>
      <div className="scroll-guide-rest">
        <div className="scroll-guide-row">
          <div className="scroll-guide-who" role="radiogroup" aria-labelledby="scroll-guide-who">
            <span id="scroll-guide-who" className="scroll-guide-label">
              Who scrolls?
            </span>
            <span className="scroll-guide-switch">
              <button
                type="button"
                role="radio"
                aria-checked={!manual}
                aria-describedby="scroll-guide-use"
                disabled={blocked}
                onClick={() => onByHand(false)}
              >
                Grab-it
              </button>
              <button
                type="button"
                role="radio"
                aria-checked={manual}
                aria-describedby="scroll-guide-use"
                onClick={() => onByHand(true)}
              >
                Me
              </button>
            </span>
          </div>
          <button
            type="button"
            className="scroll-guide-more"
            aria-expanded={open}
            aria-controls="scroll-guide-what"
            onClick={() => onOpen(!open)}
          >
            How it works
            <ChevronDownIcon size={14} />
          </button>
        </div>
        {blocked ? (
          <p className="scroll-guide-warning" role="alert">
            <span>Grab-it needs Accessibility permission to scroll for you.</span>
            <button type="button" onClick={() => void commands.accessibilityOpenSettings()}>
              Open Settings
            </button>
          </p>
        ) : (
          <p id="scroll-guide-use" className="scroll-guide-use">
            {USES[who]}
          </p>
        )}
        {open && (
          <div id="scroll-guide-what" className="scroll-guide-what">
            <ul className="scroll-guide-points">
              {[...WHAT_HAPPENS[who], FIXED_PARTS].map((point) => (
                <li key={point}>{point}</li>
              ))}
            </ul>
            <a
              className="scroll-guide-docs"
              href={SCROLL_DOCS_URL}
              onClick={(event) => {
                event.preventDefault();
                onDocs();
              }}
            >
              Read the guide
            </a>
          </div>
        )}
      </div>
    </aside>
  );
}
