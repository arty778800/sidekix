import { approxTokens, CHAIN_TOKEN_CAP, shortTitle, type ChainItem, type WebLinkStatus } from "./latch";

interface LatchStripProps {
  chain: ChainItem[];
  webLink?: WebLinkStatus | null;
  onRemove: (hwnd: number) => void;
  onAdd: () => void;
  onRefresh: () => void;
  onDetach: () => void;
  onRebind?: () => void;
  onLaunchChrome?: () => void;
}

export function LatchStrip({ chain, webLink, onRemove, onAdd, onRefresh, onDetach, onRebind, onLaunchChrome }: LatchStripProps) {
  const total = chain.reduce((sum, item) => sum + approxTokens(item), 0);
  const k = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));
  const hasChromeWindow = chain.some((item) => /chrome|chromium|brave|edge|arc/i.test(item.process || ""));
  return (
    <section className="latch-strip" aria-label="Windows this companion is stuck to">
      <header>
        <span className="latch-strip-title">
          <span className="latch-dot" aria-hidden="true" />
          Stuck to {chain.length} window{chain.length === 1 ? "" : "s"}
          {webLink?.linked && (
            <span
              className="latch-weblink-badge"
              title={`Web-linked via CDP on port ${webLink.port} (${webLink.url || webLink.title}) — parallel browser control active without moving your mouse`}
            >
              <span className="latch-weblink-dot" aria-hidden="true" />
              Web-linked
            </span>
          )}
        </span>
        <span className={`latch-strip-tokens${total > CHAIN_TOKEN_CAP ? " is-over" : ""}`} title="Rolling context: the oldest window is trimmed first">
          ~{k(Math.min(total, CHAIN_TOKEN_CAP))} / {k(CHAIN_TOKEN_CAP)} tokens
        </span>
      </header>
      <ol>
        {chain.map((item, index) => (
          <li key={item.hwnd} title={item.title}>
            <span className="latch-idx">{index + 1}</span>
            <span className="latch-name">{shortTitle(item.title)}</span>
            <span className="latch-state">
              {item.reading ? "reading…" : item.error ? "unreadable" : item.text ? `${k(approxTokens(item))} tok` : item.imageDataUrl ? "picture" : ""}
            </span>
            <button type="button" className="latch-x" aria-label={`Remove ${item.title}`} onClick={() => onRemove(item.hwnd)}>
              ×
            </button>
          </li>
        ))}
      </ol>
      <div className="latch-actions">
        <button type="button" onClick={onAdd}>+ Add window</button>
        <button type="button" onClick={onRefresh}>Refresh</button>
        {hasChromeWindow && !webLink?.linked && onRebind && (
          <button type="button" onClick={onRebind} title="Attach CDP Web-link to this Chrome window">
            Link Chrome
          </button>
        )}
        {hasChromeWindow && !webLink?.linked && onLaunchChrome && (
          <button type="button" onClick={onLaunchChrome} title="Launch a Sidekix Chrome window with DevTools enabled">
            Sidekix Chrome
          </button>
        )}
        <button type="button" onClick={onDetach}>Unstick</button>
      </div>
    </section>
  );
}
