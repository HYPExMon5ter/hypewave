//! Device state belongs to the operating system. Never serialize it with a profile.
//! All endpoint access happens on a background thread after a device is selected.
use super::*;

mod wave3;
#[cfg(windows)]
mod windows;
use wave3::{Change, Snapshot};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Control {
    Input,
    Headphones,
    Monitor,
}
#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Input,
    Effects,
    Settings,
}

#[derive(Clone, Copy)]
struct Reading {
    level: f32,
    db: f32,
    muted: bool,
}
#[derive(Clone)]
struct Endpoint {
    device: Device,
    reading: Result<Reading>,
    staged: Option<f32>,
}
#[derive(Clone, Copy)]
enum EditEndpoint {
    Level(f32),
    Mute(bool),
}

#[derive(Clone, Default)]
pub(super) struct DevicePanel {
    endpoints: Vec<Endpoint>,
    wave: Option<Result<Snapshot>>,
    draft: [Option<f32>; 3],
    tab: Tab,
}
fn paired_output<'a>(mic: &Device, outputs: &'a [Device]) -> Option<&'a Device> {
    let (_, suffix) = mic.name.rsplit_once(" (")?;
    if !suffix.ends_with(')') || !suffix.to_ascii_lowercase().contains("wave:") {
        return None;
    }
    let mut candidates = outputs.iter().filter(|d| {
        d.name
            .rsplit_once(" (")
            .is_some_and(|(_, name)| name.eq_ignore_ascii_case(suffix))
            && d.id != mic.id
    });
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}
impl DevicePanel {
    fn supported(&self) -> Option<Snapshot> {
        self.wave
            .as_ref()?
            .as_ref()
            .ok()
            .copied()
            .filter(|s| s.firmware == [1, 2, 2])
    }
    fn new(mic: Device, outputs: &[Device]) -> Self {
        let headphones = paired_output(&mic, outputs).cloned();
        Self {
            endpoints: std::iter::once(mic)
                .chain(headphones)
                .map(|device| Endpoint {
                    device,
                    reading: Err("Checking device…".into()),
                    staged: None,
                })
                .collect(),
            ..Self::default()
        }
    }
    #[cfg(feature = "visual-test")]
    pub(super) fn preview(&self) -> (bool, bool, bool, bool, u8, bool, bool) {
        let s = self.wave.as_ref().unwrap().as_ref().unwrap();
        (
            s.mic_muted(),
            s.phones_muted(),
            s.clipguard(),
            s.low_cut(),
            s.dial(),
            self.tab == Tab::Effects,
            self.tab == Tab::Settings,
        )
    }
    pub(super) fn saved_level(&self, c: Control) -> f32 {
        if let Some(Ok(s)) = self.wave {
            return s.level(c);
        }
        self.endpoints
            .get(c as usize)
            .and_then(|e| e.reading.as_ref().ok())
            .map_or(0., |r| r.level)
    }
    pub(super) fn stage(&mut self, c: Control, level: f32) {
        if let Some(Ok(_)) = self.wave {
            if level.is_finite() {
                self.draft[c as usize] = Some(c.snap(level))
            }
            return;
        }
        if let Some(e) = self.endpoints.get_mut(c as usize) {
            if level.is_finite() && e.reading.is_ok() {
                e.staged = Some(level.clamp(0., 1.))
            }
        }
    }
    fn read(&mut self, simulated: bool, edit: Option<(Control, EditEndpoint)>) {
        if edit.is_none()
            && self
                .endpoints
                .first()
                .is_some_and(|e| is_wave3(&e.device.name))
        {
            self.wave = Some(if simulated {
                Ok(Snapshot::example())
            } else {
                wave3::inspect()
            });
            self.draft = [None; 3];
            if matches!(self.wave, Some(Ok(_))) {
                return;
            }
        }
        for (i, e) in self.endpoints.iter_mut().enumerate() {
            let change = edit
                .filter(|(control, _)| *control as usize == i)
                .map(|(_, op)| op);
            if edit.is_some() && change.is_none() {
                continue;
            }
            e.staged = None;
            if simulated {
                let mut r = e.reading.as_ref().copied().unwrap_or(Reading {
                    level: if i == 0 { 0.62 } else { 0.75 },
                    db: -8.,
                    muted: false,
                });
                match change {
                    Some(EditEndpoint::Level(l)) => r.level = l,
                    Some(EditEndpoint::Mute(m)) => r.muted = m,
                    None => {}
                }
                r.db = 20. * r.level.max(0.0001).log10();
                e.reading = Ok(r);
                continue;
            }
            #[cfg(windows)]
            {
                e.reading = windows::access(&e.device, i == 0, change);
            }
            #[cfg(not(windows))]
            {
                e.reading=Err("Use system sound settings for device levels. Channel levels are available in the mixer.".into());
            }
        }
    }
}
impl Mixer {
    pub(super) fn inspect_hardware(&mut self, mic: Device, cx: &mut Cx) {
        self.hardware = DevicePanel::new(mic, &self.s.inventory.outputs);
        self.open(Panel::Hardware);
        self.access_device(None, cx)
    }
    fn access_device(&mut self, edit: Option<(Control, EditEndpoint)>, cx: &mut Cx) {
        let mut state = self.hardware.clone();

        if self.s.simulated {
            self.hardware.read(true, edit);
            return;
        }
        self.work(
            "Checking audio device",
            cx,
            move |s| {
                state.read(s.simulated, edit);
                Ok(state)
            },
            |v, state, _| v.hardware = state,
        )
    }
    #[cfg(feature = "visual-test")]
    pub(super) fn preview_hardware(&mut self, name: &str) {
        let mut phones = self.s.inventory.outputs[0].clone();
        phones.id = "wave-headphones".into();
        phones.name = "Headphones (Elgato Wave:3)".into();
        self.hardware = DevicePanel::new(self.s.inventory.inputs[0].clone(), &[phones]);
        self.hardware.read(true, None);
        self.hardware.tab = match name {
            "hardware-effects" => Tab::Effects,
            "hardware-settings" => Tab::Settings,
            _ => Tab::Input,
        };
    }
    fn endpoint_controls(&self, cx: &Cx, c: Control, e: &Endpoint) -> Div {
        let (title, apply) = if c == Control::Input {
            ("Input gain", "Apply gain")
        } else {
            ("Headphone volume", "Apply volume")
        };
        let mut block = card().child(
            row()
                .justify_between()
                .child(bold(title))
                .child(small(e.device.name.clone())),
        );
        let r = match &e.reading {
            Ok(r) => r,
            Err(err) => return block.child(note(err.clone())),
        };
        let level = e.staged.unwrap_or(r.level);
        let mute = match (c, r.muted) {
            (Control::Monitor, _) => unreachable!(),
            (Control::Input, false) => "Mute mic",
            (Control::Input, true) => "Unmute mic",
            (Control::Headphones, false) => "Mute headphones",
            (Control::Headphones, true) => "Unmute headphones",
        };
        let muted = r.muted;
        block = block.child(
            row()
                .gap(px(12.))
                .child(action(
                    cx,
                    mute,
                    if muted { "volume-x" } else { "volume-2" },
                    muted,
                    move |v, _, cx| v.access_device(Some((c, EditEndpoint::Mute(!muted))), cx),
                ))
                .child(div().flex_1().child(self.slider(
                    cx,
                    Slider::Hardware(c),
                    level,
                    None,
                    muted,
                )))
                .child(bold(format!("{:.0}%", level * 100.)))
                .child(small(format!("{:.1} dB", r.db)))
                .when(e.staged.is_some(), |d| {
                    d.child(action(cx, apply, "", true, move |v, _, cx| {
                        v.access_device(Some((c, EditEndpoint::Level(level))), cx)
                    }))
                }),
        );
        block
    }
    pub(super) fn hardware_panel(&self, cx: &Cx) -> Div {
        let Some(input) = self.hardware.endpoints.first() else {
            return note("Select a connected microphone.");
        };
        let channel = self
            .s
            .p()
            .channels
            .iter()
            .position(|c| c.bus.devices.iter().any(|d| d.id == input.device.id));
        let mut title = row().gap(px(12.)).child(tile("mic", 44., false)).child(
            col()
                .flex_1()
                .child(section(input.device.name.clone()))
                .child(small(
                    channel
                        .map(|i| self.s.p().channels[i].bus.name.clone())
                        .unwrap_or_else(|| "No channel assigned".into()),
                )),
        );
        title = title.child(action(
            cx,
            if channel.is_some() {
                "Channel settings"
            } else {
                "Assign to channel"
            },
            "",
            false,
            move |v, _, _| {
                if let Some(i) = channel {
                    v.open(Panel::Channel(i, false))
                } else {
                    v.open(Panel::Source(v.selected))
                }
            },
        ));
        let mut tabs = row().gap(px(6.));
        for (tab, name) in [
            (Tab::Input, "Input & monitoring"),
            (Tab::Effects, "Effects"),
            (Tab::Settings, "Settings"),
        ] {
            tabs = tabs.child(action(
                cx,
                name,
                "",
                self.hardware.tab == tab,
                move |v, _, _| v.hardware.tab = tab,
            ));
        }
        let mut body = col().gap(px(12.)).child(title).child(tabs);
        match self.hardware.tab {
            Tab::Input => {
                body=body.child(row().justify_between().gap(px(10.)).child(note("Device controls affect all apps. Apply a level to change it. Switches take effect immediately.").flex_1())
                    .child(action(cx,"Refresh levels","refresh-cw",false,|v,_,cx|v.access_device(None,cx))));
                if let Some(Ok(s)) = self.hardware.wave {
                    body = body.child(self.wave_levels(s, cx))
                } else {
                    if let Some(Err(reason)) = &self.hardware.wave {
                        body = body.child(note(reason.clone()).text_color(rgb(AMBER)))
                    }
                    for (i, e) in self.hardware.endpoints.iter().enumerate() {
                        body = body.child(self.endpoint_controls(
                            cx,
                            if i == 0 {
                                Control::Input
                            } else {
                                Control::Headphones
                            },
                            e,
                        ));
                    }
                }
                if let Some(i) = channel {
                    body = body.child(self.sound_check(i, cx))
                }
            }
            Tab::Effects => {
                if let Some(s) = self.hardware.supported() {
                    body=body.child(card().child(bold("Hardware effects"))
                        .child(toggle(cx,"Enhanced low cut",s.low_cut(),move|v,_,cx|v.wave_edit(Change::LowCut(!s.low_cut()),cx)))
                        .child(note("Filters low frequencies on the microphone before the signal reaches any app.")));
                }
                let Some(i) = channel else {
                    return body.child(note(
                        "Assign this microphone to a channel to configure its effects.",
                    ));
                };
                let ch = &self.s.p().channels[i];
                body = body.child(
                    row()
                        .justify_between()
                        .child(section("Software effects"))
                        .child(action(cx, "Manage effects", "", true, move |v, _, _| {
                            v.open(Panel::Channel(i, true))
                        })),
                );
                let mut group = card().child(note(
                    "These effects apply to the whole channel and all its sources.",
                ));
                for (j, fx) in ch.inserts.iter().enumerate() {
                    group = group.child(
                        row()
                            .gap(px(10.))
                            .child(bold(fx.name.clone()).flex_1())
                            .child(small(if fx.active() { "On" } else { "Bypassed" }))
                            .child(
                                action(cx, "Edit", "", false, move |v, _, cx| {
                                    v.edit_effect(i, j, cx)
                                })
                                .id(("device-effect", j)),
                            ),
                    );
                }
                body = body.child(group);
            }
            Tab::Settings => {
                if let Some(Ok(s)) = self.hardware.wave {
                    let mut modes = row().gap(px(7.)).child(txt("Dial controls").flex_1());
                    for (value, label) in [(1, "Gain"), (2, "Headphones"), (3, "Mic / PC mix")] {
                        modes = modes.child(action(
                            cx,
                            label,
                            "",
                            s.dial() == value,
                            move |v, _, cx| v.wave_edit(Change::Dial(value), cx),
                        ));
                    }
                    let [a, b, c] = s.firmware;
                    body = body.child(
                        card()
                            .child(bold("Elgato Wave:3"))
                            .child(small(format!("Firmware {a}.{b}.{c}   ·   Wave API 5.3")))
                            .when(s.firmware == [1, 2, 2], |d| d.child(modes)),
                    );
                }
                let mut group = card().child(bold("Connected endpoints"));
                for e in &self.hardware.endpoints {
                    group = group.child(note(e.device.name.clone()))
                }
                body=body.child(group).child(card().child(bold("Device setup")).child(note("Change the channel name and monitor routing in HYPEWave. Use the manufacturer’s app for firmware, LED direction and gain lock.")));
            }
        }
        body
    }
}
fn is_wave3(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(lower.as_str(), "elgato wave:3" | "wave:3") || lower.ends_with("(elgato wave:3)")
}
impl Mixer {
    fn wave_edit(&mut self, change: Change, cx: &mut Cx) {
        let Some(Ok(snapshot)) = self.hardware.wave else {
            return;
        };
        let done = move |v: &mut Self, readback: Result<Snapshot>, _: &mut Cx| {
            if let Change::Level(control, _) = change {
                v.hardware.draft[control as usize] = None;
            }
            if let Err(reason) = &readback {
                v.error = reason.clone();
                v.hardware.draft = [None; 3];
                for endpoint in &mut v.hardware.endpoints {
                    endpoint.reading = Err("Refresh levels to read this device again.".into());
                }
            }
            v.hardware.wave = Some(readback);
        };
        if self.s.simulated {
            done(self, wave3::update(snapshot, change, true), cx);
            return;
        }
        self.work(
            "Updating microphone…",
            cx,
            move |s| Ok(wave3::update(snapshot, change, s.simulated)),
            done,
        )
    }
    fn wave_levels(&self, s: Snapshot, cx: &Cx) -> Div {
        let mut group = card();
        if s.firmware != [1, 2, 2] {
            return group.child(note("This firmware is read-only.")).children(
                [Control::Input, Control::Headphones, Control::Monitor]
                    .map(|c| note(format!("{c:?}   {}", c.display(s.level(c))))),
            );
        }
        for (control, label, apply) in [
            (Control::Input, "Input gain", "Apply gain"),
            (Control::Headphones, "Headphones", "Apply volume"),
            (Control::Monitor, "Mic / PC mix", "Apply mix"),
        ] {
            let pending = self.hardware.draft[control as usize];
            let value = pending.unwrap_or(s.level(control));
            let mut line = row().h(px(39.)).gap(px(10.)).child(bold(label).w(px(100.)));
            let muted = match control {
                Control::Input => s.mic_muted(),
                Control::Headphones => s.phones_muted(),
                Control::Monitor => false,
            };
            if control != Control::Monitor {
                let (id, caption) = match (control, muted) {
                    (Control::Input, false) => ("Mute mic", "Mute mic"),
                    (Control::Input, true) => ("Mute mic", "Unmute mic"),
                    (_, false) => ("Mute headphones", "Mute headphones"),
                    (_, true) => ("Mute headphones", "Unmute headphones"),
                };
                line = line.child(
                    tap(
                        cx,
                        id,
                        row()
                            .justify_center()
                            .size(px(32.))
                            .rounded(px(8.))
                            .bg(rgb(if muted { CUT } else { HEAD }))
                            .child(icon(
                                if muted { "volume-x" } else { "volume-2" },
                                16.,
                                if muted { RED } else { TEXT },
                            )),
                        move |v, _, cx| {
                            v.wave_edit(
                                if control == Control::Input {
                                    Change::MuteMic(!muted)
                                } else {
                                    Change::MutePhones(!muted)
                                },
                                cx,
                            )
                        },
                    )
                    .aria_label(caption),
                );
            } else {
                line = line.child(div().w(px(32.)))
            }
            line = line
                .child(div().flex_1().child(self.slider(
                    cx,
                    Slider::Hardware(control),
                    value,
                    None,
                    muted,
                )))
                .child(small(control.display(value)).w(px(68.)))
                .when(pending.is_some(), |d| {
                    d.child(action(cx, apply, "", true, move |v, _, cx| {
                        v.wave_edit(Change::Level(control, value), cx)
                    }))
                });
            group = group.child(line);
        }
        group.child(toggle(cx, "Clipguard", s.clipguard(), move |v, _, cx| {
            v.wave_edit(Change::Clipguard(!s.clipguard()), cx)
        }))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn device(id: &str, name: &str) -> Device {
        Device {
            id: id.into(),
            name: name.into(),
            default: false,
            game: false,
        }
    }
    #[test]
    fn ambiguous_or_virtual_outputs_never_take_headphone_controls() {
        let mic = device("a", "Mic In (Elgato Wave:3)");
        let phones = device("b", "Headphones (Elgato Wave:3)");
        let other = device("c", "Browser (Elgato Virtual Audio)");
        assert_eq!(
            paired_output(&mic, &[phones.clone(), other.clone()]),
            Some(&phones)
        );
        assert!(paired_output(&mic, &[phones.clone(), phones]).is_none());
        assert!(!is_wave3(&other.name) && !is_wave3("Elgato Wave:3 MK.2"));
        let mut panel = DevicePanel::new(mic, &[other]);
        panel.read(true, None);
        let before = panel.saved_level(Control::Input);
        panel.stage(Control::Input, 0.75);
        assert_eq!(panel.saved_level(Control::Input), before);
        assert_eq!(panel.draft[0], Some(0.75));
    }
}
