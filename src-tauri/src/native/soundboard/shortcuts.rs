use super::*;

fn key_code(s: &str) -> Option<u32> {
    if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(s.as_bytes()[0].to_ascii_uppercase() as u32);
    }
    let n = s.strip_prefix('F')?.parse::<u32>().ok()?;
    (1..=24).contains(&n).then_some(111 + n)
}

fn chord(event: &gpui::KeyDownEvent) -> Option<String> {
    let m = &event.keystroke.modifiers;
    if m.platform || m.function {
        return None;
    }
    let key = event.keystroke.key.to_ascii_uppercase();
    key_code(&key)?;
    let mut value = String::new();
    for (used, label) in [(m.control, "Ctrl+"), (m.shift, "Shift+"), (m.alt, "Alt+")] {
        if used {
            value.push_str(label);
        }
    }
    value.push_str(&key);
    Some(value)
}

impl Mixer {
    pub fn board_key(&mut self, e: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Cx) -> bool {
        if self.panel.is_some()
            || self.field.is_some()
            || self.menu.is_some()
            || self.editing.is_some()
        {
            return false;
        }
        let key = e.keystroke.key.as_str();
        if self.page == Page::Board {
            if let Some(edit) = &mut self.board_ui.editor {
                if edit.recording {
                    if key == "escape" {
                        edit.recording = false;
                        self.error.clear();
                    } else if let Some(shortcut) = chord(e) {
                        if self.s.bank.clips().iter().any(|c| {
                            c.id != edit.clip.id && c.settings.hotkey.as_ref() == Some(&shortcut)
                        }) {
                            self.error = "Another sound already uses that shortcut.".into();
                        } else if matches!(
                            shortcut.as_str(),
                            "Alt+F4" | "Ctrl+W" | "Ctrl+Q" | "F12"
                        ) {
                            self.error =
                                "That shortcut is reserved. Choose a different one.".into();
                        } else {
                            self.error.clear();
                            edit.clip.settings.hotkey = Some(shortcut);
                            edit.recording = false;
                        }
                    } else {
                        self.error =
                            "Use a letter, a number or an F key with optional Ctrl, Shift or Alt."
                                .into();
                    }
                    return true;
                }
                if key == "escape" {
                    self.close_pad(w, cx);
                    return true;
                }
                return false;
            }
            if self.board_ui.category.is_some() {
                match key {
                    "escape" => self.board_ui.category = None,
                    "enter" => self.save_category(cx),
                    _ => return false,
                }
                w.focus(&self.focus, cx);
                return true;
            }
            if self.board_ui.review.is_some() {
                if key == "escape" {
                    self.board_ui.review = None;
                    return true;
                }
                return false;
            }
            if self.board_ui.selecting && key == "escape" {
                self.board_ui.selected.clear();
                self.board_ui.selecting = false;
                return true;
            }
        }
        if e.is_held {
            return false;
        }
        let Some(shortcut) = chord(e) else {
            return false;
        };
        if let Some(clip) = self
            .s
            .bank
            .clips()
            .iter()
            .find(|c| c.settings.hotkey.as_ref() == Some(&shortcut))
        {
            self.pad(Some(clip.id));
            return true;
        }
        if self.page == Page::Board && shortcut.len() == 1 && !self.board_ui.selecting {
            if let Some(i) = shortcut
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
            {
                if let Some(clip) = self.s.bank.clips().get(i) {
                    self.pad(Some(clip.id));
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(windows)]
pub(super) use global::GlobalKeys;

#[cfg(windows)]
mod global {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc,
    };
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{
                RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
                MOD_NOREPEAT, MOD_SHIFT,
            },
            WindowsAndMessaging::{
                GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_HOTKEY, WM_QUIT,
            },
        },
    };

    // Register only complete, explicit chords. No hooks or keyboard polling.
    fn binding(chord: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
        let mut parts = chord.rsplit('+');
        let key = key_code(parts.next()?)?;
        let mut mods = MOD_NOREPEAT;
        for modifier in parts {
            mods |= match modifier {
                "Ctrl" => MOD_CONTROL,
                "Alt" => MOD_ALT,
                "Shift" => MOD_SHIFT,
                _ => return None,
            };
        }
        if key == 123
            || (key < 112 && !mods.contains(MOD_CONTROL) && !mods.contains(MOD_ALT))
            || matches!(chord, "Alt+F4" | "Ctrl+W" | "Ctrl+Q")
        {
            return None;
        }
        Some((mods, key))
    }

    pub(crate) struct GlobalKeys {
        thread: Arc<AtomicU32>,
        cancelled: Arc<AtomicBool>,
        bindings: Vec<(u32, String)>,
        // Delivers each hotkey as it arrives. Dropping it stops listening.
        _listener: gpui::Task<()>,
    }
    impl Drop for GlobalKeys {
        fn drop(&mut self) {
            self.cancelled.store(true, Ordering::SeqCst);
            let id = self.thread.load(Ordering::SeqCst);
            if id != 0 {
                // SAFETY: the worker publishes its own queue only after PeekMessageW.
                unsafe {
                    let _ = PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    fn bindings(bank: &Bank) -> impl Iterator<Item = (u32, &str)> {
        bank.clips()
            .iter()
            .filter_map(|c| Some((c.id, c.settings.hotkey.as_deref()?)))
    }
    impl GlobalKeys {
        fn start(bank: &Bank, cx: &mut Cx) -> Result<Self> {
            let bindings: Vec<_> = bindings(bank)
                .map(|(id, key)| (id, key.to_owned()))
                .collect();
            if bindings.is_empty() {
                return Err("Edit a pad and assign a shortcut first.".into());
            }
            let keys=bindings.iter().map(|(id,chord)|binding(chord).map(|(mods,vk)|(*id,mods,vk))
                .ok_or_else(||format!("{chord} needs Ctrl or Alt, or a free function key, for global use."))).collect::<Result<Vec<_>>>()?;
            let (tx, events) = async_channel::bounded(16);
            let thread = Arc::new(AtomicU32::new(0));
            let cancelled = Arc::new(AtomicBool::new(false));
            let worker_id = thread.clone();
            let stop = cancelled.clone();
            std::thread::Builder::new().name("HYPEWave sound shortcuts".into()).spawn(move||{
                // SAFETY: thread-owned queue, bounded registration ids, no foreign pointers.
                unsafe {
                    let mut msg=MSG::default();
                    let _=PeekMessageW(&mut msg,None,0,0,PM_NOREMOVE);
                    worker_id.store(GetCurrentThreadId(),Ordering::SeqCst);
                    let mut count=0;
                    for (i,(_,mods,vk)) in keys.iter().enumerate(){
                        if RegisterHotKey(None, i as i32+1, *mods, *vk).is_err() {
                            let _=tx.try_send(Err("Windows or another app already uses a shortcut. Global hotkeys are off.".into()));
                            break;
                        }
                        count+=1;
                    }
                    while count==keys.len() && !stop.load(Ordering::SeqCst) && GetMessageW(&mut msg,None,0,0).0>0 {
                        if msg.message==WM_HOTKEY {
                            if let Some((id,_,_))=keys.get(msg.wParam.0.wrapping_sub(1)) {
                                let _=tx.try_send(Ok(*id));
                            }
                        }
                    }
                    worker_id.store(0,Ordering::SeqCst);
                    for i in 0..count {let _=UnregisterHotKey(None,i as i32+1);}
                }
            }).map_err(|e|e.to_string())?;
            let listener = cx.spawn(async move |this, cx| {
                while let Ok(event) = events.recv().await {
                    if this
                        .update(cx, |v, cx| v.global_key(Some(event), cx))
                        .is_err()
                    {
                        return;
                    }
                }
                let _ = this.update(cx, |v, cx| v.global_key(None, cx));
            });
            Ok(Self {
                thread,
                cancelled,
                bindings,
                _listener: listener,
            })
        }
    }

    impl Mixer {
        pub(in crate::panels::soundboard) fn toggle_global_keys(&mut self, cx: &mut Cx) {
            if self.board_ui.global.take().is_some() || self.s.simulated {
                return;
            }
            match GlobalKeys::start(&self.s.bank, cx) {
                Ok(keys) => {
                    self.board_ui.global = Some(keys);
                    self.info =
                        "Global hotkeys are enabled until exit or a binding changes.".into();
                }
                Err(e) => self.error = e,
            }
        }
        /// Turn hotkeys off as soon as a binding changes. Returns whether they remain on.
        pub(in crate::panels::soundboard) fn check_global_keys(&mut self, cx: &mut Cx) -> bool {
            let Some(keys) = &self.board_ui.global else {
                return false;
            };
            if !bindings(&self.s.bank).eq(keys.bindings.iter().map(|(id, s)| (*id, s.as_str()))) {
                self.board_ui.global = None;
                self.info="Sound shortcuts changed. Turn global hotkeys on again to use the new bindings.".into();
                cx.notify();
                return false;
            }
            true
        }
        /// Handle one hotkey event, or the end of the shortcut service.
        fn global_key(&mut self, event: Option<Result<u32>>, cx: &mut Cx) {
            if !self.check_global_keys(cx) {
                return;
            }
            match event {
                Some(Ok(id)) => {
                    // Registered chords never double as typing, so an open
                    // dialog or a settings change must not silence them.
                    if !self.board_ui.editor.as_ref().is_some_and(|e| e.recording) {
                        self.pad(Some(id));
                    }
                }
                Some(Err(e)) => {
                    self.board_ui.global = None;
                    self.error = e;
                }
                None => {
                    self.board_ui.global = None;
                    self.error = "Global shortcut service stopped.".into();
                }
            }
            cx.notify();
        }
    }
    #[cfg(test)]
    #[test]
    fn global_keys_require_intentional_shortcuts() {
        assert!(binding("A").is_none());
        assert!(binding("Shift+5").is_none());
        assert!(binding("Ctrl+Alt+A").is_some());
        assert!(binding("F11").is_some());
        assert!(binding("F12").is_none());
        assert!(binding("Alt+F4").is_none());
    }
}
