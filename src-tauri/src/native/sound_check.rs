use super::*;
use hypewave::{
    audio,
    dsp::{Frame, FRAMES, RATE},
    engine::SoundCheck,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Default)]
pub struct Check {
    capture: Option<SoundCheck>,
    started: Option<Instant>,
    take: Arc<[Frame]>,
    bars: Vec<f32>,
    playing: Option<Arc<AtomicBool>>,
    output: Option<Device>,
    picker: bool,
}
impl Drop for Check {
    fn drop(&mut self) {
        if let Some(tap) = self.capture.take() {
            let _ = tap.finish();
        }
        if let Some(cancel) = self.playing.take() {
            cancel.store(true, Ordering::Release)
        }
    }
}
impl Check {
    fn finish(&mut self) -> Result<()> {
        self.started = None;
        if let Some(tap) = self.capture.take() {
            let samples = tap.finish()?;
            if samples.is_empty() {
                return Err("No samples received. Check the source and try again.".into());
            }
            self.bars = samples
                .chunks(samples.len().div_ceil(40))
                .map(|frames| frames.iter().flatten().fold(0f32, |v, s| v.max(s.abs())))
                .collect();
            self.take = Arc::from(samples);
        }
        Ok(())
    }
    pub fn recording(&self) -> bool {
        self.capture.is_some()
    }
}

fn play(
    id: String,
    blocks: impl Iterator<Item = hypewave::dsp::Block>,
    gain: f32,
    cancel: &AtomicBool,
) -> Result<()> {
    let health = audio::Health::default();
    let (mut feed, _stream) = audio::output(&audio::Devices::default(), &id, &health)?;
    let mut due = Instant::now();
    for block in blocks {
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        if health.failed.load(Ordering::Acquire) {
            return Err("The preview output disconnected.".into());
        }
        feed.write(
            block
                .iter()
                .map(|f| [(f[0] * gain).clamp(-1., 1.), (f[1] * gain).clamp(-1., 1.)]),
        );
        due += Duration::from_micros(block.len() as u64 * 1_000_000 / RATE as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
    std::thread::sleep(Duration::from_millis(80));
    Ok(())
}

impl Mixer {
    pub fn check_tick(&mut self, cx: &mut Cx) {
        if let Some(tap) = &self.check.capture {
            if !tap.recording()
                || self
                    .check
                    .started
                    .is_some_and(|s| s.elapsed() >= Duration::from_secs(11))
            {
                let result = self.check.finish();
                self.toast(result);
            }
            cx.notify()
        }
    }
    fn record_take(&mut self, i: usize, mix: bool) -> Result<()> {
        if self.check.recording() {
            return self.check.finish();
        }
        if self.s.simulated {
            return Err("Recording requires a live source.".into());
        }
        let tap = self.s.sound_check()?;
        let output = self.check.output.take();
        self.check = Check::default();
        self.check.output = output;
        if mix {
            tap.start_mix(i)?;
        } else {
            tap.start(i)?;
        }
        self.check.capture = Some(tap);
        self.check.started = Some(Instant::now());
        Ok(())
    }
    fn play_take(&mut self, cx: &mut Cx) {
        self.monitor_preview(None, cx);
    }
    pub fn is_previewing(&self) -> bool {
        self.check.playing.is_some()
    }
    pub fn monitor_preview(&mut self, pad: Option<hypewave::board::Clip>, cx: &mut Cx) {
        if let Some(stop) = self.check.playing.take() {
            stop.store(true, Ordering::Release);
            return;
        }
        if self.s.simulated || (pad.is_none() && self.check.take.is_empty()) {
            return;
        }
        let Some(dst) = self.check.output.as_ref().or(self.s.p().monitor.as_ref()) else {
            if pad.is_some() {
                self.error = "Choose a listening device in Mixer first.".into()
            } else {
                self.check.picker = true;
            }
            return;
        };
        let id = dst.id.clone();
        if self.page == Page::Broadcast && pad.is_none() && !self.preview_destination(dst) {
            self.check.picker = true;
            self.error =
                "Choose headphones for playback to keep the test out of your stream.".into();
            return;
        }
        let output = self.s.p().device_level(&id);
        if output.mute || output.gain == 0. {
            self.error = "The selected playback device is muted or at zero volume.".into();
            return;
        }
        self.error.clear();
        let master = self.s.bank.settings.gain();
        let token = Arc::new(AtomicBool::new(false));
        self.check.playing = Some(token.clone());
        let cancel = token.clone();
        let take = self.check.take.clone();
        let job = background(cx, move || {
            if let Some(clip) = pad {
                play(id, clip.preview(master)?, output.gain, &cancel)
            } else {
                let blocks = take.as_chunks::<FRAMES>().0.iter().copied();
                play(id, blocks, output.gain, &cancel)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.check
                    .playing
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(&token, t))
                {
                    v.check.playing = None;
                    v.toast(result);
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub fn sound_check(&self, i: usize, cx: &Cx) -> Div {
        self.check_controls(i, false, cx)
    }
    pub fn mix_check(&self, i: usize, cx: &Cx) -> Div {
        self.check_controls(i, true, cx)
    }
    fn check_controls(&self, i: usize, mix: bool, cx: &Cx) -> Div {
        let recording = self.check.recording();
        let playing = self.check.playing.is_some();
        let duration = self
            .check
            .started
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(self.check.take.len() as f32 / RATE as f32);
        let selected = self
            .check
            .output
            .as_ref()
            .or(self.s.p().monitor.as_ref())
            .filter(|d| !mix || self.preview_destination(d));
        let mut body = card()
            .child(
                row()
                    .child(bold(if mix {
                        "Listen to this mix"
                    } else {
                        "Sound Check"
                    }))
                    .child(space())
                    .child(small(format!("{duration:.1} / 10 s"))),
            )
            .child(
                row()
                    .gap(px(7.))
                    .child(
                        action(
                            cx,
                            if recording {
                                "Stop"
                            } else if mix {
                                "Record test"
                            } else {
                                "Rec"
                            },
                            if recording { "square" } else { "mic" },
                            false,
                            move |v, _, _| {
                                v.error.clear();
                                let result = v.record_take(i, mix);
                                v.toast(result)
                            },
                        )
                        .text_color(rgb(RED)),
                    )
                    .child(
                        row()
                            .gap(px(2.))
                            .flex_1()
                            .min_w_0()
                            .justify_center()
                            .overflow_hidden()
                            .children((0..40).map(|k| {
                                let peak = self.check.bars.get(k).copied().unwrap_or(0.);
                                let filled = recording && (k as f32) < duration * 4.;
                                div()
                                    .w(px(3.))
                                    .h(px(if filled {
                                        15.
                                    } else {
                                        3. + 23. * peak.min(1.).sqrt()
                                    }))
                                    .rounded_full()
                                    .bg(rgb(if filled {
                                        RED
                                    } else if peak > 0. {
                                        MINT
                                    } else {
                                        MUTED
                                    }))
                            })),
                    )
                    .when(!self.check.take.is_empty(), |d| {
                        d.child(tool(
                            cx,
                            "Play back recording",
                            if playing { "square" } else { "play" },
                            |v, _, cx| v.play_take(cx),
                        ))
                        .child(tool(
                            cx,
                            "Discard recording",
                            "trash-2",
                            |v, _, _| v.check = Check::default(),
                        ))
                    }),
            )
            .child(tap(
                cx,
                "Sound Check output",
                row()
                    .h(px(29.))
                    .gap(px(7.))
                    .child(icon("headphones", 14., TEXT))
                    .child(
                        small(
                            selected
                                .map_or("Choose playback device", |d| d.name.as_str())
                                .to_owned(),
                        )
                        .flex_1(),
                    )
                    .child(icon("chevron-down", 14., DIM)),
                |v, _, _| v.check.picker = !v.check.picker,
            ));
        if self.check.picker {
            for (k, d) in self.s.inventory.outputs.iter().enumerate() {
                if mix && !self.preview_destination(d) {
                    continue;
                }
                let dev = d.clone();
                body = body.child(option(
                    cx,
                    format!("check-output-{k}"),
                    d.name.clone(),
                    "",
                    Some(d) == selected,
                    move |v, _, _| {
                        v.check.output = Some(dev.clone());
                        v.check.picker = false;
                    },
                ));
            }
        }
        if mix && !self.check.take.is_empty() && self.check.bars.iter().all(|peak| *peak < 0.0001) {
            body = body.child(
                note("This test was silent. Check your channel, mix volume and assigned sources.")
                    .text_color(rgb(AMBER)),
            );
        }
        body
    }
}
