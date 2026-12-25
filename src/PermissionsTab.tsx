// v0.8.24: Settings > Permissions. Workspace folder, always-allowed folders, the rules for
// reading, writing and replacing elsewhere, recent tool activity, and which tools Grok is offered.
// Every change is saved right away through the Rust commands and applies to the next tool call.
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as pickFolder } from "@tauri-apps/plugin-dialog";
import OrbSwitch from "@/components/orb/OrbSwitch";
import { errorText } from "./api";
import { TaskPermsSection } from "./TaskPerms";
import { LearnedAllowsSection } from "./LearnedAllows";
import { CollapsibleSection } from "./components/settings/SettingsPrimitives";

type ReadRule = "ask" | "allow" | "never";
type WriteRule = "ask" | "never";
type ReplaceRule = "ask" | "workspace_only";

interface ToolInfo {
  name: string;
  label: string;
  description: string;
  enabled: boolean;
}

interface Activity {
  at: number;
  action: string;
  tool: string;
  path: string;
  result: string;
  /** v0.9.6: how long it took. */
  duration_ms?: number;
}

function took(ms?: number): string {
  if (ms === undefined) return "";
  return ms < 1000 ? ms + " ms" : (ms / 1000).toFixed(1) + " s";
}

interface PermissionsView {
  workspace: string;
  defaultWorkspace: string;
  customWorkspace: boolean;
  allowedFolders: string[];
  readOutside: ReadRule;
  writeOutside: WriteRule;
  replace: ReplaceRule;
  showSteps: boolean;
  /** v0.9.7: press Allow on browser site-permission popups during window_act. */
  autoAllowSitePermissions: boolean;
  tools: ToolInfo[];
  activity: Activity[];
}

const ACTION: Record<string, string> = {
  read: "Read",
  write: "Write",
  overwrite: "Replace",
  list: "List",
  search: "Search",
  open_app: "Open app",
  open_url: "Open page",
  mcp: "Connector",
  look: "Look at window",
  window: "Use window",
  think: "Grok thinking",
};

const RESULT: Record<string, string> = {
  allowed: "Allowed",
  asked_allowed: "Asked → allowed",
  denied: "Denied",
  error: "Error",
  off: "Tool off",
  ok: "Done",
  timeout: "Timed out",
};

function when(at: number): string {
  const date = new Date(at);
  const today = new Date();
  const time = date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return date.toDateString() === today.toDateString() ? time : `${date.toLocaleDateString([], { month: "short", day: "numeric" })}, ${time}`;
}

async function chooseFolder(title: string): Promise<string | null> {
  const picked = await pickFolder({ directory: true, multiple: false, title });
  return typeof picked === "string" ? picked : null;
}

interface BrowserView {
  status: { state: string; error: string };
  approval: string;
  tools: { name: string; enabled: boolean; always: boolean; readOnly: boolean }[];
}

/** v0.8.29: which Playwright browser tools run freely and which ask (edit them in Settings > Connectors). */
function BrowserRules() {
  const [server, setServer] = useState<BrowserView | null | undefined>(undefined);
  useEffect(() => {
    let live = true;
    void invoke<{ servers: (BrowserView & { id: string })[] }>("connectors_get")
      .then((view) => live && setServer(view.servers.find((s) => s.id === "playwright") ?? null))
      .catch(() => live && setServer(null));
    return () => {
      live = false;
    };
  }, []);
  if (!server) return null;
  const on = server.tools.filter((t) => t.enabled);
  const free = on.filter((t) => server.approval === "always" || t.always || (server.approval === "read_only" && t.readOnly)).map((t) => t.name.replace("browser_", ""));
  const ask = on.filter((t) => !(server.approval === "always" || t.always || (server.approval === "read_only" && t.readOnly))).map((t) => t.name.replace("browser_", ""));
  return (
    <section className="set-card" aria-labelledby="perm-browser">
      <h3 id="perm-browser" className="perm-heading">Browser (Playwright connector)</h3>
      {server.tools.length === 0 ? (
        <p className="set-hint">{server.status.state === "error" ? server.status.error : "Connecting… its tools show here once it is up."}</p>
      ) : (
        <>
          <p className="set-hint">Runs without asking: {free.length ? free.join(", ") : "nothing"}.</p>
          <p className="set-hint">Shows an Allow / Deny card first: {ask.length ? ask.join(", ") : "nothing"}.</p>
        </>
      )}
      <p className="set-hint">Change these per tool in Settings &gt; Connectors.</p>
    </section>
  );
}

function MacSystemPermissionsSection({ onError }: { onError: (msg: string) => void }) {
  const [status, setStatus] = useState<{ supported: boolean; accessibility: boolean; screenRecording: boolean } | null>(null);

  async function refresh() {
    try {
      const s = await invoke<{ supported: boolean; accessibility: boolean; screenRecording: boolean }>("macos_permission_status");
      setStatus(s);
    } catch {
      setStatus(null);
    }
  }

  useEffect(() => {
    void refresh();
  }, []);

  if (!status?.supported) return null;

  const grant = (pane: "screen_recording" | "accessibility" | "microphone" | "app_management") => {
    void invoke("open_macos_permission_pane", { pane }).catch((err: unknown) => onError(errorText(err)));
  };

  return (
    <section className="set-card" aria-labelledby="perm-macos" data-setting-id="perm-macos">
      <div className="perm-heading-row">
        <h3 id="perm-macos" className="perm-heading">macOS System Permissions</h3>
        <button type="button" onClick={() => void refresh()}>Refresh</button>
      </div>
      <p className="set-hint">Open the exact macOS System Settings privacy pane to grant Sidekix access.</p>
      <div className="set-row">
        <div className="set-text">
          <span className="set-label">Screen &amp; System Audio Recording</span>
          <p className="set-hint">{status.screenRecording ? "Granted" : "Needed for window analysis & screen snips."} System Audio Recording is in this same pane.</p>
        </div>
        <button type="button" onClick={() => grant("screen_recording")}>
          {status.screenRecording ? "Open" : "Grant"}
        </button>
      </div>
      <div className="set-row">
        <div className="set-text">
          <span className="set-label">Accessibility (Device Control and Data Access on macOS 27)</span>
          <p className="set-hint">{status.accessibility ? "Granted" : "Needed for reading UI trees & window control."}</p>
        </div>
        <button type="button" onClick={() => grant("accessibility")}>
          {status.accessibility ? "Open" : "Grant"}
        </button>
      </div>
      <div className="set-row">
        <div className="set-text">
          <span className="set-label">Microphone</span>
          <p className="set-hint">Used for push-to-talk and voice chat.</p>
        </div>
        <button type="button" onClick={() => grant("microphone")}>Grant</button>
      </div>
      <div className="set-row">
        <div className="set-text">
          <span className="set-label">App Management</span>
          <p className="set-hint">Let Sidekix update or modify other apps. macOS can't report this one, so check it in System Settings.</p>
        </div>
        <button type="button" onClick={() => grant("app_management")}>Open Settings</button>
      </div>
    </section>
  );
}

export function PermissionsTab({ openDisclosures }: { openDisclosures?: Set<string> } = {}) {
  const [view, setView] = useState<PermissionsView | null>(null);
  const [error, setError] = useState("");

  async function call(command: string, args?: Record<string, unknown>) {
    try {
      setView(await invoke<PermissionsView>(command, args));
      setError("");
    } catch (err) {
      setError(errorText(err));
    }
  }

  useEffect(() => {
    void call("permissions_get");
  }, []);

  if (!view) return <div className="set-card">{error || "Loading…"}</div>;

  const rules = (
    patch: Partial<{ readOutside: ReadRule; writeOutside: WriteRule; replace: ReplaceRule; showSteps: boolean; autoAllowSitePermissions: boolean }>,
  ) =>
    call("permissions_set_rules", { patch });

  return (
    <div className="perm-tab">
      <MacSystemPermissionsSection onError={setError} />
      <section className="set-card" aria-labelledby="perm-ws" data-setting-id="perm-workspace">
        <h3 id="perm-ws" className="perm-heading">Workspace folder</h3>
        <p className="set-hint">Grok can read and create files here without asking. Relative paths Grok uses start here.</p>
        <div className="perm-folder-row">
          <code className="perm-folder" title={view.workspace}>{view.workspace}</code>
          <button type="button" onClick={() => void invoke("permissions_open_workspace").catch((err: unknown) => setError(errorText(err)))}>
            Open
          </button>
          <button
            type="button"
            onClick={() =>
              void chooseFolder("Choose Sidekix's workspace folder").then((folder) => {
                if (folder) void call("permissions_set_workspace", { folder });
              })
            }
          >
            Change
          </button>
          {view.customWorkspace && (
            <button type="button" onClick={() => void call("permissions_set_workspace", { folder: null })} title={view.defaultWorkspace}>
              Use default
            </button>
          )}
        </div>
      </section>

      <section className="set-card" aria-labelledby="perm-allowed">
        <div className="perm-heading-row">
          <h3 id="perm-allowed" className="perm-heading">Always-allowed folders</h3>
          <button
            type="button"
            onClick={() =>
              void chooseFolder("Always allow a folder").then((folder) => {
                if (folder) void call("permissions_add_folder", { folder });
              })
            }
          >
            Add folder
          </button>
        </div>
        <p className="set-hint">Grok can read, write and replace files in these folders without asking. Folders from "Always allow this folder" on a card appear here too.</p>
        {view.allowedFolders.length === 0 ? (
          <p className="set-hint perm-empty">No folders yet.</p>
        ) : (
          <ul className="perm-list">
            {view.allowedFolders.map((folder) => (
              <li key={folder} className="perm-folder-row">
                <code className="perm-folder" title={folder}>{folder}</code>
                <button type="button" onClick={() => void call("permissions_remove_folder", { folder })} aria-label={`Remove ${folder}`}>
                  Remove
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="set-card" aria-labelledby="perm-rules">
        <h3 id="perm-rules" className="perm-heading">Rules</h3>
        <div className="set-row">
          <div className="set-text">
            <label htmlFor="perm-read" className="set-label">Reading outside the allowed places</label>
            <p className="set-hint">Files you attached, the workspace and always-allowed folders are always free to read.</p>
          </div>
          <select id="perm-read" className="set-select" value={view.readOutside} onChange={(e) => void rules({ readOutside: e.target.value as ReadRule })}>
            <option value="ask">Ask first</option>
            <option value="allow">Always allow</option>
            <option value="never">Never</option>
          </select>
        </div>
        <div className="set-row">
          <div className="set-text">
            <label htmlFor="perm-write" className="set-label">Writing outside the workspace</label>
            <p className="set-hint">New files in the workspace or an always-allowed folder need no OK.</p>
          </div>
          <select id="perm-write" className="set-select" value={view.writeOutside} onChange={(e) => void rules({ writeOutside: e.target.value as WriteRule })}>
            <option value="ask">Ask first</option>
            <option value="never">Never</option>
          </select>
        </div>
        <div className="set-row">
          <div className="set-text">
            <label htmlFor="perm-replace" className="set-label">Replacing existing files</label>
            <p className="set-hint">"Allow inside workspace only" replaces freely in the workspace and always-allowed folders, and refuses elsewhere.</p>
          </div>
          <select id="perm-replace" className="set-select" value={view.replace} onChange={(e) => void rules({ replace: e.target.value as ReplaceRule })}>
            <option value="ask">Ask first</option>
            <option value="workspace_only">Allow inside workspace only</option>
          </select>
        </div>
        <div className="set-row set-toggle">
          <div className="set-text">
            <label htmlFor="perm-steps" className="set-label">Show tool steps in the chat</label>
            <p className="set-hint">Lines like "Reading hi.txt" in the progress checklist.</p>
          </div>
          <OrbSwitch
            id="perm-steps"
            checked={view.showSteps}
            onChange={(checked: boolean) => void rules({ showSteps: checked })}
            width={44}
            height={24}
            radius={12}
            trackColor="rgba(244, 241, 234, 0.16)"
            trackOnColor="#3ee0c8"
            thumbColor="#f4f1ea"
            thumbOnColor="#10231f"
          />
        </div>
      </section>

      <CollapsibleSection
        id="perm-overrides"
        title="Task overrides, learned site allows & recent activity"
        description="Inspect temporary task approvals, remembered site permissions, and recent audit entries."
        forceOpen={openDisclosures?.has("perm-overrides")}
      >
        <div data-setting-id="perm-overrides">
          <TaskPermsSection />
          <LearnedAllowsSection />
        </div>
        <section className="set-card" aria-labelledby="perm-activity">
        <div className="perm-heading-row">
          <h3 id="perm-activity" className="perm-heading">Recent activity</h3>
          <div className="perm-buttons-inline">
            <button type="button" onClick={() => void call("permissions_get")}>Refresh</button>
            {view.activity.length > 0 && (
              <button type="button" onClick={() => void call("permissions_clear_activity")}>Clear</button>
            )}
          </div>
        </div>
        {view.activity.length === 0 ? (
          <p className="set-hint perm-empty">Grok hasn't used any tools yet.</p>
        ) : (
          <ul className="perm-list perm-activity">
            {view.activity.map((entry, index) => (
              <li key={`${entry.at}-${index}`} className="perm-activity-row">
                <span className="perm-when">{when(entry.at)}</span>
                <span className="perm-action">{ACTION[entry.action] ?? entry.action}</span>
                <span className="perm-path" title={entry.path}>
                  {entry.path}
                  {entry.duration_ms !== undefined && <span className="perm-took"> · {took(entry.duration_ms)}</span>}
                </span>
                <span className={`perm-result is-${entry.result}`}>{RESULT[entry.result] ?? entry.result}</span>
              </li>
            ))}
          </ul>
        )}
      </section>

      </CollapsibleSection>

      <CollapsibleSection
        id="perm-tools"
        title="Tools & browser automation rules"
        description="Enable or disable individual Sidekix tools and browser site auto-allow behavior."
        badge={`${view.tools.filter((t) => t.enabled).length}/${view.tools.length}`}
        forceOpen={openDisclosures?.has("perm-tools")}
      >
        <div data-setting-id="perm-tools">
          <BrowserRules />
        </div>

      <section className="set-card" aria-labelledby="perm-site">
        <h3 id="perm-site" className="perm-heading">Browser site permissions</h3>
        <div className="set-row set-toggle">
          <div className="set-text">
            <label htmlFor="perm-auto-site" className="set-label">Auto-allow browser site permissions</label>
            <p className="set-hint">
              When on, Sidekix clicks Allow by itself on browser popups where a site asks for access such as audio, MIDI or
              notifications. It still pauses and asks you for Windows security (UAC), sign-in, download, installer and Sidekix
              prompts. Off: every site popup waits for you.
            </p>
          </div>
          <OrbSwitch
            id="perm-auto-site"
            checked={view.autoAllowSitePermissions}
            onChange={(checked: boolean) => void rules({ autoAllowSitePermissions: checked })}
            width={44}
            height={24}
            radius={12}
            trackColor="rgba(244, 241, 234, 0.16)"
            trackOnColor="#3ee0c8"
            thumbColor="#f4f1ea"
            thumbOnColor="#10231f"
          />
        </div>
      </section>

      <section className="set-card" aria-labelledby="perm-tools">
        <h3 id="perm-tools" className="perm-heading">Tools</h3>
        <p className="set-hint">Turn a tool off and Grok isn't offered it.</p>
        {view.tools.map((tool) => (
          <div key={tool.name} className="set-row set-toggle">
            <div className="set-text">
              <label htmlFor={`perm-tool-${tool.name}`} className="set-label">{tool.label}</label>
              <p className="set-hint">{tool.description} <code>{tool.name}</code></p>
            </div>
            <OrbSwitch
              id={`perm-tool-${tool.name}`}
              checked={tool.enabled}
              onChange={(checked: boolean) => void call("permissions_set_tool", { name: tool.name, enabled: checked })}
              width={44}
              height={24}
              radius={12}
              trackColor="rgba(244, 241, 234, 0.16)"
              trackOnColor="#3ee0c8"
              thumbColor="#f4f1ea"
              thumbOnColor="#10231f"
            />
          </div>
        ))}
      </section>

      </CollapsibleSection>

      {error && (
        <p className="error" role="alert">{error}</p>
      )}
      <p className="set-hint perm-footer">Sidekix has no delete tool: Grok can't delete files or folders.</p>
    </div>
  );
}
