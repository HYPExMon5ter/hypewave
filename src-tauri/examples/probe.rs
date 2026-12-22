//! Opt-in smoke test. Only ever captures the renderer started by this process.
//! The default mode is offline. Use --own-process to exercise real app capture.
use hypewave::audio::{self, Devices, Health};
use hypewave::dsp::{Level, Levels, Mixer, Strip, FRAMES, RATE};
use hypewave::engine::{Input, Plan, Session};
use std::{
    process::Command,
    thread,
    time::{Duration, Instant},
};

fn settings(n: usize, m: usize) -> Levels {
    let one = Level {
        gain: 1.,
        mute: false,
    };
    Levels {
        masters: vec![one; m],
        channels: vec![
            Strip {
                ducking: [None; 5],
                level: one,
                sends: vec![Some(one); m],
                effects: Default::default()
            };
            n
        ],
    }
}
fn benchmark(extended: bool) {
    let mut cases = vec![
        (7, 4, false, 7),
        (7, 4, true, 7),
        (8, 5, true, 8),
        (32, 5, true, 32),
    ];
    let mut header =
        "channels,mixes,all_builtin_fx,blocks,mean_us,p50_us,p95_us,p99_us,over_5ms".to_owned();
    if extended {
        // Let previously sounding channels decay until the state has settled.
        // A short scan of fresh zeroes misses the cost of residual filter state.
        cases.extend([(7, 4, false, 1), (7, 4, true, 0), (32, 5, true, 0)]);
        header.push_str(",active");
    }
    println!("{header}");
    for (channels, mixes, effects, active) in cases {
        let mut mixer = Mixer::new(channels, mixes);
        let mut levels = settings(channels, mixes);
        if effects {
            for c in &mut levels.channels {
                c.effects.compressor = true;
                c.effects.gate = Some(-40.);
                c.effects.high_pass = true;
                c.effects.bass = 2.;
                c.effects.treble = -1.;
            }
        }
        let sample = std::array::from_fn::<_, FRAMES, _>(|i| [(i as f32 * 0.07).cos() * 0.2; 2]);
        let mut blocks = vec![sample; channels];
        let n = if active == channels { 10000 } else { 2000 };
        let warmup = if active == channels { 500 } else { 2000 };
        let mut samples = Vec::with_capacity(n);
        for i in 0..n + warmup {
            if i == 0 {
                blocks.fill(sample)
            } else {
                blocks[..active].fill(sample);
                blocks[active..].fill(hypewave::dsp::SILENCE);
            }
            let started = Instant::now();
            mixer.render(std::hint::black_box(&mut blocks), &levels);
            std::hint::black_box(&mixer.outputs);
            if i >= warmup {
                samples.push(started.elapsed().as_secs_f64() * 1e6)
            }
        }
        samples.sort_unstable_by(f64::total_cmp);
        let mean = samples.iter().sum::<f64>() / n as f64;
        let p = |percent: usize| samples[percent * n / 100 - 1];
        println!(
            "{channels},{mixes},{effects},{n},{mean:.2},{:.2},{:.2},{:.2},{}{}",
            p(50),
            p(95),
            p(99),
            samples.iter().filter(|&&x| x > 5000.).count(),
            if extended {
                format!(",{active}")
            } else {
                String::new()
            }
        );
    }
}

fn render() -> Result<(), String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let d = cpal::default_host()
        .default_output_device()
        .ok_or("No default output")?;
    let id = d.id().map_err(|e| e.to_string())?.to_string();
    let (mut feed, _stream) = audio::output(&Devices::default(), &id, &Health::default())?;
    let mut phase = 0f32;
    let end = Instant::now() + Duration::from_secs(15);
    let mut next = Instant::now();
    while Instant::now() < end {
        for _ in 0..FRAMES {
            feed.push([phase.sin() * 0.000001, 0.]);
            phase = (phase + 997. * std::f32::consts::TAU / RATE as f32) % std::f32::consts::TAU;
        }
        next += Duration::from_millis(5);
        thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    Ok(())
}
fn own_process(child: &mut std::process::Child) -> Result<(), String> {
    let pid = child.id();
    let prefix = format!("app:{pid}:");
    let mut id = None;
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(100));
        if let Some(d) = hypewave::apps::list()?
            .iter()
            .find(|a| a.id.starts_with(&prefix))
        {
            id = Some(d.id.clone());
            break;
        }
    }
    let id = id.ok_or("Child did not appear in the audio session list")?;
    println!("Own renderer discovered.");
    let mut levels = settings(1, 2);
    levels.channels[0].sends[1] = None;
    let mut plan = Plan {
        inputs: vec![Input {
            sources: vec![],
            plugin: None,
            inserts: vec![],
        }],
        outputs: vec![vec![]; 2],
        levels,
    };
    for automatic in [true, false] {
        if !automatic {
            plan.inputs[0].sources.push(id.clone());
            // A second source is connected only after the isolation check.
            // Both destinations are meter-only for the whole probe.
            plan.inputs.push(Input {
                sources: vec!["tone".into()],
                plugin: None,
                inserts: vec![],
            });
            let mut aux = plan.levels.channels[0].clone();
            aux.sends.fill(None);
            plan.levels.channels.push(aux);
        }
        let started = Instant::now();
        let session = Session::start(plan.clone())?;
        if automatic {
            session.sync_apps(vec![vec![id.clone()]])?;
        }
        let mut seen = 0;
        let mut peak = 0f32;
        let mut dropped = 0;
        let mut underruns = 0;
        // Measure activation separately from sustained playback. An idle
        // Linux server can take an entire sink period to leave suspension.
        let mut activation = None;
        let mut windows = 0;
        while windows < 24 {
            thread::sleep(Duration::from_millis(75));
            if activation.is_none() && started.elapsed() > Duration::from_secs(3) {
                return Err("App did not deliver its first audio within three seconds".into());
            }
            let state = session.status();
            if let Some(e) = state.fault {
                return Err(e);
            }
            if let Some(e) = state.app_faults.first() {
                return Err(e.clone());
            }
            if state.peaks.mixes.len() < 2 {
                continue;
            }
            let [left, right] = state.peaks.mixes[0];
            if state.peaks.mixes[1] != [0.; 2] || right > 2e-7 || left > 2e-6 {
                return Err("Unexpected stereo or mix leakage".into());
            }
            if left > 2e-8 {
                seen += 1;
                activation.get_or_insert(started.elapsed().as_millis());
            }
            if activation.is_some() {
                windows += 1
            }
            peak = peak.max(left);
            if state.dropped != dropped || state.underruns != underruns {
                eprintln!("automatic={automatic}, buffer change at {} ms in window {windows} ({} dropped, {} underruns)",started.elapsed().as_millis(),state.dropped,state.underruns);
            }
            dropped = state.dropped;
            underruns = state.underruns;
        }
        println!(
            "automatic={automatic}, first signal by {} ms, signal in {seen}/24 windows, peak {peak:.9}, dropped {dropped}, underruns {underruns}",activation.unwrap()
        );
        if seen < 23 {
            return Err("Audio signal was not continuous".into());
        }
        if automatic {
            session.sync_apps(vec![vec![]])?;
            thread::sleep(Duration::from_millis(50));
            session.status();
            thread::sleep(Duration::from_millis(100));
            let status = session.status();
            if !status.running || status.peaks.mixes[0] != [0.; 2] {
                return Err("Disconnect failed".into());
            }
        } else {
            plan.levels.channels[1].sends[1] = Some(plan.levels.channels[0].level);
            session.update(plan.levels.clone())?;
            child.kill().map_err(|e| e.to_string())?;
            child.wait().map_err(|e| e.to_string())?;
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                thread::sleep(Duration::from_millis(50));
                let status = session.status();
                if !status.running {
                    return Err("App exit stopped an unrelated source".into());
                }
                if !status.device_faults.is_empty() {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err("The closed process was not reported".into());
                }
            }
            for _ in 0..10 {
                thread::sleep(Duration::from_millis(60));
                let status = session.status();
                if !status.running
                    || status.peaks.mixes[0] != [0.; 2]
                    || status.peaks.mixes[1][0] < 0.035
                {
                    return Err("Audio leaked or stopped after the renderer exited".into());
                }
            }
            println!("Renderer exit reported. Its mix was silent and the independent tone stayed active for 10/10 checks.");
        }
        drop(session);
    }
    Ok(())
}

fn main() -> Result<(), String> {
    match std::env::args().nth(1).as_deref() {
        Some("--renderer") => render(),
        Some("--wave-preview") => {
            let file = hypewave::wave::installed().ok_or("Wave Link 3 settings not found")?;
            let (report, pads) = hypewave::wave::read(&file, true)?;
            let count = |field: &str| {
                report
                    .channels
                    .iter()
                    .flat_map(|c| c[field].as_array().unwrap())
                    .count()
            };
            let fx = report
                .channels
                .iter()
                .flat_map(|c| c["inserts"].as_array().unwrap())
                .filter(|p| p["reason"].is_null() && !p["state"].is_null())
                .count();
            println!("{} channels, {} mixes, {} app assignments, {} plugins ({} local VST3 matches with component state), {} pads, {} warnings",report.channels.len(),report.mixes.len(),count("apps"),count("inserts"),fx,pads.map_or(0,|b|b.clips().len()),report.warnings.len());
            Ok(())
        }
        Some("--own-process") => {
            let devices = serde_json::to_value(audio::inventory()).unwrap();
            for k in ["inputs", "outputs", "apps", "warnings"] {
                println!("{} {}", devices[k].as_array().unwrap().len(), k);
            }
            // Unix app catalogs group processes that share an executable.
            // Give this test renderer its own identity, just like a real player.
            let exe = std::env::current_exe().unwrap();
            #[cfg(target_os = "linux")]
            let sandbox = tempfile::tempdir().map_err(|e| e.to_string())?;
            #[cfg(target_os = "linux")]
            let exe = {
                let copy = sandbox.path().join("hypewave-tone");
                std::fs::copy(exe, &copy).map_err(|e| e.to_string())?;
                copy
            };
            let mut child = Command::new(exe)
                .arg("--renderer")
                .spawn()
                .map_err(|e| e.to_string())?;
            let result = own_process(&mut child);
            if matches!(child.try_wait(), Ok(None)) {
                let _ = child.kill();
                let _ = child.wait();
            }
            result
        }
        mode @ (None | Some("--extended")) => {
            benchmark(mode.is_some());
            Ok(())
        }
        _ => Err(
            "Use no arguments or --extended for offline DSP, or --own-process for capture".into(),
        ),
    }
}
