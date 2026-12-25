import "./countdown.css";

const RING = 59.7;

interface RingProps {
  left: number;
  total: number;
  tone: "record" | "capture";
}

export function CountdownRing({ left, total, tone }: RingProps) {
  const span = Math.max(total, 1);
  const offset = RING * (1 - Math.max(left - 1, 0) / span);
  return (
    <svg className="bar-ring" data-tone={tone} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <circle className="bar-ring-bg" cx="12" cy="12" r="9.5" />
      <circle className="bar-ring-fg" cx="12" cy="12" r="9.5" strokeDasharray={RING} strokeDashoffset={offset} />
    </svg>
  );
}

export function Rolling({ value, label }: { value: number; label: string }) {
  return (
    <span className="bar-roll" role="timer" aria-label={label}>
      <span key={value}>{value}</span>
    </span>
  );
}
