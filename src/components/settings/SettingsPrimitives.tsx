import { useEffect, useState, type ReactNode } from "react";

export type SettingsIconName =
  | "companion"
  | "voice"
  | "ai"
  | "instant"
  | "shortcuts"
  | "permissions"
  | "connectors"
  | "system"
  | "search"
  | "chevron"
  | "close"
  | "check";

export function SettingsIcon({ name, size = 15 }: { name: SettingsIconName; size?: number }) {
  const common = {
    width: size,
    height: size,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.75,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    "aria-hidden": true as const,
  };
  switch (name) {
    case "companion":
      return (
        <svg {...common}>
          <circle cx="12" cy="12" r="8.5" />
          <circle cx="9.25" cy="10.75" r="1" fill="currentColor" stroke="none" />
          <circle cx="14.75" cy="10.75" r="1" fill="currentColor" stroke="none" />
          <path d="M9.25 14.5c.8.9 1.75 1.35 2.75 1.35s1.95-.45 2.75-1.35" />
        </svg>
      );
    case "voice":
      return (
        <svg {...common}>
          <rect x="9" y="3.5" width="6" height="10.5" rx="3" />
          <path d="M5.5 11.5a6.5 6.5 0 0 0 13 0" />
          <path d="M12 18v3" />
          <path d="M8.5 21h7" />
        </svg>
      );
    case "ai":
      return (
        <svg {...common}>
          <path d="M12 3.5 14.2 9.8 20.5 12l-6.3 2.2L12 20.5l-2.2-6.3L3.5 12l6.3-2.2Z" />
        </svg>
      );
    case "instant":
      return (
        <svg {...common}>
          <path d="M13 2.5 5.5 13h6l-1 8.5L18.5 11h-6Z" />
        </svg>
      );
    case "shortcuts":
      return (
        <svg {...common}>
          <rect x="3" y="6" width="18" height="12" rx="2.5" />
          <path d="M7 10h.01M10.5 10h.01M14 10h.01M17.5 10h.01M8 14h8" />
        </svg>
      );
    case "permissions":
      return (
        <svg {...common}>
          <path d="M12 3.5 5 6.5v5.3c0 4.3 2.9 7.8 7 8.7 4.1-.9 7-4.4 7-8.7V6.5Z" />
          <path d="m9.2 12.2 1.9 1.9 3.8-4" />
        </svg>
      );
    case "connectors":
      return (
        <svg {...common}>
          <path d="M9 7V4M15 7V4" />
          <path d="M7 7h10v4a5 5 0 0 1-10 0V7Z" />
          <path d="M12 16v4" />
        </svg>
      );
    case "system":
      return (
        <svg {...common}>
          <circle cx="12" cy="12" r="3" />
          <path d="M12 3.5v2M12 18.5v2M4.8 7.8l1.7 1M17.5 15.2l1.7 1M4.8 16.2l1.7-1M17.5 8.8l1.7-1" />
        </svg>
      );
    case "search":
      return (
        <svg {...common}>
          <circle cx="11" cy="11" r="6.5" />
          <path d="m16 16 4 4" />
        </svg>
      );
    case "chevron":
      return (
        <svg {...common}>
          <path d="m9 6 6 6-6 6" />
        </svg>
      );
    case "close":
      return (
        <svg {...common}>
          <path d="M6 6 18 18M18 6 6 18" />
        </svg>
      );
    case "check":
      return (
        <svg {...common}>
          <path d="m5 12.5 4.2 4.2L19 7" />
        </svg>
      );
  }
}

export function SettingsGroup({
  id,
  title,
  description,
  action,
  danger,
  children,
}: {
  id?: string;
  title?: ReactNode;
  description?: ReactNode;
  action?: ReactNode;
  danger?: boolean;
  children: ReactNode;
}) {
  return (
    <section
      className={`sx-group${danger ? " is-danger" : ""}`}
      data-setting-id={id}
    >
      {(title || description || action) && (
        <div className="sx-group-head">
          <div className="sx-group-titles">
            {title && <h3 className="sx-group-title">{title}</h3>}
            {description && <p className="sx-group-desc">{description}</p>}
          </div>
          {action && <div className="sx-group-action">{action}</div>}
        </div>
      )}
      <div className="sx-group-body">{children}</div>
    </section>
  );
}

export function CollapsibleSection({
  id,
  title,
  description,
  badge,
  defaultOpen = false,
  forceOpen = false,
  children,
}: {
  id: string;
  title: ReactNode;
  description?: ReactNode;
  badge?: ReactNode;
  defaultOpen?: boolean;
  forceOpen?: boolean;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(defaultOpen);
  useEffect(() => {
    if (forceOpen) setOpen(true);
  }, [forceOpen]);

  return (
    <section className={`sx-disclosure${open ? " is-open" : ""}`} data-disclosure-id={id}>
      <button
        type="button"
        className="sx-disclosure-trigger orb-plain"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      >
        <span className="sx-disclosure-chevron">
          <SettingsIcon name="chevron" size={14} />
        </span>
        <span className="sx-disclosure-text">
          <span className="sx-disclosure-title">{title}</span>
          {description && <span className="sx-disclosure-desc">{description}</span>}
        </span>
        {badge !== undefined && badge !== null && badge !== "" && (
          <span className="sx-disclosure-badge">{badge}</span>
        )}
      </button>
      {open && <div className="sx-disclosure-body">{children}</div>}
    </section>
  );
}
