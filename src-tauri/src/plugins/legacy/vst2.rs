//! Legacy in-process binary interface used only inside a HYPEWave worker.
//! Native-bitness stereo replacing effects. No SDK headers, MIDI or shell plugins.
use super::{Block, Overrides, Processor, Result, Value};
use crate::plugins::FRAMES;
use libloading::Library;
#[cfg(windows)]
mod native_window;
use std::{
    ffi::c_void,
    path::Path,
    ptr::{null_mut, NonNull},
};

type Dispatch = unsafe extern "C" fn(*mut Instance, i32, i32, isize, *mut c_void, f32) -> isize;
type Replace = unsafe extern "C" fn(*mut Instance, *mut *mut f32, *mut *mut f32, i32);
type Entry = unsafe extern "C" fn(Dispatch) -> *mut Instance;

// Binary layout through the single-precision replacing callback. The plugin
// owns the complete object and any fields after this prefix.
#[repr(C)]
struct Instance {
    signature: i32,
    dispatch: Option<Dispatch>,
    _accumulate: Option<Replace>,
    set: Option<unsafe extern "C" fn(*mut Instance, i32, f32)>,
    get: Option<unsafe extern "C" fn(*mut Instance, i32) -> f32>,
    _programs: i32,
    controls: i32,
    inputs: i32,
    outputs: i32,
    flags: i32,
    _reserved: [isize; 2],
    _timing: [i32; 3],
    _ratio: f32,
    _opaque: [*mut c_void; 2],
    identity: [i32; 2],
    replace: Option<Replace>,
}

unsafe extern "C" fn host(
    _: *mut Instance,
    request: i32,
    index: i32,
    _value: isize,
    dest: *mut c_void,
    _: f32,
) -> isize {
    match request {
        1 => 2400,                    // supported interface version
        4 => isize::from(index >= 2), // optional sidechain pins are disconnected
        #[cfg(windows)]
        15 => native_window::request_resize(index, _value),
        #[cfg(windows)]
        37 if !dest.is_null() => {
            // SAFETY: The plugin supplies a null-terminated feature name.
            isize::from(
                unsafe { std::ffi::CStr::from_ptr(dest.cast()) }.to_bytes() == b"sizeWindow",
            )
        }
        16 => 48_000,
        17 => FRAMES as isize,
        32 | 33 if !dest.is_null() => {
            // SAFETY: Both host-name callbacks provide a writable C string buffer.
            let name = b"HYPEWave\0";
            unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), dest.cast(), name.len()) };
            1
        }
        34 => 100,
        _ => 0,
    }
}

pub(super) struct Effect {
    instance: NonNull<Instance>,
    dispatch: Dispatch,
    started: bool,
    channels: [[f32; FRAMES]; 6],
    #[cfg(windows)]
    title: String,
    // Keep the library resident through stop, deactivate and close.
    _library: Library,
}

impl Effect {
    pub(super) fn open(path: &Path, preset: &mut [u8]) -> Result<Self> {
        #[cfg(target_os = "macos")]
        let binary = {
            // A VST bundle may use a different name for its executable.
            let dir = path.join("Contents/MacOS");
            let mut files = std::fs::read_dir(&dir)
                .map_err(|e| e.to_string())?
                .flatten()
                .filter(|e| {
                    e.file_type().is_ok_and(|t| t.is_file())
                        && !e.file_name().to_string_lossy().starts_with('.')
                });
            let file = files
                .next()
                .ok_or("Missing VST2 bundle executable.")?
                .path();
            if files.next().is_some()
                || !file
                    .canonicalize()
                    .is_ok_and(|f| path.canonicalize().is_ok_and(|p| f.starts_with(p)))
            {
                return Err("Ambiguous VST2 bundle executable.".into());
            }
            file
        };
        #[cfg(target_os = "macos")]
        let path = binary.as_path();

        // SAFETY: Only the isolated child reaches this call, after both
        // processes resolve the exact file in an allowed local directory.
        // The user must trust this code. A library is never loaded by a scan.
        let library = unsafe { Library::new(path) }.map_err(|e| {
            format!("Cannot load this VST2 binary. Check its architecture and dependencies. {e}")
        })?;
        let entry = unsafe { library.get::<Entry>(b"VSTPluginMain\0") }
            .map_err(|_| "This file has no VSTPluginMain entry point.")?;
        let instance = NonNull::new(unsafe { entry(host) }).ok_or("VST2 initialization failed.")?;
        // SAFETY: The entry point returns a plugin-owned instance valid
        // until the close message. Never keep a reference across a callback.
        let dispatch = unsafe {
            if instance.as_ref().signature != i32::from_be_bytes(*b"VstP") {
                return Err("Invalid VST2 signature.".into());
            }
            instance
                .as_ref()
                .dispatch
                .ok_or("Missing VST2 dispatcher.")?
        };
        let mut effect = Self {
            instance,
            dispatch,
            started: false,
            channels: [[0.; FRAMES]; 6],
            #[cfg(windows)]
            title: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            _library: library,
        };
        effect.message(0, 0, 0.);
        effect.message(10, 0, 48_000.);
        effect.message(11, FRAMES as isize, 0.);
        let api = unsafe { instance.as_ref() };
        if !(2..=4).contains(&api.inputs)
            || api.outputs != 2
            || api.flags & 16 == 0
            || api.replace.is_none()
            || api.flags & 256 != 0
        {
            return Err("Choose a stereo VST2 effect with 32-bit replacing processing.".into());
        }
        if api.controls < 0 || (api.controls > 0 && api.get.is_none()) {
            return Err("Invalid VST2 parameter interface.".into());
        }
        if !preset.is_empty() {
            // Only program chunks captured from the same plugin identity
            // are accepted. Never pass raw VST3 blobs into a VST2 effect.
            if api.flags & 32 == 0
                || preset.len() <= 8
                || &preset[..4] != b"HWV2"
                || preset[4..8] != api.identity[0].to_le_bytes()
            {
                return Err("Incompatible VST2 program state.".into());
            }
            let chunk = &mut preset[8..];
            // SAFETY: The program buffer and its exact length remain valid
            // for the duration of the set-program-chunk dispatch.
            let restored = unsafe {
                dispatch(
                    instance.as_ptr(),
                    24,
                    1,
                    chunk.len() as isize,
                    chunk.as_mut_ptr().cast(),
                    0.,
                )
            };
            if restored < 0 {
                return Err("Could not restore this VST2 program.".into());
            }
        }
        Ok(effect)
    }

    fn message(&mut self, action: i32, value: isize, scalar: f32) {
        // SAFETY: These lifecycle opcodes use no pointer argument.
        unsafe { (self.dispatch)(self.instance.as_ptr(), action, 0, value, null_mut(), scalar) };
    }

    fn text(&mut self, id: i32, command: i32) -> String {
        let mut buffer = [0u8; 256];
        // SAFETY: Label, display and name operations write bounded strings.
        // Use a larger buffer for nonconforming plugins and never read past it.
        unsafe {
            (self.dispatch)(
                self.instance.as_ptr(),
                command,
                id,
                0,
                buffer.as_mut_ptr().cast(),
                0.,
            )
        };
        let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
        String::from_utf8_lossy(&buffer[..end]).trim().to_owned()
    }

    fn display(&mut self, id: i32, unit: &str) -> String {
        let raw = self.text(id, 7);
        if raw.is_empty() || unit.is_empty() || raw.ends_with(unit) {
            raw
        } else {
            format!("{raw} {unit}")
        }
    }

    fn apply(&mut self, overrides: &Overrides) -> Result<()> {
        for (&id, &value) in overrides {
            // SAFETY: Validate each index against the live instance. The
            // shared worker protocol already verified normalized values.
            unsafe {
                let api = self.instance.as_ref();
                let setter = api.set.ok_or("Read-only VST2 effect.")?;
                if id >= api.controls as u32 {
                    return Err(format!("Missing VST2 parameter {id}."));
                }
                setter(self.instance.as_ptr(), id as i32, value as f32)
            }
        }
        Ok(())
    }
}

impl Processor for Effect {
    fn describe(&mut self, applied: &Overrides) -> Result<Vec<Value>> {
        let (count, get, read_only) = unsafe {
            let api = self.instance.as_ref();
            (api.controls.min(1024), api.get, api.set.is_none())
        };
        let mut rows = Vec::with_capacity(count as usize);
        for id in 0..count {
            let name = self.text(id, 8);
            let name = if name.is_empty() {
                format!("Parameter {}", id + 1)
            } else {
                name
            };
            let unit = self.text(id, 6);
            let display = self.display(id, &unit);
            // SAFETY: Checked in open, and id lies within the reported range.
            let current = unsafe { get.unwrap()(self.instance.as_ptr(), id) };
            rows.push(serde_json::json!({
                "id":id,"name":name,"unit":unit,"steps":0,"current":current,
                "default":current,"readOnly":read_only || !(0.0..=1.0).contains(&current),"display":display
            }));
        }
        // The inspector is disposable. Capture defaults before applying the
        // overlay, so clearing an override shows the factory value again.
        self.apply(applied)?;
        for id in applied.keys() {
            if let Some(row) = rows.get_mut(*id as usize) {
                // Stepped controls can quantize the requested normalized value.
                // SAFETY: The row can only exist for a valid parameter with a getter.
                row["applied"] = unsafe { get.unwrap()(self.instance.as_ptr(), *id as i32) }.into();
                row["appliedDisplay"] = self
                    .display(*id as i32, row["unit"].as_str().unwrap_or(""))
                    .into();
            }
        }
        Ok(rows)
    }

    fn start(&mut self, overrides: &Overrides) -> Result<()> {
        self.apply(overrides)?;
        self.message(12, 1, 0.);
        self.started = true;
        self.message(71, 0, 0.);
        Ok(())
    }

    fn process(&mut self, block: &mut Block) -> Result<()> {
        self.audio_lane()?.render(&mut self.channels, block);
        Ok(())
    }

    #[cfg(windows)]
    fn edit(
        &mut self,
        input: &mut (impl std::io::Read + Send),
        output: &mut (impl std::io::Write + Send),
        overrides: &Overrides,
    ) -> Result<crate::plugins::EditorState> {
        native_window::session(self, input, output, overrides)
    }
}

impl Effect {
    fn audio_lane(&self) -> Result<AudioLane> {
        // Reject dynamic layout changes before passing channel pointers.
        let api = unsafe { self.instance.as_ref() };
        if !(2..=4).contains(&api.inputs) || api.outputs != 2 {
            return Err("VST2 channel layout changed.".into());
        }
        Ok(AudioLane {
            instance: self.instance,
            render: api.replace.ok_or("VST2 processor disconnected.")?,
        })
    }
}

struct AudioLane {
    instance: NonNull<Instance>,
    render: Replace,
}
// SAFETY: Only the activated replacing callback crosses threads. VST2 hosts
// run this callback on one audio thread while the owner dispatches UI events.
// A scoped join guarantees that it stops before deactivation or unloading.
#[cfg(windows)]
unsafe impl Send for AudioLane {}

impl AudioLane {
    fn render(&mut self, channels: &mut [[f32; FRAMES]; 6], block: &mut Block) {
        let _denormals = vst3_host::DenormalGuard::new();
        let [left, right, aux_left, aux_right, out_left, out_right] = channels;
        for (i, sample) in block.iter().enumerate() {
            left[i] = sample[0];
            right[i] = sample[1];
        }
        out_left.fill(0.);
        out_right.fill(0.);
        aux_left.fill(0.);
        aux_right.fill(0.);
        let mut inputs = [
            left.as_mut_ptr(),
            right.as_mut_ptr(),
            aux_left.as_mut_ptr(),
            aux_right.as_mut_ptr(),
        ];
        let mut outputs = [out_left.as_mut_ptr(), out_right.as_mut_ptr()];
        // SAFETY: Six disjoint FRAMES-long arrays live for the entire call.
        unsafe {
            (self.render)(
                self.instance.as_ptr(),
                inputs.as_mut_ptr(),
                outputs.as_mut_ptr(),
                FRAMES as i32,
            );
        }
        for (i, sample) in block.iter_mut().enumerate() {
            *sample = [out_left[i], out_right[i]];
        }
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        if self.started {
            self.message(72, 0, 0.);
            self.message(12, 0, 0.);
        }
        self.message(1, 0, 0.);
    }
}
