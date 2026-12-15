//! macOS effect Audio Units. Enumeration only asks the system registry for
//! descriptions. Instantiation, rendering and parameter access stay in a child.
use super::{Block, Overrides, Processor, Result, Value};
use crate::plugins::FRAMES;
use objc2_audio_toolbox::*;
use objc2_core_audio_types::*;
use objc2_core_foundation::{CFRetained, CFString};
use std::{
    cell::UnsafeCell,
    ffi::c_void,
    mem::{size_of, zeroed},
    path::Path,
    ptr::{self, null, null_mut, NonNull},
};

fn check(status: i32, operation: &str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "Audio Unit {operation} failed (OSStatus {status})."
        ))
    }
}

// Preserve the numeric identity alongside the display name so similarly named
// effects from multiple vendors are never treated as interchangeable.
fn components(mut visit: impl FnMut(String, AudioComponent) -> bool) {
    let mut filter = AudioComponentDescription {
        componentType: kAudioUnitType_Effect,
        componentSubType: 0,
        componentManufacturer: 0,
        componentFlags: 0,
        componentFlagsMask: 0,
    };
    let mut item = null_mut();
    // SAFETY: The registry owns component handles. The copy rule transfers
    // one reference to us for every successful AudioComponentCopyName call.
    unsafe {
        loop {
            item = AudioComponentFindNext(item, NonNull::from(&mut filter));
            if item.is_null() {
                break;
            }
            let mut desc = filter;
            let mut name = null();
            if AudioComponentGetDescription(item, NonNull::from(&mut desc)) != 0
                || AudioComponentCopyName(item, NonNull::from(&mut name)) != 0
            {
                continue;
            }
            let Some(name) = NonNull::new(name.cast_mut()) else {
                continue;
            };
            let label = CFRetained::<CFString>::from_raw(name)
                .to_string()
                .replace(['/', '\\'], "–");
            let key = format!(
                "Audio Units/{label} [{:08x}-{:08x}].au",
                desc.componentSubType, desc.componentManufacturer
            );
            if !visit(key, item) {
                break;
            }
        }
    }
}
pub(super) fn discover(found: &mut Vec<String>) {
    components(|key, _| {
        found.push(key);
        true
    });
}

// AudioBufferList ends with a variable-size array. Give the unit exactly two
// noninterleaved buffers, one per channel, with the same repr(C) prefix.
#[repr(C)]
struct Stereo {
    count: u32,
    buffers: [AudioBuffer; 2],
}

struct Input {
    samples: [[f32; FRAMES]; 2],
    time: f64,
}

unsafe extern "C-unwind" fn supply(
    context: NonNull<c_void>,
    _: NonNull<AudioUnitRenderActionFlags>,
    stamp: NonNull<AudioTimeStamp>,
    bus: u32,
    count: u32,
    data: *mut AudioBufferList,
) -> i32 {
    const INVALID: i32 = -50;
    if data.is_null() || bus != 0 || count as usize > FRAMES || (*data).mNumberBuffers != 2 {
        return INVALID;
    }
    // SAFETY: Unit owns the stable allocation and the synchronous pull
    // remains inside AudioUnitRender. No Rust borrow spans that call.
    let input = &mut *context.cast::<Input>().as_ptr();
    let offset = stamp.as_ref().mSampleTime - input.time;
    if !offset.is_finite() || offset < 0. || offset + f64::from(count) > FRAMES as f64 {
        return INVALID;
    }
    let stereo = &mut *data.cast::<Stereo>();
    let bytes = count * size_of::<f32>() as u32;
    for (channel, dest) in input.samples.iter_mut().zip(&mut stereo.buffers) {
        let source = channel.as_mut_ptr().add(offset as usize);
        if dest.mData.is_null() {
            dest.mData = source.cast();
        } else {
            if dest.mDataByteSize < bytes {
                return INVALID;
            }
            ptr::copy(source.cast::<u8>(), dest.mData.cast::<u8>(), bytes as usize);
        }
        dest.mNumberChannels = 1;
        dest.mDataByteSize = bytes;
    }
    0
}

pub(super) struct Unit {
    raw: AudioUnit,
    input: Box<UnsafeCell<Input>>,
    output: [[f32; FRAMES]; 2],
    initialized: bool,
}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: Only successful instantiation constructs Unit. Dispose
        // before the callback context and output buffers go out of scope.
        unsafe {
            if self.initialized {
                AudioUnitUninitialize(self.raw);
            }
            AudioComponentInstanceDispose(self.raw);
        }
    }
}

impl Unit {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let mut selected = null_mut();
        components(|name, item| {
            if Path::new(&name) == path {
                selected = item;
                false
            } else {
                true
            }
        });
        if selected.is_null() {
            return Err("Audio Unit no longer installed.".into());
        }
        let mut raw = null_mut();
        // SAFETY: selected is a registered component on the worker thread.
        unsafe {
            check(
                AudioComponentInstanceNew(selected, NonNull::from(&mut raw)),
                "instantiation",
            )?
        }
        if raw.is_null() {
            return Err("Audio Unit returned an empty instance.".into());
        }
        let mut unit = Self {
            raw,
            initialized: false,
            output: [[0.; FRAMES]; 2],
            input: Box::new(UnsafeCell::new(Input {
                samples: [[0.; FRAMES]; 2],
                time: 0.,
            })),
        };
        let format = AudioStreamBasicDescription {
            mSampleRate: 48000.,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat
                | kAudioFormatFlagIsPacked
                | kAudioFormatFlagIsNonInterleaved,
            mBytesPerPacket: 4,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        for scope in [kAudioUnitScope_Input, kAudioUnitScope_Output] {
            unit.set_property(kAudioUnitProperty_StreamFormat, scope, &format)?;
        }
        let callback = AURenderCallbackStruct {
            inputProc: Some(supply),
            inputProcRefCon: unit.input.get().cast(),
        };
        unit.set_property(
            kAudioUnitProperty_SetRenderCallback,
            kAudioUnitScope_Input,
            &callback,
        )?;
        // SAFETY: Both bus formats and the callback have been negotiated.
        unsafe { check(AudioUnitInitialize(raw), "initialization")? }
        unit.initialized = true;
        Ok(unit)
    }

    fn set_property<T>(&self, key: u32, scope: u32, data: &T) -> Result<()> {
        // SAFETY: The fixed-size C values are copied by AudioToolbox. The
        // callback's separately allocated context remains valid through Drop.
        unsafe {
            check(
                AudioUnitSetProperty(
                    self.raw,
                    key,
                    scope,
                    0,
                    ptr::from_ref(data).cast(),
                    size_of::<T>() as u32,
                ),
                "stream configuration",
            )
        }
    }

    fn controls(&self) -> Result<Vec<u32>> {
        let mut size = 0;
        let key = kAudioUnitProperty_ParameterList;
        // SAFETY: Request data size before allocating the ID list, then
        // give the API a byte bound equal to that allocation.
        unsafe {
            check(
                AudioUnitGetPropertyInfo(
                    self.raw,
                    key,
                    kAudioUnitScope_Global,
                    0,
                    &mut size,
                    null_mut(),
                ),
                "parameter count",
            )?;
            if size == 0 {
                return Ok(vec![]);
            }
            if size > 65536 || !size.is_multiple_of(4) {
                return Err("Invalid Audio Unit parameter list.".into());
            }
            let mut ids = vec![0u32; size as usize / 4];
            check(
                AudioUnitGetProperty(
                    self.raw,
                    key,
                    kAudioUnitScope_Global,
                    0,
                    NonNull::from(&mut ids[0]).cast(),
                    NonNull::from(&mut size),
                ),
                "parameter IDs",
            )?;
            ids.truncate((size as usize / 4).min(1024));
            Ok(ids)
        }
    }

    fn parameter(&self, id: u32) -> Result<Parameter> {
        use AudioUnitParameterOptions as Flags;
        // SAFETY: Parameter info is a C POD with nullable CFString pointers.
        // Release only names marked as transferred by the unit.
        unsafe {
            let mut info: AudioUnitParameterInfo = zeroed();
            let mut size = size_of::<AudioUnitParameterInfo>() as u32;
            check(
                AudioUnitGetProperty(
                    self.raw,
                    kAudioUnitProperty_ParameterInfo,
                    kAudioUnitScope_Global,
                    id,
                    NonNull::from(&mut info).cast(),
                    NonNull::from(&mut size),
                ),
                "parameter information",
            )?;
            let title = if let Some(title) = NonNull::new(info.cfNameString.cast_mut())
                .filter(|_| info.flags.contains(Flags::Flag_HasCFNameString))
            {
                if info.flags.contains(Flags::Flag_CFNameRelease) {
                    CFRetained::<CFString>::from_raw(title).to_string()
                } else {
                    title.as_ref().to_string()
                }
            } else {
                let bytes = info.name.map(|b| b as u8);
                let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                String::from_utf8_lossy(&bytes[..len]).into_owned()
            };
            let min = f64::from(info.minValue);
            let span = f64::from(info.maxValue) - min;
            if !min.is_finite() || !span.is_finite() || span <= 0. {
                return Err("Invalid Audio Unit control range.".into());
            }
            let mut current = info.defaultValue;
            if info.flags.contains(Flags::Flag_IsReadable) {
                check(
                    AudioUnitGetParameter(
                        self.raw,
                        id,
                        kAudioUnitScope_Global,
                        0,
                        NonNull::from(&mut current),
                    ),
                    "parameter read",
                )?;
            }
            let normalize = |v: f32| ((f64::from(v) - min) / span).clamp(0., 1.);
            let steps = if info.unit == AudioUnitParameterUnit::Boolean {
                1
            } else if info.unit == AudioUnitParameterUnit::Indexed {
                span.round() as u32
            } else {
                0
            };
            Ok(Parameter {
                title: if title.is_empty() {
                    format!("Parameter {id}")
                } else {
                    title
                },
                min,
                span,
                current: normalize(current),
                default: normalize(info.defaultValue),
                steps,
                writable: info.flags.contains(Flags::Flag_IsWritable),
            })
        }
    }
}

struct Parameter {
    title: String,
    min: f64,
    span: f64,
    current: f64,
    default: f64,
    steps: u32,
    writable: bool,
}
impl Parameter {
    fn native(&self, normalized: f64) -> f32 {
        let scaled = self.span * normalized;
        (self.min
            + if self.steps > 0 {
                scaled.round()
            } else {
                scaled
            }) as f32
    }
}

impl Processor for Unit {
    fn describe(&mut self, applied: &Overrides) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        for id in self.controls()? {
            let Ok(p) = self.parameter(id) else { continue };
            rows.push(serde_json::json!({
                "id":id,"name":p.title,"unit":"","steps":p.steps,
                "current":p.current,"default":p.default,"readOnly":!p.writable,
                "display":p.native(p.current).to_string(),
                "appliedDisplay":applied.get(&id).map(|v|p.native(*v).to_string()),
            }));
        }
        Ok(rows)
    }

    fn start(&mut self, overrides: &Overrides) -> Result<()> {
        if overrides.is_empty() {
            return Ok(());
        }
        let ids = self.controls()?;
        for (&id, &normalized) in overrides {
            if !ids.contains(&id) {
                return Err(format!("Missing Audio Unit parameter {id}."));
            }
            let p = self.parameter(id)?;
            if !p.writable {
                return Err(format!("Read-only Audio Unit parameter {id}."));
            }
            // SAFETY: The ID belongs to the global parameter list. Convert
            // normalized workspace values to the unit's declared range.
            unsafe {
                check(
                    AudioUnitSetParameter(
                        self.raw,
                        id,
                        kAudioUnitScope_Global,
                        0,
                        p.native(normalized),
                        0,
                    ),
                    "parameter write",
                )?
            }
        }
        Ok(())
    }

    fn process(&mut self, block: &mut Block) -> Result<()> {
        let _denormals = vst3_host::DenormalGuard::new();
        let bytes = (FRAMES * size_of::<f32>()) as u32;
        let mut data = Stereo {
            count: 2,
            buffers: self.output.each_mut().map(|channel| AudioBuffer {
                mNumberChannels: 1,
                mDataByteSize: bytes,
                mData: channel.as_mut_ptr().cast(),
            }),
        };
        // SAFETY: The unit synchronously requests input via supply(). Write
        // exclusively before the call and reuse only once it has returned.
        unsafe {
            let input = &mut *self.input.get();
            for (i, sample) in block.iter().enumerate() {
                input.samples[0][i] = sample[0];
                input.samples[1][i] = sample[1];
            }
            let mut stamp: AudioTimeStamp = zeroed();
            stamp.mSampleTime = input.time;
            stamp.mFlags = AudioTimeStampFlags::SampleTimeValid;
            let mut flags = AudioUnitRenderActionFlags::empty();
            check(
                AudioUnitRender(
                    self.raw,
                    &mut flags,
                    NonNull::from(&mut stamp),
                    0,
                    FRAMES as u32,
                    NonNull::from(&mut data).cast(),
                ),
                "render",
            )?;
            (*self.input.get()).time += FRAMES as f64;
            if flags.contains(AudioUnitRenderActionFlags::UnitRenderAction_OutputIsSilence) {
                block.fill([0.; 2]);
                return Ok(());
            }
            if data.count != 2 {
                return Err("Audio Unit changed channel layout.".into());
            }
            for (index, buffer) in data.buffers.iter().enumerate() {
                if buffer.mData != self.output[index].as_mut_ptr().cast()
                    || buffer.mDataByteSize != bytes
                    || buffer.mNumberChannels != 1
                {
                    return Err("Unexpected Audio Unit buffer layout.".into());
                }
            }
        }
        for (i, sample) in block.iter_mut().enumerate() {
            *sample = [self.output[0][i], self.output[1][i]];
        }
        Ok(())
    }
}
