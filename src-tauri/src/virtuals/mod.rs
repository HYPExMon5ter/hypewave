//! Audio cables owned by the running app. Discovery never creates a device; the
//! desktop app asks for its saved count at startup and releases them at exit.
//! All operations that touch the OS must run on a control thread, outside callbacks.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;
#[cfg(windows)]
pub use windows::setup::{install_usbip, Installer, SetupOutcome, SetupProgress};

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CableStatus {
    pub supported: bool,
    pub count: usize,
    pub message: String,
    #[cfg(windows)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installer: Option<Installer>,
}

#[derive(Default)]
pub struct Cables {
    #[cfg(any(windows, target_os = "linux"))]
    links: Vec<platform::Cable>,
}

impl Cables {
    /// Count denotes this session's requested pairs. Device enumeration is
    /// authoritative for actual availability (e.g. after sleep or unplug).
    pub fn status(&self) -> CableStatus {
        #[cfg(any(windows, target_os = "linux"))]
        return platform::status(self.links.len());

        #[cfg(not(any(windows, target_os = "linux")))]
        CableStatus {
            supported: false,
            count: 0,
            message: "Use an installed loopback device such as BlackHole. Select it as a mix output, then as the microphone in the receiving app.".into(),
        }
    }

    /// Keep existing routes active while increasing capacity. Roll back only
    /// newly acquired pairs if an attach fails partway through the request.
    pub fn set_count(&mut self, count: usize) -> Result<(), String> {
        if count > 5 {
            return Err("Choose between zero and five virtual cables.".into());
        }
        #[cfg(any(windows, target_os = "linux"))]
        return resize(
            &mut self.links,
            count,
            platform::Cable::open,
            platform::Cable::close,
        );

        #[cfg(not(any(windows, target_os = "linux")))]
        if count == 0 {
            Ok(())
        } else {
            Err(self.status().message)
        }
    }
}

/// The system's default devices, saved before cables connect. Windows gives
/// a newly connected microphone the communications role unless someone chose
/// that role by hand. Restore once the cables are listed.
pub struct Defaults {
    #[cfg(windows)]
    saved: windows::defaults::Saved,
}

impl Defaults {
    pub fn save() -> Self {
        Self {
            #[cfg(windows)]
            saved: windows::defaults::save(),
        }
    }

    /// Give back every default role a cable took since `save`.
    pub fn restore(&self) -> Result<(), String> {
        #[cfg(windows)]
        return self.saved.restore();

        #[cfg(not(windows))]
        Ok(())
    }
}

/// Run a cable tool and collect its output. A stalled driver or audio server
/// must not hold the cable lock forever, which would also block exit. The
/// tool is stopped once the deadline passes.
#[cfg(any(windows, target_os = "linux"))]
fn run_bounded(
    mut command: std::process::Command,
    name: &str,
) -> Result<std::process::Output, String> {
    use std::{io::Read, process::Stdio, thread, time::Duration};
    use wait_timeout::ChildExt;
    const DEADLINE: Duration = Duration::from_secs(30);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run {name}. {e}"))?;
    // Drain both pipes while waiting, so a long listing cannot fill one.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = drain(child.stdout.take().map(|p| Box::new(p) as _));
    let stderr = drain(child.stderr.take().map(|p| Box::new(p) as _));
    let status = match child.wait_timeout(DEADLINE) {
        Ok(Some(status)) => status,
        Ok(None) | Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{name} did not finish within {} seconds.",
                DEADLINE.as_secs()
            ));
        }
    };
    Ok(std::process::Output {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

#[cfg(any(windows, target_os = "linux", test))]
fn resize<T>(
    links: &mut Vec<T>,
    count: usize,
    open: fn(usize, Option<&T>) -> Result<T, String>,
    close: fn(&mut T) -> Result<(), String>,
) -> Result<(), String> {
    let previous = links.len();
    let mut target = count;
    let mut result = Ok(());
    while links.len() < target {
        let number = links.len() + 1;
        match open(number, links.first()) {
            Ok(pair) => links.push(pair),
            Err(err) => {
                result = Err(format!("Could not create cable {number}. {err}"));
                target = previous;
            }
        }
    }
    while links.len() > target {
        let number = links.len();
        if let Err(err) = close(links.last_mut().unwrap()) {
            let prior = result.err().unwrap_or_default();
            return Err(format!("{prior} Could not remove cable {number}. {err}")
                .trim()
                .to_owned());
        }
        links.pop();
    }
    result
}

#[cfg(any(windows, target_os = "linux"))]
impl Drop for Cables {
    fn drop(&mut self) {
        // A bad handle must not prevent attempts on other owned devices.
        for pair in self.links.iter_mut().rev() {
            if let Err(error) = pair.close() {
                eprintln!("Could not close virtual cable: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_invalid_requests_do_not_contact_the_os() {
        fn require_send<T: Send>() {}
        require_send::<Cables>();
        let mut cables = Cables::default();
        assert!(cables.set_count(6).is_err());
        cables.set_count(0).unwrap();
        assert_eq!(cables.status().count, 0);
    }

    #[test]
    fn failed_growth_keeps_prior_routes_and_releases_new_ones() {
        let mut links = vec![1];
        let result = resize(
            &mut links,
            4,
            |n, prior| {
                assert_eq!(prior, Some(&1));
                if n == 3 {
                    Err("attach failed".into())
                } else {
                    Ok(n)
                }
            },
            |n| {
                assert_eq!(*n, 2);
                Ok(())
            },
        );
        assert!(result.unwrap_err().contains("attach failed"));
        assert_eq!(links, [1]);
    }

    #[test]
    fn failed_removal_keeps_the_handle_for_cleanup() {
        let mut links = vec![1, 2, 3];
        assert!(resize(
            &mut links,
            0,
            |_, _| unreachable!(),
            |n| {
                if *n == 2 {
                    Err("busy".into())
                } else {
                    Ok(())
                }
            }
        )
        .is_err());
        assert_eq!(links, [1, 2]);
        resize(&mut links, 0, |_, _| unreachable!(), |_| Ok(())).unwrap();
        assert!(links.is_empty());
    }
}
