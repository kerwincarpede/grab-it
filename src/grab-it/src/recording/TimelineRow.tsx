import type { HTMLAttributes, ReactNode } from "react";

interface TimelineRowProps extends HTMLAttributes<HTMLDivElement> {
  head: ReactNode;
}

export default function TimelineRow({ head, className = "", children, ...rest }: TimelineRowProps) {
  return (
    <div {...rest} className={`timeline-row ${className}`.trim()}>
      <div className="timeline-head">{head}</div>
      <div className="timeline-lane">{children}</div>
    </div>
  );
}
