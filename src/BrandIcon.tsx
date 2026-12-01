import { useId } from "react";

export function BrandIcon() {
  const gradient = useId();
  return (
    <svg className="brand-icon" viewBox="0 0 1024 1024" width="30" height="30" aria-hidden="true">
      <defs>
        <linearGradient id={gradient} x1="18%" y1="15%" x2="82%" y2="85%">
          <stop offset="0%" stopColor="var(--accent-secondary)" />
          <stop offset="100%" stopColor="var(--accent-primary)" />
        </linearGradient>
      </defs>
      <rect x="18" y="18" width="988" height="988" rx="204"
        fill="var(--bg-base)" stroke="var(--border-subtle)" strokeWidth="16" />
      <g stroke={`url(#${gradient})`} strokeLinecap="round" strokeLinejoin="round">
        <polygon points="512,164 814,338 814,686 512,860 210,686 210,338"
          fill="var(--accent-soft)" strokeWidth="44" />
        <path d="M464 252 512 224 560 252"
          fill="none" strokeWidth="18" opacity=".7" />
        <path d="M475 745v-12a37 37 0 0 1 74 0v12m-101 0h128v68H448z"
          fill="none" stroke="var(--accent-primary)" strokeWidth="28" />
        <path d="M456 412H352C318 412 300 430 300 464V560C300 594 318 612 352 612H456V518H396M544 412 630 612 716 412"
          fill="none" stroke="currentColor" strokeWidth="52" />
      </g>
    </svg>
  );
}
