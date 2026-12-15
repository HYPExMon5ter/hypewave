//! Local preferences never travel with a shared mixer or a soundboard.
use super::*;

impl Mixer {
    pub(super) fn preferences(&self, cx: &Cx) -> Div {
        let mut block = card().child(
            row()
                .gap(px(7.))
                .child(txt("Color theme").flex_1())
                .child(action(cx, "Purple", "", !self.s.w.graphite, |v, _, _| {
                    v.s.w.graphite = false;
                    v.changed()
                }))
                .child(action(cx, "Graphite", "", self.s.w.graphite, |v, _, _| {
                    v.s.w.graphite = true;
                    v.changed()
                })),
        );
        #[cfg(windows)]
        {
            block = match self.s.login.as_ref().unwrap_or(&Ok(false)) {
                Ok(on) => block.child(toggle(cx, "Start with Windows", *on, |v, _, cx| {
                    if v.s.simulated {
                        v.s.login = Some(Ok(!matches!(v.s.login, Some(Ok(true)))));
                        return;
                    }
                    let Some(Ok(previous)) = v.s.login else {
                        return;
                    };
                    v.work(
                        "Updating startup preference…",
                        cx,
                        move |s| {
                            if !s.simulated {
                                startup::set(previous)?;
                                s.login = Some(startup::read());
                            }
                            Ok(())
                        },
                        |_, _, _| {},
                    )
                })),
                Err(err) => block.child(note(err.clone())),
            };
        }
        block = block.child(toggle(
            cx,
            "Start minimized",
            self.s.w.start_minimized,
            |v, _, _| {
                v.s.w.start_minimized = !v.s.w.start_minimized;
                v.changed()
            },
        ));
        block.child(note(
            "Mixing continues while minimized. Closing the window quits HYPEWave.",
        ))
    }

    pub(super) fn save_health_report(&mut self, cx: &mut Cx) {
        let report = health_report(&self.s);
        if self.s.simulated {
            self.info = "Health report prepared.".into();
            return;
        }
        self.work(
            "Saving health report…",
            cx,
            move |_| {
                let Some(path) = rfd::FileDialog::new()
                    .set_file_name("HYPEWave-health.txt")
                    .save_file()
                else {
                    return Ok(false);
                };
                std::fs::write(path, report).map_err(storage::error)?;
                Ok(true)
            },
            |v, saved, _| {
                if saved {
                    v.info = "Health report saved.".into()
                }
            },
        )
    }
}

// Use a positive list of counters. Even error messages can contain names and paths.
fn health_report(s: &Studio) -> String {
    let status = &s.status;
    let p = s.p();
    format!("HYPEWave {} · {} {}\nMixer running  {}\nSample rate  {} Hz\nFrames per block  {}\nChannels  {}\nMixes  {}\nConnected inputs  {}\nConnected outputs  {}\nActive inserts  {}\nDropped frames  {}\nUnderruns  {}\nDevice glitches  {}\nEngine fault  {}\nPlugin faults  {}\nDevice faults  {}\nApp capture faults  {}\n",
        env!("CARGO_PKG_VERSION"),std::env::consts::OS,std::env::consts::ARCH,status.running,
        hypewave::dsp::RATE,hypewave::dsp::FRAMES,p.channels.len(),p.mixes.len(),
        s.inventory.inputs.len(),s.inventory.outputs.len(),p.channels.iter().flat_map(|c|&c.inserts).filter(|f|f.active()).count(),
        status.dropped,status.underruns,status.glitches,status.fault.is_some(),
        status.plugin_faults.iter().flatten().count(),status.device_faults.len(),status.app_faults.len())
}

#[cfg(windows)]
pub(super) mod startup {
    use super::Result;
    use std::{io::ErrorKind, path::Path};
    use winreg::{enums::*, RegKey};

    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "HYPEWave";
    const UNAVAILABLE: &str = "Windows startup settings are unavailable for this account.";
    fn command(path: &Path) -> Result<String> {
        let s = path
            .to_str()
            .ok_or("Windows startup requires a valid executable path.")?;
        if !path.is_absolute()
            || s.contains(['"', '\n', '\r', '\0'])
            || s.encode_utf16().count() + 2 > 260
        {
            return Err("Choose a shorter local path for Windows startup.".into());
        }
        Ok(format!("\"{s}\""))
    }
    fn current() -> Result<String> {
        command(&std::env::current_exe().map_err(|_| UNAVAILABLE)?)
    }
    fn state(existing: Option<&str>, expected: &str) -> Result<bool> {
        match existing {
            None => Ok(false),
            Some(s) if s == expected => Ok(true),
            Some(_) => Err(
                "A different HYPEWave startup entry exists. Manage it in Windows startup settings."
                    .into(),
            ),
        }
    }
    fn read_entry(key: &RegKey, expected: &str) -> Result<bool> {
        match key.get_value::<String, _>(NAME) {
            Ok(s) => state(Some(&s), expected),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }
    pub(crate) fn read() -> Result<bool> {
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(KEY)
            .map_err(|_| UNAVAILABLE)?;
        read_entry(&key, &current()?)
    }
    pub(super) fn set(previous: bool) -> Result<()> {
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(KEY, KEY_QUERY_VALUE | KEY_SET_VALUE)
            .map_err(|_| UNAVAILABLE)?;
        let expected = current()?;
        if read_entry(&key, &expected)? != previous {
            return Err(
                "The startup setting changed outside HYPEWave. Reopen the app before trying again."
                    .into(),
            );
        }
        if previous {
            key.delete_value(NAME)
        } else {
            key.set_value(NAME, &expected)
        }
        .map_err(|_| UNAVAILABLE)?;
        if read_entry(&key, &expected)? == previous {
            return Err("Windows did not confirm this startup setting.".into());
        }
        Ok(())
    }
    #[test]
    fn startup_only_manages_the_exact_selected_program() {
        let cmd = command(Path::new(r"C:\App folder\HYPEWave.exe")).unwrap();
        assert_eq!(cmd, r#""C:\App folder\HYPEWave.exe""#);
        assert!(state(Some(&cmd), &cmd).unwrap());
        assert!(!state(None, &cmd).unwrap());
        assert!(state(Some("other.exe"), &cmd).is_err());
        assert!(command(Path::new("HYPEWave.exe")).is_err());
        assert!(command(Path::new(&format!("C:\\{}.exe", "x".repeat(260)))).is_err());
    }
}
#[test]
fn diagnostic_export_only_contains_aggregate_status() {
    let mut s = Studio::default();
    s.w.profile.channels[0].bus.name = "private_channel".into();
    s.status.fault = Some("private_error".into());
    s.status.plugin_faults = vec![None, Some("private_path".into())];
    s.status.underruns = 42;
    let report = health_report(&s);
    assert!(!report.contains("private_"));
    assert!(report.contains("Plugin faults  1") && report.contains("Underruns  42"));
}
