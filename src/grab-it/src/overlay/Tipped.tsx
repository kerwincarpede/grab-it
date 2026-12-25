import { useId, type ReactElement } from "react";

export interface TipText {
  name: string;
  keyLabel?: string;
  global?: string;
  use: string;
}

export function Tipped({ tip, children }: { tip: TipText; children: (describedBy: string) => ReactElement }) {
  const id = useId();
  return (
    <span className="overlay-tip-anchor">
      {children(id)}
      <span id={id} role="tooltip" className="overlay-tip">
        <span className="overlay-tip-head">
          <strong>{tip.name}</strong>
          {tip.keyLabel && <kbd>{tip.keyLabel}</kbd>}
        </span>
        {tip.global && <span className="overlay-tip-global">{tip.global} from anywhere</span>}
        <span className="overlay-tip-use">{tip.use}</span>
      </span>
    </span>
  );
}
