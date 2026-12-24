// The bank of built-in companions. Each lives in src/assets/characters/<id>/ with a
// manifest.json and its files; adding a folder there adds a choice to Settings > Character.
// Only manifests that pass `validManifest` are offered.

export const STATE_NAMES = ["startup", "idle", "listening", "thinking", "talking", "walking", "sitting"] as const;
export type StateName = (typeof STATE_NAMES)[number];
export type CharacterType = "builtin" | "sprite" | "lottie" | "still" | "avatar" | "fluffy" | "visi" | "tension" | "winkfold" | "inok" | "cat";
export type Aura = "listening" | "thinking" | "talking" | "error" | "gold";
/** Still images move with cheap transforms set on a low-rate timer (never rAF). */
export type Motion = "none" | "bob" | "breathe" | "bounce" | "hop" | "talk";

export interface StateEntry {
  /** Overrides the character's type for this state (a sprite character can sit as a Lottie). */
  type?: CharacterType;
  file?: string;
  /** Sprite: frames across the row, and frames per second. Lottie: playback fps. */
  frames?: number;
  fps?: number;
  /** Sprite row; walking can use separate rows per direction. */
  row?: number;
  rowLeft?: number;
  rowRight?: number;
  /** Lottie: [first, last] frame to play. */
  segment?: [number, number];
  loop?: boolean;
  /** Draw a soft glow behind the character in this state. */
  aura?: Aura;
  /** Lottie: drawn size in CSS px, and where the feet are (0..1 from the top). */
  size?: number;
  footY?: number;
  /** Still: continuous motion in this state, a one-shot move on entering it, and a brighter look. */
  motion?: Motion;
  enter?: "bump";
  bright?: boolean;
  /** Still: aura breathes with the motion instead of the fixed CSS pulse. */
  auraBreathes?: boolean;
  /** Avatar: the Avatar Lab state this Sidekix state plays (default: the shared mapping in AvatarFigure). */
  avatarState?: string;
}

export interface Manifest {
  id: string;
  name: string;
  type: CharacterType;
  description?: string;
  credits?: string;
  /** Sprite cell size in px, drawing scale, and the feet's y inside a cell. */
  cell?: number;
  scale?: number;
  footY?: number;
  /** Still: drawn height in CSS px; pixel art is drawn crisp. */
  height?: number;
  pixelated?: boolean;
  /** Still: a small pop when a reply finishes (thinking or talking back to idle). */
  onFinish?: "coin";
  /** Lottie: let lottie-web play the file itself at its own frame rate (no stepped playback). */
  nativePlayback?: boolean;
  /** Lottie: the composition size and the box the art actually occupies inside it (composition px). */
  comp?: [number, number];
  artBox?: { x: number; y: number; w: number; h: number };
  /** Lottie: drawn width of the art box in CSS px. The container is scaled, never the data. */
  artWidth?: number;
  /** Flies across the screen while Sidekix is busy, and hovers in place when idle. */
  flyer?: boolean;
  /** Avatar: the `<name>.avatar.json` file in this folder, the drawn square in CSS px (footY is then
   *  the body's bottom edge as a 0..1 fraction of that square). */
  avatar?: string;
  avatarSize?: number;
  /** Fluffy friends (Sidekix's fur renderer, src/characters/fur): the character id in the renderer, the canvas square in CSS px, and
   *  footY = where the body's bottom edge sits in that square (0..1 from the top, measured per character). */
  fluffy?: string;
  fluffySize?: number;
  /** Visi (visi-react by Josh Kim, MIT): the canvas square in CSS px; footY is where the body's soft lower
   *  edge sits in it (0..1 from the top). The look (one of visi's seven figures) is a setting. */
  visiSize?: number;
  /** Tension (the live mesh from Hunter Tyler's Motion Lab): the canvas square in CSS px; footY is where the
   *  flat sheet's bottom edge sits in it (0..1 from the top). */
  tensionSize?: number;
  /** Winkfold (@winkfold/avatars, MIT): avatar id (e.g. "blocks/curious-tilt"), frame shape, and square size in CSS px. */
  winkfold?: string;
  winkfoldShape?: "auto" | "circle" | "squircle" | "square";
  winkfoldSize?: number;
  /** Inok 3D gummy/frosted-glass bots: variant ("blue" | "coral" | "purple") and canvas square in CSS px. */
  inokVariant?: "blue" | "coral" | "purple";
  inokSize?: number;
  /** Original procedural 2D spring-rigged cat companion: variant ("obsidian" | "tabby") and canvas square in CSS px. */
  catVariant?: "obsidian" | "tabby";
  catSize?: number;
  states: Partial<Record<StateName, StateEntry>>;
}

export interface Character extends Manifest {
  /** URL of a file in this character's folder. */
  url: (file: string) => string | undefined;
  /** Avatar: the parsed character file. */
  avatarData?: unknown;
}

export function validManifest(value: unknown): value is Manifest {
  if (!value || typeof value !== "object") return false;
  const m = value as Partial<Manifest>;
  if (typeof m.id !== "string" || !/^[a-z0-9-]+$/.test(m.id)) return false;
  if (typeof m.name !== "string" || !m.name.trim()) return false;
  if (m.type !== "builtin" && m.type !== "sprite" && m.type !== "lottie" && m.type !== "still" && m.type !== "avatar" && m.type !== "fluffy" && m.type !== "visi" && m.type !== "tension" && m.type !== "winkfold" && m.type !== "inok" && m.type !== "cat") return false;
  if (m.type === "winkfold" && (typeof m.winkfold !== "string" || !m.winkfold)) return false;
  if (m.type === "inok" && m.inokVariant !== "blue" && m.inokVariant !== "coral" && m.inokVariant !== "purple") return false;
  if (m.type === "cat" && m.catVariant !== "obsidian" && m.catVariant !== "tabby") return false;
  if (m.type === "fluffy" && (typeof m.fluffy !== "string" || !m.fluffy)) return false;
  if (m.type === "avatar" && (typeof m.avatar !== "string" || !m.avatar.endsWith(".avatar.json"))) return false;
  if (!m.states || typeof m.states !== "object" || !m.states.idle) return false;
  for (const [name, entry] of Object.entries(m.states)) {
    if (!(STATE_NAMES as readonly string[]).includes(name) || !entry || typeof entry !== "object") return false;
    const type = entry.type ?? m.type;
    if (type !== "builtin" && type !== "avatar" && type !== "fluffy" && type !== "visi" && type !== "tension" && type !== "winkfold" && type !== "inok" && type !== "cat" && typeof entry.file !== "string") return false;
    if (type === "sprite" && (!m.cell || !entry.frames || entry.frames < 1)) return false;
  }
  return true;
}

const manifests = import.meta.glob("../assets/characters/*/manifest.json", { eager: true, import: "default" }) as Record<
  string,
  unknown
>;
const avatarFiles = import.meta.glob("../assets/characters/*/*.avatar.json", { eager: true, import: "default" }) as Record<
  string,
  unknown
>;
const assetUrls = import.meta.glob("../assets/characters/*/*.{png,webp,gif,json}", {
  eager: true,
  query: "?url",
  import: "default",
}) as Record<string, string>;

function folderOf(path: string) {
  return path.split("/").slice(-2, -1)[0] ?? "";
}

/** v0.9.0: the companion picker order. Anything else follows by name. */
const PICKER_ORDER = [
  "grok-bot",
  "grok-green",
  "grok-orange",
  "grok-white",
  "grok-pink",
  "grok-blue",
  "grok-purple",
  "tama",
  "visi",
  "tension",
  "inok-blue",
  "inok-coral",
  "inok-purple",
  "cat-obsidian",
  "cat-tabby",
  "wink-beats",
  "wink-crown",
  "wink-cat",
];

export const CHARACTERS: Character[] = Object.entries(manifests)
  .filter(([, manifest]) => validManifest(manifest))
  .map(([path, manifest]) => {
    const folder = folderOf(path);
    const m = manifest as Manifest;
    return {
      ...m,
      url: (file: string) => assetUrls[`../assets/characters/${folder}/${file}`],
      avatarData: m.avatar ? avatarFiles[`../assets/characters/${folder}/${m.avatar}`] : undefined,
    };
  })
  .sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name));

/** Picker order: Grok Bot, Tama, Visi, Tension, then the rest by name. (Art, Ditto, Droid, Tilt and Giddy were removed.) */
function rank(c: Manifest) {
  const at = PICKER_ORDER.indexOf(c.id);
  return at >= 0 ? at : 100;
}

/** Grok Bot, the default companion (Art was the default until it was removed). Saved companions that no longer exist fall back to it. */
export const DEFAULT_CHARACTER = "grok-bot";

export function characterById(id: string | undefined): Character {
  return CHARACTERS.find((c) => c.id === id) ?? CHARACTERS.find((c) => c.id === DEFAULT_CHARACTER) ?? CHARACTERS[0];
}

/** The state entry to draw, falling back to idle. */
export function entryFor(character: Character, state: StateName): StateEntry {
  return character.states[state] ?? character.states.idle ?? {};
}
