import { useEffect, useRef } from "react";
import { isComposing } from "../app/composing";
import type { Shape } from "./model";
import { usePanelPlace } from "./panelPlace";

interface AiAnnotatePanelProps {
  prompt: string;
  onPrompt: (prompt: string) => void;
  busy: boolean;
  needsProvider: boolean;
  message: string | null;
  suggestions: Shape[] | null;
  onSuggest: () => void;
  onCancel: () => void;
  onApply: () => void;
  onDiscard: (id: string) => void;
  onDiscardAll: () => void;
  onOpenSettings: () => void;
}

function describe(shape: Shape): string {
  switch (shape.type) {
    case "rect":
      return "Box";
    case "arrow":
      return "Arrow";
    case "text":
      return `Label “${shape.text}”`;
    default:
      return "Shape";
  }
}

export default function AiAnnotatePanel(props: AiAnnotatePanelProps) {
  const { prompt, busy, needsProvider, message, suggestions } = props;
  const root = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  usePanelPlace(root);
  useEffect(() => field.current?.focus({ preventScroll: true }), []);
  const canSuggest = !busy && prompt.trim() !== "";
  return (
    <div ref={root} className="backdrop-panel ai-annotate-panel" role="dialog" aria-label="Annotate with AI">
      <label className="ai-annotate-field">
        <span>Describe the markup</span>
        <textarea
          ref={field}
          value={prompt}
          rows={3}
          aria-label="Describe the markup"
          placeholder="Box the provider controls, point an arrow at Test connection and label it"
          onChange={(event) => props.onPrompt(event.target.value)}
          onKeyDown={(event) => {
            if (event.key !== "Enter" || !(event.metaKey || event.ctrlKey)) return;
            event.preventDefault();
            event.stopPropagation();
            if (canSuggest && !isComposing(event.nativeEvent)) props.onSuggest();
          }}
        />
      </label>
      <div className="ai-annotate-actions">
        {busy ? (
          <button type="button" className="text-button" onClick={props.onCancel}>
            Cancel
          </button>
        ) : (
          <button type="button" className="text-button primary" disabled={!canSuggest} onClick={props.onSuggest}>
            Suggest
          </button>
        )}
        {busy && (
          <span className="ai-annotate-status" role="status">
            Asking your AI provider…
          </span>
        )}
      </div>
      {needsProvider && (
        <div className="ai-annotate-setup" role="status">
          <p>Choose an AI provider first. Your request and this capture stay here while you set it up.</p>
          <button type="button" className="text-button" onClick={props.onOpenSettings}>
            Open AI integration
          </button>
        </div>
      )}
      {message && !busy && (
        <p className="resize-note" role="status">
          {message}
        </p>
      )}
      {suggestions && suggestions.length > 0 && (
        <>
          <ul className="ai-annotate-list" aria-label="Suggestions">
            {suggestions.map((shape) => (
              <li key={shape.id}>
                <span>{describe(shape)}</span>
                <button type="button" className="icon-button" aria-label={`Discard ${describe(shape)}`} onClick={() => props.onDiscard(shape.id)}>
                  ×
                </button>
              </li>
            ))}
          </ul>
          <div className="ai-annotate-actions">
            <button type="button" className="text-button primary" onClick={props.onApply}>
              Apply {suggestions.length === 1 ? "suggestion" : `${suggestions.length} suggestions`}
            </button>
            <button type="button" className="text-button" onClick={props.onDiscardAll}>
              Discard
            </button>
          </div>
        </>
      )}
      <p className="resize-note">
        Sends the capture without your edits, the text Grab-it read in it with its positions, and your request to the provider
        chosen in Settings.
      </p>
    </div>
  );
}
