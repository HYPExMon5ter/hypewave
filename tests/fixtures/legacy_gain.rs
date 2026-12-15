//! Disposable test-only stereo effect for the native legacy worker.
//! Build this file as a cdylib, never install it into a real plugin folder.
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

type Callback = unsafe extern "C" fn(*mut Gain, i32, i32, isize, *mut c_void, f32) -> isize;
#[repr(C)]
pub struct Gain {
    signature: i32,
    dispatch: Callback,
    unused_process: usize,
    set: unsafe extern "C" fn(*mut Gain, i32, f32),
    get: unsafe extern "C" fn(*mut Gain, i32) -> f32,
    programs: i32,
    params: i32,
    inputs: i32,
    outputs: i32,
    flags: i32,
    pointers: [usize; 2],
    timing: [i32; 4],
    objects: [usize; 2],
    metadata: [i32; 2],
    process: unsafe extern "C" fn(*mut Gain, *mut *mut f32, *mut *mut f32, i32),
    reserved: [u8; 64],
    level: AtomicU32,
    snapshot: [u8; 4],
    active: bool,
    rate: f32,
    block: isize,
    playing: bool,
}
unsafe extern "C" fn dispatch(
    p: *mut Gain,
    op: i32,
    _: i32,
    v: isize,
    s: *mut c_void,
    f: f32,
) -> isize {
    match op {
        1 => drop(Box::from_raw(p)),
        6 | 7 | 8 => {
            let label = match op {
                6 => "x".into(),
                7 => format!("{:.2}", get(p, 0)),
                _ => "Level".into(),
            };
            std::ptr::copy_nonoverlapping(label.as_ptr(), s.cast::<u8>(), label.len());
            *s.cast::<u8>().add(label.len()) = 0;
        }
        10 => (*p).rate = f,
        11 => (*p).block = v,
        12 => (*p).active = v != 0,
        13 => {
            static RECT: [i16; 4] = [0, 0, 160, 320];
            *s.cast::<*const i16>() = RECT.as_ptr();
        }
        14 => {
            assert!(!s.is_null());
            if std::env::var("HYPEWAVE_TEST_V2").as_deref() == Ok("worker-exit") {
                // Simulate an editor that terminates its own worker, without
                // an OS crash report or touching the mixer process.
                std::process::exit(27);
            }
            set(p, 0, 0.25);
        }
        23 => {
            (*p).snapshot = get(p, 0).to_le_bytes();
            *s.cast::<*mut u8>() = std::ptr::addr_of_mut!((*p).snapshot).cast();
            return 4;
        }
        24 => {
            if v != 4 {
                return -1;
            }
            set(p, 0, f32::from_le_bytes(*s.cast::<[u8; 4]>()));
        }
        71 => (*p).playing = true,
        72 => (*p).playing = false,
        _ => return 0,
    }
    1
}
unsafe extern "C" fn set(p: *mut Gain, index: i32, level: f32) {
    assert_eq!(index, 0);
    (*p).level.store(level.to_bits(), Ordering::Relaxed);
}
unsafe extern "C" fn get(p: *mut Gain, index: i32) -> f32 {
    assert_eq!(index, 0);
    f32::from_bits((*p).level.load(Ordering::Relaxed))
}
unsafe extern "C" fn process(p: *mut Gain, inputs: *mut *mut f32, outputs: *mut *mut f32, n: i32) {
    assert!((*p).playing && (*p).active && (*p).block == 240 && (*p).rate == 48000. && n == 240);
    for c in 0..2 {
        for j in 0..n as usize {
            let input = (*inputs.add(c)).add(j).read();
            *(*outputs.add(c)).add(j) = input * get(p, 0);
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn VSTPluginMain(host: Callback) -> *mut Gain {
    let query = |op| host(std::ptr::null_mut(), op, 0, 0, std::ptr::null_mut(), 0.);
    assert_eq!((query(1), query(16), query(17)), (2400, 48000, 240));
    Box::into_raw(Box::new(Gain {
        signature: i32::from_be_bytes(*b"VstP"),
        dispatch,
        unused_process: 0,
        set,
        get,
        programs: 1,
        params: 1,
        inputs: 2,
        outputs: 2,
        flags: match std::env::var("HYPEWAVE_TEST_V2").as_deref() {
            Ok("chunk") => 16 | 1 | 32,
            Ok("params" | "worker-exit") => 16 | 1,
            _ => 16,
        },
        pointers: [0; 2],
        timing: [0; 4],
        objects: [0; 2],
        metadata: [0; 2],
        process,
        reserved: [0; 64],
        level: AtomicU32::new(0.5_f32.to_bits()),
        snapshot: [0; 4],
        active: false,
        rate: 0.,
        block: 0,
        playing: false,
    }))
}
