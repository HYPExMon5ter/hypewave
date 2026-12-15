use super::*;
#[derive(Default)]
pub struct Tutorial {
    topic: usize,
    done: u32,
}
const THEMES: [(&str, &str, Layout); 4] = [
    (
        "Everyday & calls",
        "Headphones and a separate mic + soundboard mix for calls.",
        Layout::Everyday,
    ),
    (
        "Stream & replay",
        "Separate Personal, Live and VOD mixes. Leave music out of replays.",
        Layout::Stream,
    ),
    (
        "Soundboard",
        "One channel with separate listening and call outputs.",
        Layout::Board,
    ),
    (
        "Full mixer",
        "Seven channels with Personal, Discord, Stream and Chat mixes.",
        Layout::Default,
    ),
];
impl Mixer {
    pub fn begin_setup(&mut self) {
        self.wizard = Wizard::default();
        self.open(Panel::Wizard)
    }
    pub fn use_layout(&mut self, mut next: Profile, cx: &mut Cx) {
        next.overlap = self.s.p().overlap;
        self.work(
            "Applying mixer…",
            cx,
            move |s| s.replace(next),
            |v, _, _| {
                v.wizard = Wizard::default();
                v.navigate(Page::Mixer);
                v.changed();
                v.info =
                    "Mixer updated. Restore the previous mixer from Settings during this session."
                        .into()
            },
        )
    }
    pub fn setup(&self, cx: &Cx) -> Div {
        let mut body = col().gap(px(10.));
        let setup = &self.wizard;
        let Some(layout) = setup.layout else {
            body = body
                .child(section("1 of 3   ·   What would you like to do?"))
                .child(note(
                    "Pick a starting layout. You can change any connection later. Skip to keep the current mixer.",
                ));
            for (title, description, choice) in THEMES {
                body = body.child(option(
                    cx,
                    title,
                    title,
                    description,
                    false,
                    move |v, _, _| {
                        v.wizard = Wizard {
                            layout: Some(choice),
                            draft: Profile::new(choice),
                            ..Default::default()
                        }
                    },
                ))
            }
            return body
                .child(action(
                    cx,
                    "Connect a streaming or recording app",
                    "radio",
                    true,
                    |v, _, _| v.open_broadcast(),
                ))
                .child(action(
                    cx,
                    "Import an existing setup",
                    "folder-open",
                    false,
                    |v, _, _| v.open(Panel::Files),
                ));
        };
        let p = &setup.draft;
        if setup.review {
            body = body
                .child(section("3 of 3   ·   Review your mixer"))
                .child(note(
                    "Applying replaces your mixer and auto-detect rules. Your soundboard stays in place. You can restore the previous mixer from Settings during this session.",
                ));
            for (j, m) in p.mixes.iter().enumerate() {
                let sources = p
                    .channels
                    .iter()
                    .filter(|c| c.sends[j].is_some())
                    .map(|c| c.bus.name.clone())
                    .collect::<Vec<_>>();
                let outputs = p.outputs(j).map(|d| d.name.clone()).collect::<Vec<_>>();
                body = body.child(
                    card()
                        .child(
                            row()
                                .gap(px(8.))
                                .child(tile(&m.kind, 29., true))
                                .child(bold(m.name.clone())),
                        )
                        .child(note(sources.join("  ·  ")))
                        .child(note(if outputs.is_empty() {
                            "No output yet · add one from the mix header.".into()
                        } else {
                            outputs.join(", ")
                        })),
                )
            }
            return body.child(
                row()
                    .gap(px(8.))
                    .child(action(
                        cx,
                        "Change connections",
                        "chevron-left",
                        false,
                        |v, _, _| v.wizard.review = false,
                    ))
                    .child(space())
                    .child(action(cx, "Apply mixer", "check", true, |v, _, cx| {
                        v.use_layout(v.wizard.draft.clone(), cx)
                    })),
            );
        }
        let inv = &self.s.inventory;
        let mut steps = vec![("Listen on headphones".to_string(), true, 0, &inv.outputs)];
        for (i, c) in p.channels.iter().enumerate() {
            let kind = c.bus.kind.as_str();
            if kind == "mic" {
                steps.push(("Choose your microphone".into(), false, i, &inv.inputs))
            } else if matches!(kind, "game" | "music" | "chat" | "browser") {
                steps.push((
                    format!("Connect a running app to {}", c.bus.name),
                    false,
                    i,
                    &inv.apps,
                ))
            }
        }
        for (j, m) in p.mixes.iter().enumerate().skip(1) {
            steps.push((
                format!("Choose an output for {}", m.name),
                true,
                j,
                &inv.outputs,
            ))
        }
        let count = steps.len();
        let (name, out, i, devices) = steps[setup.app.min(count - 1)].clone();
        let selected = if out && i == 0 {
            p.monitor.as_ref()
        } else {
            p.bus(out, i).devices.first()
        };
        let advance = move |v: &mut Mixer| {
            if v.wizard.app + 1 == count {
                v.wizard.review = true
            } else {
                v.wizard.app += 1
            }
        };
        body = body
            .child(section(format!(
                "2 of 3   ·   Connect devices    {}/{}",
                setup.app + 1,
                count
            )))
            .child(
                row()
                    .child(bold(name).text_size(px(16.)))
                    .child(space())
                    .child(tool(cx, "Scan devices", "refresh-cw", |v, _, cx| v.refresh(cx))),
            )
            .child(note(if out && i > 0 {
                "Use a separate virtual cable for each mix you want to send to another app. You can add one later."
            } else if out {
                "Select a playback device. Microphone monitoring starts off to avoid feedback."
            } else if i == 0 {
                "Choose a mic input or skip to set this up later."
            } else {
                "Start the app, play some audio and refresh if you don’t see it here."
            }))
            .child(
                row()
                    .gap(px(6.))
                    .child(action(cx, "Previous", "chevron-left", false, |v, _, _| {
                        if v.wizard.app == 0 {
                            v.wizard.layout = None
                        } else {
                            v.wizard.app -= 1
                        }
                    }))
                    .child(space())
                    .child(action(
                        cx,
                        "Skip this step",
                        "chevron-right",
                        false,
                        move |v, _, _| advance(v),
                    ))
                    .child(action(cx, "Review now", "check", true, |v, _, _| {
                        v.wizard.review = true
                    })),
            );
        for d in devices {
            let is_selected = selected.is_some_and(|a| a.id == d.id);
            let used = if out {
                (0..p.mixes.len()).any(|k| p.outputs(k).any(|a| a.id == d.id))
            } else {
                p.sources().any(|a| a.id == d.id)
            };
            if used && !is_selected {
                continue;
            }
            let dev = d.clone();
            body = body.child(option(
                cx,
                format!("Setup {}", d.id),
                d.name.clone(),
                if d.default { "System default" } else { "" },
                is_selected,
                move |v, _, _| {
                    let p = &mut v.wizard.draft;
                    if out && i == 0 {
                        p.monitor = Some(dev.clone())
                    } else {
                        p.bus_mut(out, i).devices = vec![dev.clone()]
                    }
                    advance(v)
                },
            ));
        }
        if devices.is_empty() {
            body = body.child(note("No available devices or apps found."))
        }
        if selected.is_some() {
            body = body.child(action(cx, "Clear selection", "x", false, move |v, _, _| {
                let p = &mut v.wizard.draft;
                if out && i == 0 {
                    p.monitor = None
                } else {
                    p.bus_mut(out, i).devices.clear()
                }
            }))
        }
        if layout == Layout::Stream {
            body = body.child(note(
                "Only the live mix includes music. Keep the game and music in separate apps.",
            ))
        }
        body
    }
    pub fn flow(&self, cx: &Cx) -> Stateful<Div> {
        self.flow_map(cx)
    }
}
impl Mixer {
    pub fn guides(&self, cx: &Cx) -> Stateful<Div> {
        let t = &self.tutorial;
        let mut content = col()
            .id("guides")
            .overflow_y_scroll()
            .flex_1()
            .px(px(20.))
            .pb(px(20.))
            .gap(px(13.));
        let mut tabs = row().gap(px(7.)).flex_wrap().flex_shrink_0();
        for (k, label) in ["Getting started", "Calls", "Soundboard"]
            .into_iter()
            .enumerate()
        {
            tabs = tabs.child(action(cx, label, "", t.topic == k, move |v, _, _| {
                v.tutorial.topic = k;
                v.tutorial.done = 0
            }))
        }
        content = content.child(tabs.child(action(
            cx,
            "Stream, record & Twitch VOD",
            "radio",
            false,
            |v, _, _| v.open_broadcast(),
        )));
        let steps = match t.topic {
            0 => vec![
                (
                    "Choose a layout",
                    "Open setup for a guided start or keep your mixer. Setup only changes routing when you apply your choices.",
                ),
                (
                    "Connect headphones",
                    "In Mixer, choose Personal Mix in Listening to. Select your headphones in the device menu beside it.",
                ),
                (
                    "Add a source",
                    "Choose Add source, select a channel, then choose a microphone or running app. Play audio and check the green meters.",
                ),
                (
                    "Choose who hears it",
                    "Click an empty cell to connect that channel to a mix. Drag its fader to set the level. The speaker button mutes just that route. Use headphones before monitoring your own microphone.",
                ),
            ],
            1 => vec![
                (
                    "Connect a call output",
                    "Choose a virtual cable’s playback side in your Discord or Call mix. You can set up cables in Virtual devices.",
                ),
                (
                    "Add your voice",
                    "Add a microphone to its channel and connect it to the call mix. Keep the voice chat channel out of that mix so callers never hear themselves.",
                ),
                (
                    "Select a microphone in your call app",
                    "In Discord, open Voice & Video and select the recording side of the same cable as Input Device. Use your headphones for output.",
                ),
                (
                    "Make a test call",
                    "Check the mix meter while speaking. Confirm that muting the mic route silences your voice without changing the other mixes.",
                ),
            ],
            2 => vec![
                (
                    "Add pads",
                    "In Soundboard, add local WAV, MP3, FLAC or Ogg files. Click a pad or press 1–9 on that page.",
                ),
                (
                    "Send sounds to a mix",
                    "The SFX channel carries the soundboard. Click a cell to include it in headphones, a call, or a stream. Set each level separately.",
                ),
                (
                    "Share your board",
                    "Open Import or export and choose Soundboard. Your friend can add the sounds from the file without changing their mixer.",
                ),
            ],
            _ => vec![],
        };
        for (k, (title, detail)) in steps.into_iter().enumerate() {
            let done = t.done & (1 << k) != 0;
            content = content.child(tap(
                cx,
                format!("Step {k}"),
                card().hover(|d| d.bg(rgb(HEAD))).child(
                    row()
                        .gap(px(12.))
                        .items_start()
                        .child(
                            row()
                                .size(px(30.))
                                .flex_shrink_0()
                                .justify_center()
                                .rounded_full()
                                .bg(rgb(if done { MINT } else { HOVER }))
                                .text_color(rgb(if done { INK } else { PURPLE }))
                                .child(bold(if done {
                                    "✓".into()
                                } else {
                                    (k + 1).to_string()
                                })),
                        )
                        .child(
                            col()
                                .flex_1()
                                .gap(px(5.))
                                .child(bold(title))
                                .child(note(detail)),
                        ),
                ),
                move |v, _, _| v.tutorial.done ^= 1 << k,
            ))
        }
        content.child(
            row()
                .gap(px(8.))
                .flex_shrink_0()
                .child(action(
                    cx,
                    "Open setup",
                    "sliders-horizontal",
                    true,
                    |v, _, _| v.begin_setup(),
                ))
                .child(action(cx, "Virtual devices", "cable", false, |v, _, _| {
                    v.open(Panel::Cables)
                }))
                .child(action(
                    cx,
                    "Go to mixer",
                    "arrow-right",
                    false,
                    |v, _, _| v.navigate(Page::Mixer),
                )),
        )
    }
}
