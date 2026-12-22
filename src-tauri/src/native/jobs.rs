//! Blocking work outside the interface thread.
use super::Result;
use gpui::{App, AppContext, Task};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Run a blocking job in the background.
pub fn background<T: Send + 'static>(
    cx: &App,
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> Task<Result<T>> {
    cx.background_spawn(async move { guarded(job) })
}

/// Turn a panic into an error. On Windows one in a background task would end
/// the whole app, and with it the audio of a running stream.
pub fn guarded<T>(job: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(job)).unwrap_or_else(|panic| {
        let detail = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("No details available.");
        Err(format!(
            "HYPEWave could not finish this because of an internal error. {detail}"
        ))
    })
}

#[test]
fn a_panicking_job_becomes_an_error() {
    assert_eq!(guarded(|| Ok(7)), Ok(7));
    assert_eq!(
        guarded::<()>(|| Err("Refused.".into())),
        Err("Refused.".into())
    );
    let fixed = guarded::<()>(|| panic!("Lost a device")).unwrap_err();
    assert!(fixed.ends_with("Lost a device"));
    let n = 3;
    let built = guarded::<()>(|| panic!("Lost {n} devices")).unwrap_err();
    assert!(built.ends_with("Lost 3 devices"));
}
