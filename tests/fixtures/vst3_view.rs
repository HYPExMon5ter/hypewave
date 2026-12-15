// Appended to the pinned SDK gain example by check-vst3.ps1 -Editor.
// Every worker owns a single effect and its controller lives on the UI thread.
thread_local! {
    static TEST_HANDLER: std::cell::RefCell<Option<vst3::ComPtr<IComponentHandler>>> = const {
        std::cell::RefCell::new(None)
    };
}

struct TestView;

#[link(name = "user32")]
extern "system" {
    fn SetTimer(
        window: *mut c_void,
        id: usize,
        delay: u32,
        callback: unsafe extern "system" fn(*mut c_void, u32, usize, u32),
    ) -> usize;
}

// Occupy the UI thread longer than a full DSP block on each timer tick.
// A mixer that waits for a paint event or drops wet audio will fail the
// continuous half-second gain measurements in the parent probe.
unsafe extern "system" fn paint(_: *mut c_void, _: u32, _: usize, _: u32) {
    std::thread::sleep(std::time::Duration::from_millis(7));
}

impl TestView {
    unsafe fn send_gain(value: f64) -> tresult {
        TEST_HANDLER.with(|slot| {
            let handler = slot.borrow();
            let Some(h) = handler.as_ref() else {
                return kResultFalse;
            };
            h.beginEdit(0);
            h.performEdit(0, value);
            h.endEdit(0);
            kResultOk
        })
    }
}

impl Class for TestView {
    type Interfaces = (IPlugView,);
}

impl IPlugViewTrait for TestView {
    unsafe fn isPlatformTypeSupported(&self, _: FIDString) -> tresult {
        kResultOk
    }

    unsafe fn attached(&self, parent: *mut c_void, _: FIDString) -> tresult {
        if parent.is_null() {
            return kInvalidArgument;
        }
        if std::env::args_os()
            .nth(2)
            .is_some_and(|p| std::path::Path::new(&p).ends_with("CrashGain.vst3"))
        {
            std::process::exit(29);
        }
        if SetTimer(parent, 1, 20, paint) == 0 {
            return kResultFalse;
        }
        Self::send_gain(0.375)
    }

    unsafe fn removed(&self) -> tresult {
        // Exercise the final gesture arriving as the view detaches.
        Self::send_gain(0.25)
    }
    unsafe fn onWheel(&self, _: f32) -> tresult {
        kResultFalse
    }
    unsafe fn onKeyDown(&self, _: char16, _: int16, _: int16) -> tresult {
        kResultFalse
    }
    unsafe fn onKeyUp(&self, _: char16, _: int16, _: int16) -> tresult {
        kResultFalse
    }
    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        *size = ViewRect {
            left: 0,
            top: 0,
            right: 320,
            bottom: 160,
        };
        kResultOk
    }
    unsafe fn onSize(&self, _: *mut ViewRect) -> tresult {
        kResultOk
    }
    unsafe fn onFocus(&self, _: TBool) -> tresult {
        kResultOk
    }
    unsafe fn setFrame(&self, _: *mut IPlugFrame) -> tresult {
        kResultOk
    }
    unsafe fn canResize(&self) -> tresult {
        kResultFalse
    }
    unsafe fn checkSizeConstraint(&self, _: *mut ViewRect) -> tresult {
        kResultFalse
    }
}
