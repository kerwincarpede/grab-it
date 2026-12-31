import { isComposing } from "../app/composing";
import { draftStyle, type DraftLook } from "./draftStyle";
import type { Point } from "./model";

interface TextDraftBoxProps extends DraftLook {
  value: string;
  at: Point;
  scale: number;
  onChange: (value: string) => void;
  onCommit: () => void;
  onCancel: () => void;
}

export default function TextDraftBox({ value, at, scale, onChange, onCommit, onCancel, ...look }: TextDraftBoxProps) {
  const oneLine = look.kind === "keycap";
  return (
    <textarea
      className="text-draft"
      aria-label="Text"
      title={oneLine ? undefined : "Enter finishes, Shift+Enter adds a line"}
      autoFocus
      rows={1}
      wrap="off"
      spellCheck={false}
      value={value}
      style={draftStyle({ ...look, value, at, scale })}
      onFocus={(event) => event.target.setSelectionRange(event.target.value.length, event.target.value.length)}
      onChange={(event) => onChange(oneLine ? event.target.value.replace(/\s*\n\s*/g, " ") : event.target.value)}
      onBlur={onCommit}
      onKeyDown={(event) => {
        if (isComposing(event.nativeEvent)) return;
        if (event.key === "Enter" && (oneLine || !event.shiftKey)) {
          event.preventDefault();
          onCommit();
        }
        if (event.key === "Escape") onCancel();
      }}
    />
  );
}
