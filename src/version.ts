// The app version shown in the companion's hover tip. The tip asks the running app for its
// version (the Rust app_version command, from the bundle's Cargo.toml / tauri.conf.json), so it
// always matches the installed build. The build-time value from package.json is only a fallback.
declare const __APP_VERSION__: string;

export function displayVersion(raw: string): string {
  return raw.replace(/\+(\d+)$/, ".$1");
}

export const APP_VERSION = typeof __APP_VERSION__ === "string" ? displayVersion(__APP_VERSION__) : "";
