// Sidekix's companions as shape data for the fur renderer. Each body is a signed-distance function
// built from the primitives in sdf.ts; ears and arms are separate fields so they can move.
// All designs here are original art owned by arty778800 (Tama since v0.8.31, Ditto and Droid since v0.8.35, Art since v0.9.0).
import { ellipsoid as E, smin, tilted } from "./sdf";
import type { Vec3 } from "./math";

/** How a companion is shaded: satin celestial spirit (Art), 56 fur shells (Tama), translucent gummy gel (Ditto), or a satin ceramic bot (Droid). */
export type MaterialStyle = "fur" | "gel" | "bot" | "spirit";

export interface CharacterDef {
  id: string;
  name: string;
  lo: Vec3;
  hi: Vec3;
  body(x: number, y: number, z: number): number;
  ears?: { f(x: number, y: number, z: number): number; k: number; pivot: Vec3; baseY: number };
  arms?: { at: Vec3; r: Vec3; k: number; pivot: Vec3 };
  eye: { dir: Vec3; rx: number; ry: number };
  nose?: { dir: Vec3; r: Vec3 };
  mouth: Vec3;
  cheek: Vec3;
  muzzle?: Vec3;
  whiskers?: Vec3;
  /** 0 none, 1 belly and muzzle, 2 stripes, 3 inner ears */
  patch: number;
  /** Default "fur". "gel", "bot" and "spirit" draw the bare surface once with their own shader, no fur shells. */
  style?: MaterialStyle;
  colors: { fur: string; tips: string; blush: string; eyes: string; nose?: string; patch?: string; whiskers?: string };
}

export const CHARACTERS: CharacterDef[] = [
  {
    id: "tama",
    name: "Tama",
    lo: [-1.2, -1.14, -1.06],
    hi: [1.2, 1.3, 1.1],
    body: (x, y, z) => {
      let r = E(x, y, z, 0.92, 1, 0.9);
      r = smin(r, E(x, y + 0.42, z, 0.88, 0.56, 0.82), 0.3);
      r = smin(r, E(x - 0.05 - 0.34 * (y - 1.02), y - 1.02, z, 0.1, 0.21, 0.1), 0.2);
      return smin(r, E(Math.abs(x) - 0.38, y + 0.86, z - 0.32, 0.25, 0.17, 0.3), 0.15);
    },
    ears: {
      f: (x, y, z) => {
        const [a, b] = tilted(x, y, 0.56, 0.8, 0.5);
        return E(a, b, z, 0.15, 0.24, 0.1);
      },
      k: 0.12,
      pivot: [0.52, 0.7, -0.02],
      baseY: 0.58,
    },
    arms: { at: [0.9, -0.28, 0.14], r: [0.15, 0.18, 0.14], k: 0.09, pivot: [0.78, -0.26, 0.1] },
    eye: { dir: [0.3, 0.13, 0.94], rx: 0.082, ry: 0.112 },
    mouth: [0, -0.17, 1],
    cheek: [0.54, -0.08, 0.84],
    muzzle: [0, -0.2, 1],
    patch: 1,
    colors: { fur: "#4f9dff", tips: "#d6e9ff", blush: "#ff8fa3", eyes: "#0b1020", patch: "#f4f9ff" },
  },
];

export const CHARACTER_IDS = CHARACTERS.map((c) => c.id);
export const characterDef = (id: string) => CHARACTERS.find((c) => c.id === id) ?? CHARACTERS[0];

/** Body, ears and arms as one field. */
export function fieldOf(def: CharacterDef) {
  const { ears, arms } = def;
  return (x: number, y: number, z: number) => {
    let d = def.body(x, y, z);
    if (ears) d = smin(d, ears.f(x, y, z), ears.k);
    if (arms) d = smin(d, E(Math.abs(x) - arms.at[0], y - arms.at[1], z - arms.at[2], arms.r[0], arms.r[1], arms.r[2]), arms.k);
    return d;
  };
}

export function armField(def: CharacterDef) {
  const a = def.arms;
  return (x: number, y: number, z: number) => (a ? E(Math.abs(x) - a.at[0], y - a.at[1], z - a.at[2], a.r[0], a.r[1], a.r[2]) : Infinity);
}
