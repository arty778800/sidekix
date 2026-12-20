import "./LivePreviewCard.css";
import { useMemo, useState } from "react";
import { Check, Copy, Download, Moon, Sun } from "lucide-react";
import { toast } from "@/components/liquid-glass/glass-toast";
import { copyText } from "../CodeBlock";
import type { LivePreviewPayload } from "../api";

/** Defense-in-depth SVG sanitizer on the client (mirrors Rust sanitize_svg). */
export function sanitizeSvgClient(raw: string): string {
  const trimmed = raw.trim();
  const start = trimmed.toLowerCase().indexOf("<svg");
  const end = trimmed.toLowerCase().lastIndexOf("</svg>");
  if (start === -1 || end === -1 || end <= start) return "";
  let svg = trimmed.slice(start, end + 6);
  svg = svg.replace(/<(script|foreignObject|iframe|object|embed)\b[^>]*>[\s\S]*?<\/\1>/gi, "");
  svg = svg.replace(/<(script|foreignObject|iframe|object|embed)\b[^>]*\/?>/gi, "");
  svg = svg.replace(/\son[a-z]+\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)/gi, "");
  svg = svg.replace(/javascript:/gi, "blocked:");
  svg = svg.replace(/data:text\/html/gi, "blocked:");
  // Ensure xmlns is present so data:image/svg+xml renders in WKWebView & Chromium.
  if (!/xmlns\s*=\s*["']http:\/\/www\.w3\.org\/2000\/svg["']/i.test(svg)) {
    svg = svg.replace(/<svg\b/i, '<svg xmlns="http://www.w3.org/2000/svg"');
  }
  return svg;
}

function toSvgDataUrl(svg: string, darkBg: boolean): string {
  const ink = darkBg ? "#f4f4f7" : "#18181b";
  const themed = svg.replace(/currentColor/gi, ink);
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(themed)}`;
}

function safeSlug(raw: string): string {
  const clean = raw
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48);
  return clean || "sidekix-preview";
}

interface LivePreviewCardProps {
  preview: LivePreviewPayload;
  onSaveFile?: (filename: string, content: string) => void;
}

export function LivePreviewCard({ preview, onSaveFile }: LivePreviewCardProps) {
  const [selectedIdx, setSelectedIdx] = useState(0);
  const [darkBg, setDarkBg] = useState(true);
  const [copied, setCopied] = useState(false);

  const sanitizedOptions = useMemo(() => {
    if (preview.kind !== "svg_options") return [];
    return (preview.options ?? []).map((opt) => ({
      ...opt,
      safeSvg: sanitizeSvgClient(opt.svg),
    }));
  }, [preview]);

  async function handleCopy(text: string, label: string) {
    const ok = await copyText(text);
    if (ok) {
      setCopied(true);
      toast(`Copied ${label}`);
      window.setTimeout(() => setCopied(false), 1500);
    } else {
      toast("Couldn't copy to the clipboard");
    }
  }

  if (preview.kind === "svg_options") {
    const active = sanitizedOptions[selectedIdx] ?? sanitizedOptions[0];
    if (!active) return null;
    const filename = `${safeSlug(preview.title)}-${safeSlug(active.label)}.svg`;

    return (
      <div className="live-preview-card" role="region" aria-label={preview.title}>
        <div className="lpc-header">
          <div className="lpc-titles">
            <span className="lpc-title">{preview.title}</span>
            {preview.subtitle && <span className="lpc-subtitle">{preview.subtitle}</span>}
          </div>
          <div className="lpc-controls">
            <button
              type="button"
              className="lpc-chip orb-plain"
              onClick={() => setDarkBg((v) => !v)}
              title={darkBg ? "Switch to light background" : "Switch to dark background"}
            >
              {darkBg ? <Sun size={12} /> : <Moon size={12} />}
              <span>{darkBg ? "Light" : "Dark"}</span>
            </button>
          </div>
        </div>

        <div className={`lpc-grid ${darkBg ? "is-dark" : "is-light"}`}>
          {sanitizedOptions.map((opt, idx) => {
            const isSelected = idx === selectedIdx;
            const src = opt.safeSvg ? toSvgDataUrl(opt.safeSvg, darkBg) : "";
            return (
              <button
                key={idx}
                type="button"
                className={`lpc-option orb-plain ${isSelected ? "is-selected" : ""}`}
                onClick={() => setSelectedIdx(idx)}
              >
                <div className="lpc-canvas">
                  {src ? (
                    <img src={src} alt={opt.label} className="lpc-svg-main" draggable={false} />
                  ) : (
                    <span className="lpc-empty">Invalid SVG</span>
                  )}
                  {isSelected && (
                    <span className="lpc-check" aria-hidden="true">
                      <Check size={10} />
                    </span>
                  )}
                </div>
                <span className="lpc-opt-label">{opt.label}</span>
                {opt.note && <span className="lpc-opt-note">{opt.note}</span>}
              </button>
            );
          })}
        </div>

        {active.safeSvg && (
          <div className={`lpc-sizes ${darkBg ? "is-dark" : "is-light"}`}>
            <span className="lpc-sizes-label">Sizes</span>
            <div className="lpc-sizes-strip">
              {[16, 24, 48].map((px) => (
                <div key={px} className="lpc-size-item">
                  <div className="lpc-size-box">
                    <img
                      src={toSvgDataUrl(active.safeSvg, darkBg)}
                      alt={`${active.label} at ${px}px`}
                      width={px}
                      height={px}
                      style={{ width: px, height: px, objectFit: "contain" }}
                      draggable={false}
                    />
                  </div>
                  <span className="lpc-size-px">{px}px</span>
                </div>
              ))}
            </div>
          </div>
        )}

        <div className="lpc-footer">
          <button
            type="button"
            className="lpc-action orb-plain"
            onClick={() => void handleCopy(active.safeSvg || active.svg, `${active.label} SVG`)}
          >
            {copied ? <Check size={13} /> : <Copy size={13} />}
            <span>{copied ? "Copied" : "Copy SVG"}</span>
          </button>
          {onSaveFile && (
            <button
              type="button"
              className="lpc-action lpc-action-primary orb-plain"
              onClick={() => onSaveFile(filename, active.safeSvg || active.svg)}
            >
              <Download size={13} />
              <span>Save .svg</span>
            </button>
          )}
        </div>
      </div>
    );
  }

  // text_draft mode
  const ext = preview.language && /^[a-z0-9]{1,8}$/i.test(preview.language) ? preview.language.toLowerCase() : "txt";
  const draftFilename = `${safeSlug(preview.title)}.${ext === "markdown" ? "md" : ext}`;

  return (
    <div className="live-preview-card" role="region" aria-label={preview.title}>
      <div className="lpc-header">
        <div className="lpc-titles">
          <span className="lpc-title">{preview.title}</span>
          {preview.subtitle && <span className="lpc-subtitle">{preview.subtitle}</span>}
        </div>
        {preview.language && <span className="lpc-badge">{preview.language}</span>}
      </div>
      <pre className="lpc-draft-body">{preview.text}</pre>
      <div className="lpc-footer">
        <button
          type="button"
          className="lpc-action orb-plain"
          onClick={() => void handleCopy(preview.text, "draft")}
        >
          {copied ? <Check size={13} /> : <Copy size={13} />}
          <span>{copied ? "Copied" : "Copy"}</span>
        </button>
        {onSaveFile && (
          <button
            type="button"
            className="lpc-action lpc-action-primary orb-plain"
            onClick={() => onSaveFile(draftFilename, preview.text)}
          >
            <Download size={13} />
            <span>Save</span>
          </button>
        )}
      </div>
    </div>
  );
}
