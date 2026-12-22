use super::CableStatus;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Restrict module changes to the local user's PulseAudio or pipewire-pulse
/// socket, including when PULSE_SERVER is set to a remote machine.
fn client() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(test) = std::env::var_os("HYPEWAVE_TEST_PACTL") {
        return Some(test.into());
    }
    ["/usr/bin/pactl", "/bin/pactl"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}
fn socket() -> Result<PathBuf, String> {
    if client().is_none() {
        return Err("Install the PulseAudio utilities (pactl) to create local cables.".into());
    }
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(|dir| PathBuf::from(dir).join("pulse/native"))
        .filter(|path| path.is_absolute() && path.exists())
        .ok_or_else(|| {
            "Start pipewire-pulse or a local PulseAudio session to create cables.".into()
        })
}

pub(super) fn status(count: usize) -> CableStatus {
    let available = socket();
    CableStatus {
        supported: available.is_ok(),
        count,
        message: available.err().unwrap_or_else(|| {
            "Temporary stereo cables use your local audio session. Select a cable as an output and the matching source in the receiving app.".into()
        }),
    }
}

fn pactl(socket: &Path, args: &[&str]) -> Result<String, String> {
    let program = client().ok_or("pactl unavailable")?;
    let mut command = Command::new(program);
    command
        .arg("--server")
        .arg(format!("unix:{}", socket.display()))
        .args(args);
    let output = super::run_bounded(command, "pactl")?;
    if !output.status.success() {
        return Err(format!(
            "pactl failed ({}). {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

struct Module {
    id: u32,
    kind: &'static str,
    tag: String,
}

impl Module {
    fn load(socket: &Path, number: usize, pair: &str, input: bool) -> Result<Self, String> {
        let (kind, device) = if input {
            ("module-remap-source", "source")
        } else {
            ("module-null-sink", "sink")
        };
        let tag = format!("{device}_name={pair}_{device}");
        let properties =
            format!("{device}_properties='device.description=\"HYPEWave Cable {number}\"'");
        let master = format!("master={pair}_sink.monitor");
        let mut args = vec![
            "load-module",
            kind,
            &tag,
            &properties,
            "rate=48000",
            "channels=2",
            "channel_map=front-left,front-right",
        ];
        let loaded = if input {
            args.push(&master);
            pactl(socket, &args)
        } else {
            // PulseAudio fills an idle sink two seconds ahead, and an app that
            // opens the cable waits that long for sound. This limits it to
            // 50 ms. Old versions refuse the option.
            let quick = [&args[..], &["norewinds=1"]].concat();
            pactl(socket, &quick).or_else(|_| pactl(socket, &args))
        };
        let id = loaded?
            .trim()
            .parse()
            .map_err(|_| "pactl did not return the new module ID.".to_string())?;
        Ok(Self { id, kind, tag })
    }

    fn owns(&self, listing: &str) -> bool {
        listing.lines().any(|line| {
            let mut columns = line.split('\t');
            columns.next().and_then(|id| id.parse::<u32>().ok()) == Some(self.id)
                && columns.next() == Some(self.kind)
                && columns
                    .next()
                    .is_some_and(|args| args.split([' ', '\'', '"']).any(|arg| arg == self.tag))
        })
    }

    fn unload(&self, socket: &Path) -> Result<(), String> {
        // The server can restart and reuse module numbers. Never unload a
        // module unless its ID, exact type and unique creation tag all match.
        if self.owns(&pactl(socket, &["list", "short", "modules"])?) {
            pactl(socket, &["unload-module", &self.id.to_string()])?;
        }
        Ok(())
    }
}

/// Cable modules whose creating process has ended, sources before the sinks
/// they read from. `open` names every pair after its process.
fn abandoned(listing: &str, running: impl Fn(u32) -> bool) -> Vec<Module> {
    let mut found = Vec::new();
    for (kind, device) in [
        ("module-remap-source", "source"),
        ("module-null-sink", "sink"),
    ] {
        for line in listing.lines() {
            let mut columns = line.split('\t');
            let Some(id) = columns.next().and_then(|id| id.parse().ok()) else {
                continue;
            };
            if columns.next() != Some(kind) {
                continue;
            }
            let tag = columns.next().and_then(|args| {
                args.split([' ', '\'', '"'])
                    .find(|arg| arg.starts_with(&format!("{device}_name=hypewave_cable_")))
            });
            let owner = tag
                .and_then(|tag| tag.split('_').nth(4))
                .and_then(|pid| pid.parse().ok());
            if let (Some(tag), Some(owner)) = (tag, owner) {
                if !running(owner) {
                    found.push(Module {
                        id,
                        kind,
                        tag: tag.to_owned(),
                    });
                }
            }
        }
    }
    found
}

fn clear_abandoned(socket: &Path) -> Result<(), String> {
    let listing = pactl(socket, &["list", "short", "modules"])?;
    for module in abandoned(&listing, |pid| Path::new(&format!("/proc/{pid}")).exists()) {
        module.unload(socket)?;
    }
    Ok(())
}

pub(super) struct Cable {
    socket: PathBuf,
    sink: Module,
    source: Module,
}

impl Cable {
    pub(super) fn open(number: usize, first: Option<&Self>) -> Result<Self, String> {
        let socket = socket()?;
        if first.is_none() {
            // A crash leaves its cables on the audio server. Failing to clear
            // them only costs tidiness, so it must not prevent a new cable.
            let _ = clear_abandoned(&socket);
        }
        // A name collision can cause the server to rename a new sink. Give
        // each pair a unique internal name so we never tap a stale monitor.
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let pair = format!("hypewave_cable_{number}_{}_{stamp}", std::process::id());
        let sink = Module::load(&socket, number, &pair, false)?;
        let source = match Module::load(&socket, number, &pair, true) {
            Ok(source) => source,
            Err(error) => {
                sink.unload(&socket)
                    .map_err(|cleanup| format!("{error} Cleanup failed. {cleanup}"))?;
                return Err(error);
            }
        };
        Ok(Self {
            socket,
            sink,
            source,
        })
    }

    pub(super) fn close(&mut self) -> Result<(), String> {
        self.source.unload(&self.socket)?;
        self.sink.unload(&self.socket)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cables_of_ended_processes_are_abandoned() {
        let listing = "1\tmodule-null-sink\tsink_name=hypewave_cable_1_70_99_sink rate=48000\n\
            2\tmodule-remap-source\tsource_name=hypewave_cable_1_70_99_source master=hypewave_cable_1_70_99_sink.monitor\n\
            3\tmodule-null-sink\tsink_name=hypewave_cable_1_80_99_sink rate=48000\n\
            4\tmodule-null-sink\tsink_name=my_own_sink\n\
            5\tmodule-null-sink\tsink_name=hypewave_cable_custom\n\
            6\tmodule-loopback\tsource=hypewave_cable_1_70_99_sink.monitor\n";
        let ids: Vec<_> = abandoned(listing, |pid| pid == 80)
            .iter()
            .map(|module| module.id)
            .collect();
        assert_eq!(ids, [2, 1]);
    }

    #[test]
    #[ignore = "requires a dedicated, empty test-only PulseAudio daemon"]
    fn isolated_audio_server() {
        use crate::audio;
        use crate::virtuals::Cables;
        use std::{thread::sleep, time::Duration};
        let path = socket().unwrap();
        assert!(path.to_string_lossy().contains("hypewave-test-"));
        assert_eq!(
            std::env::var("PULSE_SERVER").unwrap(),
            format!("unix:{}", path.display())
        );
        let listing = || pactl(&path, &["list", "short", "modules"]).unwrap();
        let before = listing();
        assert!(!before.contains("module-alsa") && !before.contains("module-udev"));
        let mut cables = Cables::default();
        cables.set_count(5).unwrap();
        assert_eq!(cables.status().count, 5);
        let active = listing();
        assert_eq!(
            active
                .lines()
                .filter(|l| l.contains("hypewave_cable_"))
                .count(),
            10
        );
        cables.set_count(2).unwrap();
        eprintln!("Two cable pairs available. Checking audio devices.");
        cpal::host_from_id(cpal::HostId::PulseAudio).expect("Connect to private PulseAudio server");
        let inventory = serde_json::to_value(audio::inventory()).unwrap();
        eprintln!("Opening the first input.");
        let find = |which: &str, n: usize| {
            let devices: Vec<_> = inventory[which]
                .as_array()
                .unwrap()
                .iter()
                .filter(|d| d["name"] == format!("HYPEWave Cable {n}"))
                .collect();
            assert_eq!(
                devices.len(),
                1,
                "Expected a single cable {n} among {}",
                inventory[which]
            );
            let id = devices[0]["id"].as_str().unwrap();
            assert!(id.ends_with(if which == "inputs" {
                "_source"
            } else {
                "_sink"
            }));
            id.to_owned()
        };
        let devices = audio::Devices::default();
        let health = audio::Health::default();
        let (mut first, a) = audio::input(&devices, &find("inputs", 1), &health).unwrap();
        eprintln!("Opening the second input.");
        let second_health = audio::Health::default();
        let (mut second, b) = audio::input(&devices, &find("inputs", 2), &second_health).unwrap();
        eprintln!("Opening the output.");
        let (mut out, c) =
            audio::output(&devices, &find("outputs", 1), &audio::Health::default()).unwrap();
        eprintln!("Sending tone.");
        let mut heard = 0;
        let mut leakage = 0;
        let pace = |start: std::time::Instant, tick: u64| {
            sleep(Duration::from_millis(5 * (tick + 1)).saturating_sub(start.elapsed()));
        };
        let start = std::time::Instant::now();
        for tick in 0..500 {
            for n in 0..240 {
                out.push([(n as f32 * std::f32::consts::TAU / 48.).sin() * 0.1, 0.]);
            }
            pace(start, tick);
            for ([l, r], other) in first.take(240).into_iter().zip(second.take(240)) {
                if l.abs() > 0.02 {
                    heard += 1;
                }
                if r.abs() > 0.001 || other.iter().any(|x| x.abs() > 0.001) {
                    leakage += 1;
                }
            }
        }
        eprintln!("Closing the output. Left samples {heard}, leakage {leakage}");
        assert!(!out.failed());
        drop(c);
        if let Some(path) = std::env::var_os("HYPEWAVE_TEST_BOARD") {
            use crate::archive::Document;
            use crate::engine::{ChannelEdit, Input, Plan, Session};
            let doc = Document::load(Path::new(&path)).unwrap();
            assert!(doc.mixer.is_none());
            let bank = doc.board.unwrap();
            assert_eq!(bank.clips().len(), 3);
            let mut levels = crate::dsp::tests::levels();
            let unity = levels.channels[0].sends[0];
            levels.channels[0].sends = vec![None, unity];
            let first_id = find("outputs", 1);
            let second_id = find("outputs", 2);
            let mixer = Session::start(Plan {
                inputs: vec![Input {
                    sources: vec!["board".into()],
                    plugin: None,
                    inserts: vec![],
                }],
                outputs: vec![vec![], vec![]],
                levels: levels.clone(),
            })
            .unwrap();
            let control = mixer.output_control().unwrap();
            // Start in meters-only mode and connect both devices without
            // restarting the session. A rejected edit must leave them live.
            control.set(vec![vec![first_id.clone()], vec![]]).unwrap();
            let usual = vec![vec![first_id.clone()], vec![second_id.clone()]];
            control.set(usual.clone()).unwrap();
            assert!(control
                .set(vec![vec![first_id.clone()], vec!["bad-id".into()]])
                .is_err());
            // Keep both outputs open throughout, route to the second cable
            // only, both together, then the first only. Check every pad.
            use std::sync::atomic::Ordering::Relaxed;
            let routes = [[false, true], [true, true], [true, false]];
            let counters = || {
                [&health, &second_health].map(|h| (h.lost.load(Relaxed), h.underruns.load(Relaxed)))
            };
            let mut baseline = [(0, 0); 2];
            let mut returned = [[0; 2]; 3];
            let start = std::time::Instant::now();
            for tick in 0u64..820 {
                let index = (tick.saturating_sub(100) / 240) as usize;
                if tick == 100 {
                    // The input test harness does not drain while loading
                    // the document and opening the two output devices.
                    baseline = counters();
                }
                if tick == 100 + index as u64 * 240 {
                    levels.channels[0].sends = routes[index]
                        .map(|active| if active { unity } else { None })
                        .to_vec();
                    mixer.update(levels.clone()).unwrap();
                    let pad = &bank.clips()[index];
                    mixer
                        .play(Some((pad.id, pad.audio.clone(), doc.overlap)))
                        .unwrap();
                }
                pace(start, tick);
                for (i, cable) in [&mut first, &mut second].into_iter().enumerate() {
                    for [l, r] in cable.take(240) {
                        if tick >= 100 && !routes[index][i] && l.abs().max(r.abs()) > 0.001 {
                            leakage += 1;
                        }
                        if tick >= 100 && l.abs().min(r.abs()) > 0.01 {
                            returned[index][i] += 1;
                        }
                    }
                }
            }
            let status = mixer.status();
            assert!(status.running && status.device_faults.is_empty());
            let changes = counters()
                .into_iter()
                .zip(baseline)
                .map(|((a, b), (x, y))| (a - x, b - y))
                .collect::<Vec<_>>();
            eprintln!(
                "During playback (dropped, underruns) at receivers {changes:?}, mixer ({}, {})",
                status.dropped, status.underruns
            );
            // Swap the two open devices, leaving levels and the active
            // soundboard session untouched. Only cable two should hear it.
            control.set(vec![vec![second_id], vec![first_id]]).unwrap();
            let pad = &bank.clips()[0];
            mixer
                .play(Some((pad.id, pad.audio.clone(), false)))
                .unwrap();
            let start = std::time::Instant::now();
            let mut swapped = 0;
            for tick in 0..240 {
                pace(start, tick);
                for (a, b) in first.take(240).into_iter().zip(second.take(240)) {
                    if a.iter().any(|v| v.abs() > 0.001) {
                        leakage += 1;
                    }
                    if b.iter().all(|v| v.abs() > 0.01) {
                        swapped += 1;
                    }
                }
            }
            assert!(swapped > 5000, "Monitor swap produced silence");
            eprintln!("Live monitor swap returned {swapped} stereo frames");
            control.set(vec![vec![], vec![]]).unwrap();
            assert!(mixer.status().running);
            // Both playback routes are detached. Feed a separate test
            // stream into the second cable and add its recording side to
            // a new metered channel. Never feed the cable back to itself.
            let inputs = mixer.input_control().unwrap();
            let mut strip = levels.channels[0].clone();
            strip.sends = vec![None, unity];
            inputs.edit(ChannelEdit::Add { strip }).unwrap();
            inputs
                .edit(ChannelEdit::Sources {
                    index: 1,
                    sources: vec![find("inputs", 2)],
                })
                .unwrap();
            let (mut signal, stream) =
                audio::output(&devices, &find("outputs", 2), &audio::Health::default()).unwrap();
            mixer.status();
            let start = std::time::Instant::now();
            for tick in 0..260 {
                for n in 0..240 {
                    signal.push([(n as f32 * std::f32::consts::TAU / 48.).sin() * 0.1, 0.]);
                }
                pace(start, tick);
            }
            let active = mixer.status();
            assert!(active.device_faults.is_empty());
            assert!(active.peaks.channels[1][0] > 0.02);
            assert!(active.peaks.mixes[1][0] > 0.02);
            assert_eq!(active.peaks.mixes[0], [0.; 2]);
            inputs.edit(ChannelEdit::Remove { index: 1 }).unwrap();
            mixer.status();
            sleep(Duration::from_millis(80));
            let after = mixer.status();
            assert!(after.running && after.peaks.channels.len() == 1);
            assert_eq!(after.peaks.mixes, [[0.; 2]; 2]);
            drop(stream);
            eprintln!("Live input added and removed with mix isolation");
            drop(mixer);
            assert!(control.set(usual).is_err());
            eprintln!("Imported three pads, stereo frames per cable {returned:?}");
            for (expected, actual) in routes
                .into_iter()
                .flatten()
                .zip(returned.into_iter().flatten())
            {
                assert_eq!(actual > 5000, expected, "Unexpected pad signal on a cable");
            }
        }
        assert!(!health.failed.load(std::sync::atomic::Ordering::Acquire));
        assert!(!second_health
            .failed
            .load(std::sync::atomic::Ordering::Acquire));
        eprintln!("Closing inputs.");
        drop((a, b));
        eprintln!("Releasing cables.");
        cables.set_count(0).unwrap();
        assert_eq!(before, listing());
        eprintln!("Non-silent left samples {heard}, leakage {leakage}");
        assert!(heard > 10000, "No stable audio returned");
        assert_eq!(leakage, 0);
    }

    #[test]
    fn removes_only_the_original_module() {
        let module = Module {
            id: 67,
            kind: "module-null-sink",
            tag: "sink_name=hypewave_cable_1_123_456_sink".into(),
        };
        let listing = "67\tmodule-null-sink\tsink_name=hypewave_cable_1_123_456_sink sink_properties='device.description=\"HYPEWave Cable 1\"' rate=48000\t\n";
        assert!(module.owns(listing));
        assert!(!module.owns(&listing.replace("456_sink", "456_sink2")));
        assert!(!module.owns(&listing.replace("456", "457")));
        assert!(!module.owns(&listing.replace("67", "68")));
        assert!(!module.owns(&listing.replace("null-sink", "remap-source")));
        assert!(!module.owns(""));
    }
}
