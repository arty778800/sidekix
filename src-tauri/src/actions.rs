//! The one list of everything Sidekix can do (v0.8.20).
//!
//! `src/actions.json` is the single source of truth. The page imports it (src/abilities.ts) and this
//! file embeds the same text, so the id, label, default shortcut and where an action shows up can
//! never disagree between Rust and the page.
//!
//! Rust only runs the actions that need Rust (snip, analyze, push-to-talk, show/hide, the highlighted
//! text copy). Every other action is run by the page: a shortcut for it emits the `ability` event.

use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ActionDef {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub category: String,
    /// Default global shortcut. Empty or missing: none until the user sets one.
    pub hotkey: Option<String>,
    /// Present: can be a quick button in the chat panel; the value is whether it starts on.
    pub quick: Option<bool>,
    /// Present: can be an entry in the Explain / Summarize / Translate dropdown; the value is whether it starts on.
    pub menu: Option<bool>,
    /// The shortcut brings the chat panel up first.
    pub panel: bool,
    /// Rust handler name, when Rust runs it ("toggle", "talk", "snip", "analyze", "palette", "selection").
    pub native: Option<String>,
    /// Dropdown choice id that a highlighted-text shortcut applies straight away.
    pub pick: Option<String>,
    /// A setting or gesture row (circle, wake word...): shows what to do instead of a rebindable key.
    pub gesture: Option<String>,
    /// The Settings boolean a gesture row flips.
    pub setting: Option<String>,
    pub setting_default: Option<bool>,
    /// Hidden from the Actions & Shortcuts list (still in the command palette).
    pub listed: Option<bool>,
    pub note: Option<String>,
    /// One-word name for the dropdown.
    pub short: Option<String>,
    pub keywords: String,
    pub phrases: Vec<String>,
}

const RAW: &str = include_str!("../../src/actions.json");

pub fn all() -> &'static [ActionDef] {
    static LIST: OnceLock<Vec<ActionDef>> = OnceLock::new();
    LIST.get_or_init(|| serde_json::from_str(RAW).expect("src/actions.json is not valid"))
}

pub fn get(id: &str) -> Option<&'static ActionDef> {
    all().iter().find(|def| def.id == id)
}

/// A dropdown choice ("explain"...) that is known to the registry.
pub fn is_pick(id: &str) -> bool {
    all().iter().any(|def| def.pick.as_deref() == Some(id) && def.menu.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::*;
    use std::collections::HashSet;

    #[test]
    fn the_registry_parses_and_ids_are_unique() {
        let mut seen = HashSet::new();
        for def in all() {
            assert!(!def.id.is_empty() && !def.label.is_empty() && !def.icon.is_empty() && !def.category.is_empty(), "{def:?}");
            assert!(def.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "bad id {}", def.id);
            assert!(seen.insert(def.id.clone()), "duplicate id {}", def.id);
        }
        assert!(all().len() >= 30);
    }

    #[test]
    fn the_default_shortcuts_match_the_old_constants() {
        let want = [
            ("toggle", DEFAULT_TOGGLE),
            ("talk", DEFAULT_TALK),
            ("snip", DEFAULT_SNIP),
            ("analyze", DEFAULT_ANALYZE),
            ("selection", DEFAULT_SELECTION),
            ("palette", DEFAULT_PALETTE),
        ];
        for (id, chord) in want {
            assert_eq!(get(id).and_then(|d| d.hotkey.as_deref()), Some(chord), "{id}");
        }
        // No two actions share a default shortcut.
        let mut chords = HashSet::new();
        for def in all() {
            if let Some(chord) = def.hotkey.as_deref().filter(|c| !c.is_empty()) {
                assert!(chords.insert(chord.to_ascii_lowercase()), "default {chord} used twice");
            }
        }
    }

    #[test]
    fn native_handlers_and_picks_are_known() {
        for def in all() {
            if let Some(native) = def.native.as_deref() {
                assert!(
                    matches!(native, "toggle" | "talk" | "snip" | "analyze" | "palette" | "selection" | "spawn-sidekick" | "dismiss-sidekick"),
                    "{} has unknown native handler {native}",
                    def.id
                );
            }
            if def.pick.is_some() {
                assert_eq!(def.native.as_deref(), Some("selection"), "{}", def.id);
            }
            if def.setting.is_some() {
                assert!(def.gesture.is_some() && def.hotkey.is_none(), "{}", def.id);
            }
        }
        for id in ["explain", "summarize", "translate", "rewrite"] {
            assert!(is_pick(id), "{id}");
        }
        assert!(!is_pick("snip") && !is_pick("delete"));
    }

    #[test]
    fn the_sidekick_crew_actions_are_listed_and_unbound_by_default() {
        for (id, label, native) in [
            ("spawn-sidekick", "Spawn sidekick", "spawn-sidekick"),
            ("dismiss-sidekick", "Dismiss sidekick", "dismiss-sidekick"),
        ] {
            let def = get(id).unwrap_or_else(|| panic!("{id} missing"));
            assert_eq!(def.label, label);
            assert_eq!(def.native.as_deref(), Some(native));
            assert!(def.hotkey.is_none(), "{id} should start with no shortcut");
            assert_ne!(def.listed, Some(false), "{id} should show in Actions & Shortcuts");
            assert!(!def.panel, "{id} should not open the chat panel");
        }
    }

    #[test]
    fn the_registered_settings_exist() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        for def in all() {
            if let Some(setting) = def.setting.as_deref() {
                let value = json.get(setting).unwrap_or_else(|| panic!("{} has no setting {setting}", def.id));
                assert_eq!(value.as_bool(), def.setting_default, "{} default", def.id);
            }
        }
    }
}
