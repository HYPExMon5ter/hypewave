//! Windows VST2 native editor for one live stereo processor per worker.
use super::{Effect, Overrides, Result};
use crate::plugins::{decode, editor, encode, EditorState, FRAMES, MAX_STATE, WIRE};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    cell::Cell,
    ffi::c_void,
    io::{Read, Write},
    ptr::null_mut,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

thread_local! {static CLOSE:Cell<bool>=const{Cell::new(false)};}
static RESIZE: AtomicU64 = AtomicU64::new(0);
const CLASS: PCWSTR = w!("HYPEWaveVST2Window");

pub(super) fn request_resize(w: i32, h: isize) -> isize {
    if (32..=8192).contains(&w) && (16..=8192).contains(&h) {
        RESIZE.store(((w as u64) << 32) | h as u64, Ordering::Release);
        1
    } else {
        0
    }
}

unsafe extern "system" fn messages(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_CLOSE {
        // The child must detach from a still valid parent HWND.
        CLOSE.set(true);
        LRESULT(0)
    } else {
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

#[repr(C)]
struct ViewBounds {
    top: i16,
    left: i16,
    bottom: i16,
    right: i16,
}

struct Window<'a> {
    hwnd: HWND,
    plugin: &'a Effect,
    attached: bool,
}

fn style() -> WINDOW_STYLE {
    WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN
}

impl<'a> Window<'a> {
    fn open(plugin: &'a Effect) -> Result<Self> {
        CLOSE.set(false);
        RESIZE.store(0, Ordering::Relaxed);
        let title: Vec<u16> = format!("{} · HYPEWave\0", plugin.title)
            .encode_utf16()
            .collect();
        // SAFETY: The worker's original thread creates and services this
        // window, keeping its class and title valid through creation.
        let hwnd = unsafe {
            let hinstance = HINSTANCE(GetModuleHandleW(None).map_err(|e| e.to_string())?.0);
            let class = WNDCLASSW {
                hInstance: hinstance,
                lpfnWndProc: Some(messages),
                lpszClassName: CLASS,
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(|e| e.to_string())?,
                ..Default::default()
            };
            // Subsequent opens reuse the registered class in this worker.
            RegisterClassW(&class);
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                PCWSTR(title.as_ptr()),
                style(),
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                640,
                480,
                None,
                None,
                Some(hinstance),
                None,
            )
            .map_err(|e| e.to_string())?
        };
        let mut view = Self {
            hwnd,
            plugin,
            attached: false,
        };
        // SAFETY: The dispatcher owns its editor and receives the native
        // parent HWND on the same thread that loaded the plugin.
        let opened = unsafe { (plugin.dispatch)(plugin.instance.as_ptr(), 14, 0, 0, hwnd.0, 0.) };
        view.attached = true;
        let mut bounds: *const ViewBounds = std::ptr::null();
        unsafe {
            (plugin.dispatch)(
                plugin.instance.as_ptr(),
                13,
                0,
                0,
                (&mut bounds as *mut *const ViewBounds).cast(),
                0.,
            );
            if let Some(rect) = bounds.as_ref() {
                request_resize(
                    i32::from(rect.right) - i32::from(rect.left),
                    isize::from(rect.bottom) - isize::from(rect.top),
                );
            }
            if opened == 0 && GetWindow(hwnd, GW_CHILD).is_err() {
                return Err("VST2 editor did not attach. Use Parameters.".into());
            }
            view.resize()?;
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        Ok(view)
    }

    fn resize(&self) -> Result<()> {
        let size = RESIZE.swap(0, Ordering::AcqRel);
        if size == 0 {
            return Ok(());
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: (size >> 32) as i32,
            bottom: size as u32 as i32,
        };
        unsafe {
            AdjustWindowRectEx(&mut rect, style(), false, WINDOW_EX_STYLE::default())
                .map_err(|e| e.to_string())?;
            SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
            )
            .map_err(|e| e.to_string())
        }
    }

    fn pump(&self) -> Result<bool> {
        let mut msg = MSG::default();
        // SAFETY: Dispatch only messages dequeued by this window thread.
        unsafe {
            for _ in 0..128 {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
                if msg.message == WM_QUIT {
                    return Ok(false);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if CLOSE.get() {
                    return Ok(false);
                }
            }
            if CLOSE.get() || !IsWindow(Some(self.hwnd)).as_bool() {
                return Ok(false);
            }
            (self.plugin.dispatch)(self.plugin.instance.as_ptr(), 19, 0, 0, null_mut(), 0.);
        }
        self.resize()?;
        Ok(true)
    }
}
impl Drop for Window<'_> {
    fn drop(&mut self) {
        // SAFETY: Detach before destroying the owned top-level window.
        unsafe {
            if self.attached {
                (self.plugin.dispatch)(self.plugin.instance.as_ptr(), 15, 0, 0, null_mut(), 0.);
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn values(effect: &Effect) -> Vec<f32> {
    unsafe {
        let api = effect.instance.as_ref();
        let Some(get) = api.get else { return vec![] };
        (0..api.controls.min(1024))
            .map(|i| get(effect.instance.as_ptr(), i))
            .collect()
    }
}

fn capture(effect: &Effect, before: &[f32], overrides: &Overrides) -> Result<EditorState> {
    let (flags, id) = unsafe {
        let api = effect.instance.as_ref();
        (api.flags, api.identity[0])
    };
    if flags & 32 != 0 {
        let mut bytes: *mut u8 = null_mut();
        // SAFETY: An effect advertising chunks owns the returned memory
        // until the next dispatcher call. Bound and copy the program now.
        let len = unsafe {
            (effect.dispatch)(
                effect.instance.as_ptr(),
                23,
                1,
                0,
                (&mut bytes as *mut *mut u8).cast::<c_void>(),
                0.,
            )
        };
        if !bytes.is_null() && (1..=(MAX_STATE - 8) as isize).contains(&len) {
            let mut state = Vec::with_capacity(len as usize + 8);
            state.extend_from_slice(b"HWV2");
            state.extend_from_slice(&id.to_le_bytes());
            state.extend_from_slice(unsafe { std::slice::from_raw_parts(bytes, len as usize) });
            return Ok(EditorState {
                state: Some(STANDARD.encode(state)),
                parameters: Overrides::new(),
            });
        }
    }
    let mut parameters = overrides.clone();
    let after = values(effect);
    if after.is_empty() || before.len() != after.len() {
        return Err("This VST2 editor did not expose saveable settings.".into());
    }
    for (i, (&old, new)) in before.iter().zip(after).enumerate() {
        if old != new && (0.0..=1.0).contains(&new) {
            parameters.insert(i as u32, f64::from(new));
        }
    }
    if parameters.len() > 128 {
        return Err("Too many VST2 changes for a parameter-only preset.".into());
    }
    Ok(EditorState {
        state: None,
        parameters,
    })
}

pub(super) fn session(
    effect: &Effect,
    input: &mut (impl Read + Send),
    output: &mut (impl Write + Send),
    overrides: &Overrides,
) -> Result<EditorState> {
    if unsafe { effect.instance.as_ref().flags } & 1 == 0 {
        return Err("This VST2 plugin has no editor. Use Parameters.".into());
    }
    let before = values(effect);
    let mut lane = effect.audio_lane()?;
    let stop = AtomicBool::new(false);
    let beat = AtomicBool::new(false);
    thread::scope(|scope| {
        let audio = scope.spawn(|| -> Result<()> {
            let _realtime = crate::realtime::Realtime::enter();
            let mut wire = [0u8; WIRE];
            let mut samples = [[0.; 2]; FRAMES];
            let mut channels = [[0.; FRAMES]; 6];
            while !stop.load(Ordering::Acquire) {
                input.read_exact(&mut wire).map_err(|e| e.to_string())?;
                decode(&wire, &mut samples).map_err(|e| e.to_string())?;
                lane.render(&mut channels, &mut samples);
                encode(&samples, &mut wire);
                if beat.swap(false, Ordering::AcqRel) {
                    wire[..4].copy_from_slice(editor::ALIVE);
                }
                editor::respond(output, &mut wire, None).map_err(|e| e.to_string())?;
            }
            Ok(())
        });
        let result = (|| -> Result<()> {
            let window = Window::open(effect)?;
            let mut last = Instant::now();
            while !audio.is_finished() && window.pump()? {
                if last.elapsed() >= Duration::from_secs(2) {
                    beat.store(true, Ordering::Release);
                    last = Instant::now();
                }
                thread::sleep(Duration::from_millis(10));
            }
            Ok(())
        })();
        stop.store(true, Ordering::Release);
        audio
            .join()
            .map_err(|_| "VST2 editor audio thread stopped.")??;
        result?;
        capture(effect, &before, overrides)
    })
}
