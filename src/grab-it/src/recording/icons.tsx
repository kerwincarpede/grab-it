import type { ReactNode } from "react";

function Icon({ size = 18, filled = false, children }: { size?: number; filled?: boolean; children: ReactNode }) {
  return (
    <svg
      className="icon"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill={filled ? "currentColor" : "none"}
      stroke={filled ? "none" : "currentColor"}
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  );
}

export const PlayIcon = () => (
  <Icon filled>
    <path d="M7 4.5v15l12.5-7.5z" />
  </Icon>
);

export const PauseIcon = () => (
  <Icon filled>
    <rect x="6" y="4.5" width="4" height="15" rx="1" />
    <rect x="14" y="4.5" width="4" height="15" rx="1" />
  </Icon>
);

export const AddClipIcon = () => (
  <Icon>
    <rect x="3" y="6" width="12" height="12" rx="2" />
    <path d="M19 9v6M16 12h6" />
  </Icon>
);

export const AddTrackIcon = () => (
  <Icon>
    <path d="M3 6h18M3 12h9M3 18h9M18 12v7M14.5 15.5h7" />
  </Icon>
);

export const SplitIcon = () => (
  <Icon>
    <path d="M12 3v18M4 8h5v8H4M20 8h-5v8h5" />
  </Icon>
);

export const GapIcon = () => (
  <Icon>
    <path d="M3 7h4v10H3M21 7h-4v10h4" />
    <path d="M10 12h4" strokeDasharray="2 2" />
  </Icon>
);

export const CutsIcon = () => (
  <Icon>
    <circle cx="6" cy="7" r="2.5" />
    <circle cx="6" cy="17" r="2.5" />
    <path d="M8.2 8.4 20 17M8.2 15.6 20 7" />
  </Icon>
);

export const CaptionsIcon = () => (
  <Icon>
    <rect x="3" y="5" width="18" height="14" rx="2.5" />
    <path d="M7 11h4M7 15h7M14 11h3" />
  </Icon>
);

export const LinkIcon = () => (
  <Icon>
    <path d="M10 14a4 4 0 0 0 5.7 0l3-3A4 4 0 0 0 13 5.3l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3A4 4 0 0 0 11 18.7l1-1" />
  </Icon>
);

export const UnlinkIcon = () => (
  <Icon>
    <path d="M15.5 14.2l3.2-3.2A4 4 0 0 0 13 5.3l-1.5 1.5M8.5 9.8l-3.2 3.2A4 4 0 0 0 11 18.7l1.5-1.5M4 4l16 16" />
  </Icon>
);

export const LockIcon = () => (
  <Icon size={14}>
    <rect x="5" y="11" width="14" height="9" rx="2" />
    <path d="M8 11V8a4 4 0 0 1 8 0v3" />
  </Icon>
);

export const UnlockIcon = () => (
  <Icon size={14}>
    <rect x="5" y="11" width="14" height="9" rx="2" />
    <path d="M8 11V7a4 4 0 0 1 7.5-2" />
  </Icon>
);
