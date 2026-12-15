use super::*;

fn field(
    cx: &Cx,
    id: String,
    label: &str,
    value: String,
    glyph: &'static str,
    picker: Picker,
) -> Stateful<Div> {
    tap(
        cx,
        id,
        row()
            .rounded(px(8.))
            .h(px(46.))
            .px(px(10.))
            .gap(px(8.))
            .bg(rgb(VOID))
            .hover(|s| s.bg(rgb(HOVER)))
            .child(icon(glyph, 16., DIM))
            .child(
                col()
                    .flex_1()
                    .child(small(label.to_string()))
                    .child(bold(value)),
            )
            .child(icon("chevron-down", 14., DIM)),
        move |v, _, _| v.broadcast.pick(Some(picker.clone())),
    )
}

impl Mixer {
    pub(in crate::broadcast) fn open_stream_cables(&mut self) {
        let missing = self
            .broadcast
            .plan
            .choices
            .iter()
            .filter(|r| r.pair.is_none())
            .count();
        self.open(Panel::Cables);
        if let Some(c) = &self.s.cables {
            self.count = c.count.saturating_add(missing).clamp(1, 5);
        }
    }

    pub(super) fn audio_setup(&self, narrow: bool, cx: &Cx) -> Div {
        let plan = &self.broadcast.plan;
        let mut page=col().gap(px(12.)).child(heading("How should the sound get there?",
            "A cable sends a mix from HYPEWave to an app. Keep your headphones as your listening device."));
        let mut modes = row().gap(px(7.)).flex_wrap().flex_shrink_0();
        for method in Method::ALL
            .into_iter()
            .filter(|m| m.valid(plan.host, plan.goal))
        {
            modes = modes.child(action(
                cx,
                method.label(),
                "",
                method == plan.method,
                move |v, _, _| v.choose_method(method),
            ));
        }
        if plan.method != Method::Direct {
            if plan.goal == Goal::Replay {
                modes = modes.child(action(cx, "Choose music", "music-2", false, |v, _, _| {
                    v.broadcast.pick(Some(Picker::Music))
                }));
            }
            modes = modes
                .child(space())
                .child(action(cx, "Set up cables", "cable", false, |v, _, _| {
                    v.open_stream_cables()
                }))
                .child(tool(cx, "Refresh cable list", "refresh-cw", |v, _, cx| {
                    v.refresh(cx)
                }));
        }
        page = page
            .child(modes)
            .child(note(plan.explain_method()).text_color(rgb(TEXT)));
        if plan.method == Method::Direct {
            page = page.child(self.track_table());
            if plan.goal.split() {
                page=page.child(advice("Each sound needs its own source in the other app. A single desktop recording cannot be split after capture. If the app can’t capture individual sounds, choose a cable setup.",true));
            }
            return page;
        }
        let mut rows = row().items_stretch().gap(px(12.)).flex_shrink_0();
        for i in 0..plan.choices.len() {
            rows = rows.child(self.route_card(i, cx).flex_1());
        }
        page = page.child(rows);
        if let Err(error) = plan.validate(self.s.p(), &self.s.inventory) {
            let action = if plan.choices.iter().any(|c| c.pair.is_none()) {
                match &self.s.cables {
                    Some(status) if status.supported=>"Set up cables can create temporary connections. Apply the suggested count, then refresh if the device names have not appeared.",
                    _ if cfg!(target_os="macos")=>"Use an installed virtual device such as BlackHole. Or choose No cable for app-only steps.",
                    _=>"Choose Set up cables for device options, use an installed cable, or pick No cable for app-only steps.",
                }
            } else {
                ""
            };
            page = page.child(advice(format!("{error} {action}"), true));
        }
        if plan.method == Method::One && plan.goal.split() {
            page=page.child(note(if plan.goal==Goal::Edit {
                "In the next step you’ll add your physical mic in the recording app. Use two cables to keep HYPEWave mic effects."
            } else {
                "Keep your music player separate from the game. Both playing in the same browser can make them impossible to separate."
            }));
        }
        let p = self.s.p();
        let mut sources = row().gap(px(7.)).flex_wrap().flex_shrink_0();
        let mut count = 0;
        for kind in ["mic", "game", "music"] {
            if kind == "music" && plan.goal != Goal::Replay {
                continue;
            }
            if let Some((i, c)) = p
                .channels
                .iter()
                .enumerate()
                .find(|(_, c)| c.bus.kind == kind)
            {
                if !plan.choices.iter().any(|r| r.send(p, plan, c).is_some())
                    || self.channel_connected(i)
                {
                    continue;
                }
                let label = match kind {
                    "mic" => "Choose microphone",
                    "music" => "Choose music app",
                    _ => "Choose game",
                };
                sources = sources.child(action(cx, label, "plus", false, move |v, _, _| {
                    v.open(Panel::Source(i))
                }));
                count += 1;
            }
        }
        if count > 0 {
            page=page.child(note("These channels still need a source. Adding one updates your mixer immediately.")).child(sources);
        }
        if plan.goal == Goal::Replay {
            let labels = p
                .channels
                .iter()
                .filter(|c| plan.is_music(c))
                .map(|c| c.bus.name.as_str())
                .collect::<Vec<_>>();
            if !labels.is_empty() {
                page = page.child(note(format!(
                    "Left out of the replay  ·  {}",
                    labels.join("  ·  ")
                )));
            }
            if !narrow || labels.is_empty() {
                page=page.child(note("Use Choose music if the player has another name. Check for music inside game, browser and desktop audio too."));
            }
        }
        page
    }

    fn route_card(&self, i: usize, cx: &Cx) -> Div {
        let plan = &self.broadcast.plan;
        let ch = &plan.choices[i];
        let p = self.s.p();
        let name = ch.name(p, plan.goal);
        let channels = p
            .channels
            .iter()
            .filter(|c| {
                ch.send(p, plan, c).is_some_and(|s| !s.mute && s.gain > 0.)
                    && !c.bus.level.mute
                    && c.bus.level.gain > 0.
            })
            .map(|c| c.bus.name.as_str())
            .collect::<Vec<_>>();
        let mut block = card()
            .gap(px(10.))
            .child(
                row()
                    .gap(px(8.))
                    .child(tile(ch.role.kind(), 29., true))
                    .child(bold(ch.role.caption(plan.goal)).flex_1())
                    .child(small(if ch.target.is_some() {
                        "Existing mix"
                    } else {
                        "New mix"
                    })),
            )
            .child(field(
                cx,
                format!("Change mix {i}"),
                "Mix in HYPEWave",
                name,
                "sliders-horizontal",
                Picker::Mix(i),
            ))
            .child(field(
                cx,
                format!("Choose cable {i}"),
                "Send to",
                ch.pair
                    .as_ref()
                    .map_or_else(|| "Choose a cable".to_owned(), |q| q.output.name.clone()),
                "cable",
                Picker::Cable(i),
            ));
        if let Some(pair) = &ch.pair {
            block = block.child(
                row()
                    .gap(px(7.))
                    .child(icon("arrow-right", 15., PURPLE))
                    .child(
                        note(format!(
                            "In {} choose {}",
                            plan.host.name(),
                            pair.input.name
                        ))
                        .flex_1(),
                    ),
            );
            if !pair.automatic() {
                block = block.child(
                    note("Manual pair. Verify that both ends belong to the same cable.")
                        .text_color(rgb(AMBER)),
                );
            }
        }
        block = block
            .child(tap(
                cx,
                format!("Select channels {i}"),
                row()
                    .gap(px(7.))
                    .h(px(33.))
                    .rounded(px(6.))
                    .px(px(7.))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(bold(format!("Channels ({})", channels.len())).text_color(rgb(PURPLE)))
                    .child(space())
                    .child(icon("pencil", 14., PURPLE)),
                move |v, _, _| v.broadcast.pick(Some(Picker::Channels(i))),
            ))
            .child(note(if channels.is_empty() {
                "No audible routes selected".into()
            } else {
                channels.join("  ·  ")
            }));
        if ch.needs_source(&self.s, plan) {
            block = block.child(
                note("No active source is connected here yet. Choose a channel and add a source.")
                    .text_color(rgb(AMBER)),
            );
        }
        block
    }

    pub(super) fn audio_picker(&self, picker: &Picker, cx: &Cx) -> Div {
        let p = self.s.p();
        let plan = &self.broadcast.plan;
        let inv = &self.s.inventory;
        let mut page = col().gap(px(10.));
        match *picker {
            Picker::Music => {
                let detail = match (plan.host, plan.method) {
                    (Host::Meld, Method::Two) => "Choose the sounds for Music Only. In Meld, exclude that input from the replay.",
                    (_, Method::One) => "Choose the sounds to leave out of the replay mix. Add your music player separately in the streaming app.",
                    _ => "Choose the sounds to leave out of the replay. Check Channels on your live mix to include the ones viewers should hear.",
                };
                page = page.child(heading("Which channels play music?", detail))
                    .child(note("This applies to this setup only. A whole channel is excluded, so keep your mic and game on separate channels."));
                for (k, c) in p.channels.iter().enumerate() {
                    let selected = plan.is_music(c);
                    let line = row()
                        .px(px(11.))
                        .min_h(px(43.))
                        .gap(px(9.))
                        .rounded(px(8.))
                        .bg(rgb(CARD))
                        .child(tile(&c.bus.kind, 26., false))
                        .child(txt(c.bus.name.clone()).flex_1())
                        .child(small(if c.is_music() {
                            "Music channel · always excluded"
                        } else if selected {
                            "Exclude from replay"
                        } else {
                            "Use mix settings"
                        }))
                        .child(icon(
                            if selected { "circle-check" } else { "plus" },
                            16.,
                            if selected { MINT } else { DIM },
                        ));
                    if c.is_music() {
                        page = page.child(line);
                    } else {
                        let id = c.uid.clone();
                        page = page.child(tap(
                            cx,
                            format!("Mark music {k}"),
                            line.hover(|s| s.bg(rgb(HOVER))),
                            move |v, _, _| {
                                if let Some(c) = v.s.p().channels.iter().find(|c| c.uid == id) {
                                    v.broadcast.plan.toggle_music(c);
                                    v.broadcast.done = 0;
                                }
                            },
                        ));
                    }
                }
            }
            Picker::Mix(i) => {
                let c = &plan.choices[i];
                let current = c.index(p).ok().flatten();
                page = page.child(heading(
                    "Which mix should the app hear?",
                    format!(
                        "Choose a mix for {}. Your listening device stays the same.",
                        c.role.caption(plan.goal).to_lowercase()
                    ),
                ));
                for (j, m) in p.mixes.iter().enumerate() {
                    let used = plan
                        .choices
                        .iter()
                        .enumerate()
                        .any(|(k, x)| k != i && x.index(p) == Ok(Some(j)));
                    if used {
                        continue;
                    }
                    let detail = if p.listen == j && p.monitor.is_some() {
                        "You’re listening to this mix".into()
                    } else {
                        format!("{} outputs", m.devices.len())
                    };
                    page = page.child(option(
                        cx,
                        format!("Use mix {j}"),
                        m.name.clone(),
                        detail,
                        current == Some(j),
                        move |v, _, _| v.pick_mix(i, Some(j)),
                    ));
                }
                if p.mixes.len() < 5 {
                    page = page.child(option(
                        cx,
                        "Create separate mix",
                        format!("Create a new {}", c.role.name(plan.goal)),
                        "Keep existing mixes",
                        c.target.is_none(),
                        move |v, _, _| v.pick_mix(i, None),
                    ));
                } else {
                    page=page.child(advice("All five mix slots are taken. Choose an existing mix or try another connection method.",true))
                }
            }
            Picker::Channels(i) => {
                let choice = &plan.choices[i];
                page=page.child(heading(format!("What goes into {}?",choice.name(p,plan.goal)),
                    "Choose which channels to connect. Master mutes and existing levels stay in place. Review the changes before applying."));
                if choice.target.is_some() {
                    page=page.child(advice("Editing an existing mix affects everyone who hears it, including any other outputs on that mix.",true));
                }
                for (k, c) in p.channels.iter().enumerate() {
                    let send = choice.send(p, plan, c);
                    let assigned = self.channel_connected(k);
                    let permitted = choice.role.allows(plan, c);
                    let detail = if !permitted {
                        "Left out by this setup"
                    } else if !assigned {
                        "Needs a source"
                    } else if c.bus.level.mute
                        || c.bus.level.gain <= 0.
                        || send.is_some_and(|l| l.mute || l.gain <= 0.)
                    {
                        "Muted or at zero"
                    } else if send.is_some() {
                        "Included"
                    } else {
                        "Off"
                    };
                    let mut line = row()
                        .px(px(11.))
                        .h(px(43.))
                        .gap(px(9.))
                        .rounded(px(8.))
                        .bg(rgb(CARD))
                        .child(tile(&c.bus.kind, 26., false))
                        .child(txt(c.bus.name.clone()).flex_1())
                        .child(small(detail))
                        .child(icon(
                            if send.is_some() {
                                "circle-check"
                            } else {
                                "plus"
                            },
                            16.,
                            if send.is_some() { MINT } else { DIM },
                        ));
                    if permitted {
                        let uid = c.uid.clone();
                        line = line.hover(|s| s.bg(rgb(HOVER)));
                        page = page.child(tap(
                            cx,
                            format!("Include channel {k}"),
                            line,
                            move |v, _, _| {
                                v.broadcast.plan.choices[i]
                                    .edits
                                    .insert(uid.clone(), send.is_none());
                                v.broadcast.done = 0;
                            },
                        ));
                    } else {
                        page = page.child(line.opacity(0.66))
                    }
                }
            }
            Picker::Cable(i) => {
                page=page.child(heading("Choose a virtual cable","HYPEWave plays into one end. The app listens to the other like a microphone. Both ends must belong to the same cable."));
                let pairs = devices::pairs(inv);
                if pairs.is_empty() {
                    page=page.child(advice("No matched cable is visible. Connect one first, then refresh devices. You can also match an installed cable by hand.",true));
                }
                for (j, pair) in pairs.into_iter().enumerate() {
                    if let Err(reason) = plan.can_use(i, &pair, p, inv) {
                        page = page.child(card().child(bold(pair.output.name)).child(note(reason)));
                    } else {
                        page = page.child(option(
                            cx,
                            format!("Use cable {j}"),
                            pair.output.name.clone(),
                            format!("→ {}", pair.input.name),
                            plan.choices[i].pair.as_ref() == Some(&pair),
                            move |v, _, _| v.pick_pair(i, pair.clone()),
                        ));
                    }
                }
                page = page.child(
                    row()
                        .gap(px(7.))
                        .flex_wrap()
                        .child(action(cx, "Set up cables", "cable", true, |v, _, _| {
                            v.open_stream_cables()
                        }))
                        .child(action(
                            cx,
                            "Refresh devices",
                            "refresh-cw",
                            false,
                            |v, _, cx| v.refresh(cx),
                        ))
                        .child(action(
                            cx,
                            "Match by hand",
                            "link-2-off",
                            false,
                            move |v, _, _| v.broadcast.pick(Some(Picker::Output(i))),
                        )),
                );
            }
            Picker::Output(i) => {
                page=page.child(heading("Choose the playback end","Pick a virtual cable or interface loopback output. Do not use speakers, headphones or an unrelated program’s mix."));
                for (j, d) in inv.outputs.iter().enumerate() {
                    if p.monitor.as_ref().is_some_and(|m| m.id == d.id) {
                        continue;
                    }
                    let d = d.clone();
                    page = page.child(option(
                        cx,
                        format!("Cable playback {j}"),
                        d.name.clone(),
                        "Playback",
                        false,
                        move |v, _, _| v.broadcast.pick(Some(Picker::Input(i, d.clone()))),
                    ));
                }
            }
            Picker::Input(i, ref output) => {
                page=page.child(heading("Choose its recording end",format!("Find the input that receives {}. Only pick a pair you have connected. A physical microphone won’t carry this mix.",output.name)));
                let mut any = false;
                for (j, d) in inv.inputs.iter().enumerate() {
                    let pair = Pair {
                        output: output.clone(),
                        input: d.clone(),
                    };
                    if plan.can_use(i, &pair, p, inv).is_err() {
                        continue;
                    }
                    any = true;
                    page = page.child(option(
                        cx,
                        format!("Cable recording {j}"),
                        d.name.clone(),
                        "Recording",
                        false,
                        move |v, _, _| v.pick_pair(i, pair.clone()),
                    ));
                }
                if !any {
                    page=page.child(advice("No compatible input is free. Check for a cable used as a channel source, or go back and choose a different output.",true));
                }
            }
        }
        page
    }
}
