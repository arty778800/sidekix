//! v0.9.5.3: approval cards. A waiting Allow / Deny card auto-denies after 30 seconds, and when a
//! card appears the Sidekix window is brought to the front so the card can be reached.
//! The stack rules (collapse 2+ cards into one compact card, expand, Allow all / Deny all, drop
//! timed-out cards) are mirrored here as a small testable model of the React state in
//! src/approvalStack.ts.

use std::time::Duration;

/// How long a permission card waits for an answer before it is denied.
pub const APPROVAL_TIMEOUT: Duration = Duration::from_secs(30);

/// Two or more waiting cards collapse into one compact card (unless the user expanded them).
pub const COLLAPSE_AT: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackView {
    None,
    Single,
    Collapsed,
    Expanded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub key: u64,
    pub asked_at_ms: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Stack {
    pub cards: Vec<Card>,
    pub expanded: bool,
}

impl Stack {
    pub fn view(&self) -> StackView {
        match self.cards.len() {
            0 => StackView::None,
            n if n < COLLAPSE_AT => StackView::Single,
            _ if self.expanded => StackView::Expanded,
            _ => StackView::Collapsed,
        }
    }

    pub fn add(&mut self, card: Card) {
        self.cards.retain(|c| c.key != card.key);
        self.cards.push(card);
    }

    pub fn answer(&mut self, key: u64) {
        self.cards.retain(|c| c.key != key);
        if self.cards.len() < COLLAPSE_AT {
            self.expanded = false;
        }
    }

    /// "Allow all" / "Deny all": every waiting card is answered once.
    pub fn answer_all(&mut self) -> Vec<u64> {
        let keys = self.cards.iter().map(|c| c.key).collect();
        self.cards.clear();
        self.expanded = false;
        keys
    }

    pub fn toggle_expand(&mut self) {
        if self.cards.len() >= COLLAPSE_AT {
            self.expanded = !self.expanded;
        }
    }

    /// Drops cards whose 30 seconds ran out (the backend already denied them).
    pub fn expire(&mut self, now_ms: u64) -> Vec<u64> {
        let limit = APPROVAL_TIMEOUT.as_millis() as u64;
        let (gone, kept): (Vec<Card>, Vec<Card>) = self.cards.iter().cloned().partition(|c| now_ms.saturating_sub(c.asked_at_ms) >= limit);
        self.cards = kept;
        if self.cards.len() < COLLAPSE_AT {
            self.expanded = false;
        }
        gone.into_iter().map(|c| c.key).collect()
    }

    /// Seconds left on the card that runs out first.
    pub fn seconds_left(&self, now_ms: u64) -> u64 {
        let limit = APPROVAL_TIMEOUT.as_millis() as u64;
        self.cards
            .iter()
            .map(|c| limit.saturating_sub(now_ms.saturating_sub(c.asked_at_ms)).div_ceil(1000))
            .min()
            .unwrap_or(0)
    }
}

/// Wait for an answer, or deny when `limit` passes. Returns (decision, timed_out).
pub async fn wait_or_deny<T>(rx: tokio::sync::oneshot::Receiver<T>, limit: Duration, deny: T) -> (T, bool) {
    match tokio::time::timeout(limit, rx).await {
        Ok(Ok(decision)) => (decision, false),
        _ => (deny, true),
    }
}

/// Brings Sidekix's window to the front and above other windows when an approval card appears.
pub fn raise_for_approval(app: &tauri::AppHandle) {
    use tauri::Manager;
    let Some(window) = app.get_webview_window("main") else { return };
    let _ = crate::layout::pull_fully_on_screen(&window);
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_always_on_top(true);
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_SHOWWINDOW, SW_RESTORE,
        };
        let h = HWND(hwnd.0);
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(h);
        }
    }
    #[cfg(target_os = "macos")]
    {
        // Phase A3: surface approval prompts without stealing focus or jumping Spaces.
        // Clicking the prompt or composer still activates the window normally for typing.
        if let Ok(raw) = window.ns_window() {
            let ptr = raw as usize;
            let _ = window.run_on_main_thread(move || {
                crate::macos_win::configure_floating_overlay_window(ptr);
                crate::macos_win::order_front_without_activating(ptr);
            });
        }
        return;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window.set_focus();
    }
}

/// Restores `always_on_top(true)` on Sidekix windows that were temporarily lowered during
/// macOS `window_act` so the target window could rise cleanly in front of Sidekix's chat panel.
#[cfg(target_os = "macos")]
pub struct ControlLowerGuard {
    app: tauri::AppHandle,
    labels: Vec<String>,
}

#[cfg(target_os = "macos")]
impl Drop for ControlLowerGuard {
    fn drop(&mut self) {
        use tauri::Manager;
        for label in &self.labels {
            if let Some(win) = self.app.get_webview_window(label) {
                let _ = win.set_always_on_top(true);
            }
        }
    }
}

/// On macOS, Sidekix's floating chat/approval window and crew buddies sit at NSWindow level 5
/// (above normal app windows at level 0). When one overlaps the target window's physical frame,
/// temporarily drop its `always_on_top` flag before focusing the target so clicks and scrolls
/// land directly on the target window instead of being blocked by Sidekix's own window.
#[cfg(target_os = "macos")]
pub fn lower_overlapping_for_control(app: &tauri::AppHandle, target: (i32, i32, i32, i32)) -> ControlLowerGuard {
    use tauri::Manager;
    let (tl, tt, tr, tb) = target;
    let mut labels = Vec::new();
    for (label, win) in app.webview_windows() {
        if label == "meld" || label == "tip" {
            continue;
        }
        if !win.is_visible().unwrap_or(false) {
            continue;
        }
        let overlaps = match (win.outer_position(), win.outer_size()) {
            (Ok(pos), Ok(sz)) => {
                let wl = pos.x;
                let wt = pos.y;
                let wr = pos.x + sz.width as i32;
                let wb = pos.y + sz.height as i32;
                wl < tr && wr > tl && wt < tb && wb > tt
            }
            _ => label == "main",
        };
        if overlaps {
            let _ = win.set_always_on_top(false);
            labels.push(label);
        }
    }
    if !labels.is_empty() {
        std::thread::sleep(Duration::from_millis(30));
    }
    ControlLowerGuard { app: app.clone(), labels }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(key: u64, at: u64) -> Card {
        Card { key, asked_at_ms: at }
    }

    #[test]
    fn approval_timeout_is_thirty_seconds() {
        assert_eq!(APPROVAL_TIMEOUT, Duration::from_secs(30));
    }

    #[test]
    fn unanswered_card_is_denied_when_the_limit_passes() {
        let (_tx, rx) = tokio::sync::oneshot::channel::<&str>();
        let (decision, timed_out) = tauri::async_runtime::block_on(wait_or_deny(rx, Duration::from_millis(20), "deny"));
        assert_eq!(decision, "deny");
        assert!(timed_out);
    }

    #[test]
    fn answered_card_keeps_its_answer() {
        let (tx, rx) = tokio::sync::oneshot::channel::<&str>();
        tx.send("allow").unwrap();
        let (decision, timed_out) = tauri::async_runtime::block_on(wait_or_deny(rx, Duration::from_secs(5), "deny"));
        assert_eq!(decision, "allow");
        assert!(!timed_out);
    }

    #[test]
    fn dropped_sender_counts_as_denied() {
        let (tx, rx) = tokio::sync::oneshot::channel::<&str>();
        drop(tx);
        let (decision, timed_out) = tauri::async_runtime::block_on(wait_or_deny(rx, Duration::from_secs(5), "deny"));
        assert_eq!(decision, "deny");
        assert!(timed_out);
    }

    #[test]
    fn one_card_is_single_two_cards_collapse() {
        let mut s = Stack::default();
        assert_eq!(s.view(), StackView::None);
        s.add(card(1, 0));
        assert_eq!(s.view(), StackView::Single);
        s.add(card(2, 0));
        assert_eq!(s.view(), StackView::Collapsed);
        s.add(card(3, 0));
        assert_eq!(s.view(), StackView::Collapsed);
        // The same key twice is still one card.
        s.add(card(3, 0));
        assert_eq!(s.cards.len(), 3);
    }

    #[test]
    fn expand_and_collapse_toggle() {
        let mut s = Stack::default();
        s.add(card(1, 0));
        s.toggle_expand();
        assert_eq!(s.view(), StackView::Single, "a single card never expands a stack");
        s.add(card(2, 0));
        s.toggle_expand();
        assert_eq!(s.view(), StackView::Expanded);
        s.toggle_expand();
        assert_eq!(s.view(), StackView::Collapsed);
    }

    #[test]
    fn answering_one_of_two_returns_to_the_single_card() {
        let mut s = Stack::default();
        s.add(card(1, 0));
        s.add(card(2, 0));
        s.toggle_expand();
        s.answer(1);
        assert_eq!(s.view(), StackView::Single);
        assert!(!s.expanded);
    }

    #[test]
    fn allow_all_and_deny_all_answer_every_card_once() {
        let mut s = Stack::default();
        for k in 1..=3 {
            s.add(card(k, 0));
        }
        assert_eq!(s.answer_all(), vec![1, 2, 3]);
        assert_eq!(s.view(), StackView::None);
        assert!(s.answer_all().is_empty());
    }

    #[test]
    fn timed_out_cards_are_dropped_and_stack_auto_collapses() {
        let mut s = Stack::default();
        s.add(card(1, 0));
        s.add(card(2, 20_000));
        s.add(card(3, 25_000));
        s.toggle_expand();
        assert_eq!(s.seconds_left(10_000), 20);
        assert_eq!(s.expire(29_999), Vec::<u64>::new());
        assert_eq!(s.expire(30_000), vec![1]);
        assert_eq!(s.view(), StackView::Expanded);
        assert_eq!(s.expire(50_000), vec![2]);
        assert_eq!(s.view(), StackView::Single, "one left: back to the normal single card");
        assert_eq!(s.expire(55_000), vec![3]);
        assert_eq!(s.view(), StackView::None);
    }
}
