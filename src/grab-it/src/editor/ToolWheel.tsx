import { useEffect, useRef, useState } from "react";
import { ToolIcon } from "./icons";
import { TOOLS, type Point, type Tool } from "./model";
import { ringPosition } from "./tools";

interface ToolWheelProps {
  at: Point;
  active: Tool;
  onPick: (tool: Tool) => void;
  onClose: (event: PointerEvent) => void;
}

export default function ToolWheel({ at, active, onPick, onClose }: ToolWheelProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [pointed, setPointed] = useState(active);
  const named = TOOLS.find(({ tool }) => tool === pointed);

  useEffect(() => {
    ref.current?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    const onPointerDown = (event: PointerEvent) => {
      if (event.target instanceof Node && !ref.current?.contains(event.target)) onClose(event);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [onClose]);

  return (
    <div ref={ref} className="tool-wheel" role="menu" aria-label="Tools" style={{ left: at.x, top: at.y }}>
      {TOOLS.map(({ tool, label, key }, i) => {
        const position = ringPosition(i, TOOLS.length);
        return (
          <button
            key={tool}
            type="button"
            role="menuitemradio"
            className="icon-button"
            aria-label={label}
            aria-checked={tool === active}
            title={`${label} (${key.toUpperCase()})`}
            style={{ transform: `translate(${position.x}px, ${position.y}px)` }}
            onMouseEnter={() => setPointed(tool)}
            onFocus={() => setPointed(tool)}
            onClick={() => onPick(tool)}
          >
            <ToolIcon tool={tool} />
          </button>
        );
      })}
      {named && (
        <div className="wheel-name" aria-hidden="true">
          {named.label}
          <kbd>{named.key.toUpperCase()}</kbd>
        </div>
      )}
    </div>
  );
}
