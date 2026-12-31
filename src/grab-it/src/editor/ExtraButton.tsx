import type { MouseEvent, ReactNode } from "react";

interface ExtraButtonProps {
  label: string;
  title?: string;
  icon: ReactNode;
  onClick: (event: MouseEvent) => void;
  disabled?: boolean;
  pressed?: boolean;
  open?: boolean;
  on?: boolean;
}

export default function ExtraButton({ label, title = label, icon, onClick, disabled, pressed, open, on }: ExtraButtonProps) {
  return (
    <button
      type="button"
      className="icon-button"
      aria-label={label}
      title={title}
      aria-pressed={pressed}
      aria-haspopup={open === undefined ? undefined : "dialog"}
      aria-expanded={open}
      data-on={on ? "true" : undefined}
      disabled={disabled}
      onClick={onClick}
    >
      {icon}
      <span className="fold-label">{label}</span>
    </button>
  );
}
