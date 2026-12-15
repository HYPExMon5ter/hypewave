use super::*;
use gpui::Focusable;

/// Avoid showing the preset's old display string while dragging a new value.
fn parameter_label(
    param: &Value,
    value: f64,
    pending: Option<f64>,
    applied: Option<f64>,
) -> String {
    let display = match pending {
        None => param["display"].as_str(),
        Some(_) if pending == applied => param["appliedDisplay"].as_str(),
        _ => None,
    };
    if let Some(label) = display.filter(|label| !label.is_empty()) {
        return label.to_owned();
    }
    let steps = param["steps"].as_u64().unwrap_or_default();
    if steps > 0 {
        let index = (value * steps as f64).round() as usize;
        if let Some(label) = param["choices"].get(index).and_then(Value::as_str) {
            return label.to_owned();
        }
        if steps == 1 {
            return if index == 0 { "Off" } else { "On" }.to_owned();
        }
    }
    format!("{:.1}%", value * 100.)
}

impl Mixer {
    pub fn dialog(&self, panel: Panel, w: &Window, cx: &Cx) -> Div {
        let p = self.s.p();
        let title = match panel {
            Panel::Hardware => "Audio device",
            Panel::Channel(i, _) => p.channels[i].bus.name.as_str(),
            Panel::Mix(i) => p.mixes[i].name.as_str(),
            Panel::Remove(out, _) => {
                if out {
                    "Remove mix?"
                } else {
                    "Remove channel?"
                }
            }
            Panel::Source(_) => "Add source",
            Panel::NewSource => "Choose a channel",
            Panel::Plugins(_) => "Audio plugins",
            Panel::Parameters(_, _) => "Plugin parameters",
            Panel::Ducking(..) => "Ducking",
            Panel::Settings => "Settings",
            Panel::Log => "Audio session log",
            Panel::Licenses => "Third-party notices",
            Panel::Auto => "Auto-detect",
            Panel::Reset => "Restore the default workspace?",
            Panel::Cables => "Virtual devices",
            Panel::Files => "Import or export",
            Panel::Preview => "Review import",
            Panel::Offer => "Bring over your Wave Link setup",
            Panel::Wizard => "Set up HYPEWave",
            Panel::ConfirmPad(_) => "Remove sound?",
            Panel::DeleteBackup(_) => "Delete this backup?",
        };
        let body = match panel {
            Panel::Hardware => self.hardware_panel(cx),
            Panel::Channel(i, fx) => self.channel_editor(i, fx, cx),
            Panel::Mix(i) => self.mix_editor(i, cx),
            Panel::Source(i) => self.source_editor(i, cx),
            Panel::Remove(out, i) => self.remove_dialog(out, i, cx),
            Panel::NewSource => col()
                .gap(px(6.))
                .child(note(
                    "Choose a channel for a microphone, an app, or the soundboard.",
                ))
                .children(p.channels.iter().enumerate().map(|(i, c)| {
                    option(
                        cx,
                        format!("Channel {i}"),
                        c.bus.name.clone(),
                        format!("{} sources", c.bus.devices.len()),
                        false,
                        move |v, _, _| v.open(Panel::Source(i)),
                    )
                }))
                .child(action(cx, "Create channel", "plus", false, |v, _, cx| {
                    v.add_bus(false, cx)
                })),
            Panel::Plugins(i) => self.plugins(i, cx),
            Panel::Parameters(i, j) => self.parameters(i, j, cx),
            Panel::Ducking(i,j) => self.ducking(i,j,cx),
            Panel::Settings => self.settings(cx),
            Panel::Log => self.session_log(cx),
            Panel::Licenses => col().gap(px(12.)).child(section("GPUI")).child(note(include_str!("LICENSE-GPUI"))).child(section("Lucide")).child(note(include_str!("LICENSE-LUCIDE"))).child(section("VST3 Host")).child(note(include_str!("../../vendor/vst3-host/LICENSE"))),
            Panel::DeleteBackup(k) => self.delete_backup(k,cx),
            Panel::Auto => self.auto_panel(cx),
            Panel::Cables => self.cable_panel(cx),
            Panel::Wizard => self.setup(cx),
            Panel::Reset => col()
                .gap(px(12.))
                .child(note(
                    "Replace your channels, mixes and automatic routing rules? Your soundboard and permissions stay the same.",
                ))
                .child(action(
                    cx,
                    "Restore default workspace",
                    "undo-2",
                    true,
                    |v, _, cx| v.use_layout(Profile::default(), cx),
                )),
            Panel::ConfirmPad(id) => col()
                .gap(px(12.))
                .child(note(
                    "The sound will be removed from this board. The original file stays on disk.",
                ))
                .child(action(cx, "Remove sound", "trash-2", true, move |v, _, cx| {
                    v.remove_pad(id, cx)
                })),
            _ => self.file_panel(panel, cx),
        };
        let h = f32::from(w.viewport_size().height);
        let mut sheet = col()
            .w(px(
                if matches!(
                    panel,
                    Panel::Channel(_, true) | Panel::Settings | Panel::Hardware
                ) {
                    862f32.min(f32::from(w.viewport_size().width) - 32.)
                } else if matches!(panel, Panel::Channel(..) | Panel::Mix(_) | Panel::Wizard) {
                    670.
                } else {
                    586.
                },
            ))
            .max_h(px(h - 46.))
            .when(
                matches!(
                    panel,
                    Panel::Settings | Panel::Channel(_, true) | Panel::Hardware
                ),
                |sheet| sheet.h(px(660f32.min(h - 46.))),
            )
            .rounded(px(15.))
            .bg(rgb(VOID))
            .border_1()
            .border_color(rgb(LINE))
            .overflow_hidden()
            .shadow_lg()
            .occlude()
            .child(
                row()
                    .h(px(59.))
                    .rounded_t(px(14.))
                    .flex_shrink_0()
                    .px(px(21.))
                    .gap(px(12.))
                    .bg(rgb(BG))
                    .child(
                        bold(title.to_owned())
                            .text_size(px(19.))
                            .line_height(px(25.))
                            .flex_1(),
                    )
                    .when_some(
                        if let Panel::Channel(i, true) = panel {
                            Some(i)
                        } else {
                            None
                        },
                        |r, i| {
                            r.child(tool(cx, "Edit channel name", "pencil", move |v, w, cx| {
                                v.start_text(Field::Name(false, i), w, cx)
                            }))
                        },
                    )
                    .child(tool(cx, "Close", "x", |v, _, _| v.dismiss()).bg(rgb(BG))),
            );
        if !self.error.is_empty() {
            sheet = sheet.child(
                note(self.error.clone())
                    .text_color(rgb(RED))
                    .px(px(20.))
                    .py(px(8.))
                    .bg(rgb(CUT)),
            )
        }
        if !self.info.is_empty() {
            sheet = sheet.child(
                note(self.info.clone())
                    .text_color(rgb(MINT))
                    .px(px(20.))
                    .py(px(7.)),
            )
        }
        sheet = sheet.child(
            col()
                .min_h_0()
                .when(
                    matches!(
                        panel,
                        Panel::Settings | Panel::Channel(_, true) | Panel::Hardware
                    ),
                    |d| d.flex_1(),
                )
                .id(SharedString::from(format!("scroll-{panel:?}")))
                .overflow_y_scroll()
                .p(px(20.))
                .child(body.flex_shrink_0()),
        );
        if let Some((_, input)) = &self.field {
            sheet = sheet.child(
                row()
                    .gap(px(9.))
                    .flex_shrink_0()
                    .px(px(19.))
                    .py(px(11.))
                    .child(div().flex_1().min_w_0().child(input.clone()))
                    .child(action(cx, "Save", "check", true, |v, w, cx| {
                        v.commit_text(cx);
                        w.focus(&v.focus, cx)
                    }))
                    .child(action(cx, "Cancel", "", false, |v, _, _| v.field = None)),
            );
        } else {
            let back = matches!(
                panel,
                Panel::Plugins(_)
                    | Panel::Parameters(..)
                    | Panel::Source(_)
                    | Panel::Remove(..)
                    | Panel::Reset
                    | Panel::Log
                    | Panel::Licenses
                    | Panel::Preview
            );
            let caption = match panel {
                Panel::Wizard => "Skip setup",
                Panel::Offer => "No thanks",
                Panel::Channel(..) => "Close window",
                Panel::Reset
                | Panel::Remove(..)
                | Panel::ConfirmPad(_)
                | Panel::DeleteBackup(_) => "Cancel",
                _ if back => "Back",
                _ => "Done",
            };
            sheet = sheet.child(
                row()
                    .h(px(60.))
                    .rounded_b(px(14.))
                    .px(px(20.))
                    .flex_shrink_0()
                    .bg(rgb(BG))
                    .child(small(self.busy.clone()))
                    .when_some(
                        if let Panel::Channel(i, true) = panel {
                            (p.channels.len() > 1).then_some(i)
                        } else {
                            None
                        },
                        |r, i| {
                            r.child(
                                action(cx, "Remove channel", "trash-2", false, move |v, _, _| {
                                    v.open(Panel::Remove(false, i))
                                })
                                .text_color(rgb(RED)),
                            )
                        },
                    )
                    .child(space())
                    .when(matches!(panel, Panel::Parameters(..)), |r| {
                        r.child(action(cx, "Clear overrides", "undo-2", false, |v, _, _| {
                            v.overrides.clear()
                        }))
                        .child(space())
                    })
                    .child(action(
                        cx,
                        caption,
                        "",
                        !matches!(panel, Panel::Parameters(..)),
                        |v, _, _| v.dismiss(),
                    ))
                    .when_some(
                        match panel {
                            Panel::Parameters(i, j) => Some((i, j)),
                            _ => None,
                        },
                        |r, (i, j)| {
                            r.child(
                                action(cx, "Apply changes", "check", true, move |v, _, cx| {
                                    let mut p = v.s.p().clone();
                                    p.channels[i].inserts[j].parameters = v.overrides.clone();
                                    v.work(
                                        "Applying parameters…",
                                        cx,
                                        move |s| s.apply(p, Edit::Effects(i)),
                                        move |v, _, _| {
                                            v.open(Panel::Channel(i, true));
                                            v.changed()
                                        },
                                    )
                                })
                                .ml(px(8.)),
                            )
                        },
                    ),
            )
        }
        div()
            .absolute()
            .inset_0()
            .bg(rgba(0x080611b5))
            .track_focus(&self.dialog_focus)
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(sheet.id(SharedString::from(format!("dialog-{panel:?}"))))
    }
    pub fn start_text(&mut self, f: Field, w: &mut Window, cx: &mut Cx) {
        let p = self.s.p();
        let value = match f {
            Field::Name(o, i) => p.bus(o, i).name.clone(),
            Field::Effect(i, j) => p.channels[i].inserts[j].name.clone(),
            Field::Rule(g) => p.auto.rules[GROUPS[g].0].names.clone(),
            Field::Excluded => p.auto.excluded.clone(),
        };
        let field = text::field(value, cx);
        w.focus(&field.focus_handle(cx), cx);
        self.field = Some((f, field))
    }
    pub fn commit_text(&mut self, cx: &mut Cx) {
        if !self.busy.is_empty() {
            return;
        }
        let Some((f, input)) = &self.field else {
            return;
        };
        let text = input.read(cx).content.trim().to_owned();
        if text.len() > 4096
            || (text.is_empty() && matches!(f, Field::Name(..) | Field::Effect(..)))
        {
            self.error = "Enter a short name.".into();
            return;
        }
        let p = &mut self.s.w.profile;
        match *f {
            Field::Name(o, i) => p.bus_mut(o, i).name = text,
            Field::Effect(i, j) => p.channels[i].inserts[j].name = text,
            Field::Rule(g) => p.auto.rules.get_mut(GROUPS[g].0).unwrap().names = text,
            Field::Excluded => p.auto.excluded = text,
        }
        self.field = None;
        self.error.clear();
        self.s.sync();
        self.changed()
    }
    fn identity(&self, out: bool, i: usize, cx: &Cx) -> Div {
        let b = self.s.p().bus(out, i);
        col()
            .gap(px(8.))
            .child(
                row()
                    .gap(px(11.))
                    .child(tile(&b.kind, 38., false))
                    .child(bold(b.name.clone()).flex_1().text_size(px(16.)))
                    .child(action(cx, "Rename", "pencil", false, move |v, w, cx| {
                        v.start_text(Field::Name(out, i), w, cx)
                    })),
            )
            .child(
                row()
                    .gap(px(5.))
                    .children(KINDS.into_iter().map(|(name, _, _)| {
                        tap(
                            cx,
                            format!("Icon {name}"),
                            row()
                                .w(px(33.))
                                .h(px(33.))
                                .justify_center()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgb(if b.kind == name { PURPLE } else { VOID }))
                                .hover(|d| d.bg(rgb(HOVER)))
                                .child(tile(name, 24., false)),
                            move |v, _, _| {
                                if v.busy.is_empty() {
                                    v.s.w.profile.bus_mut(out, i).kind = name.to_owned();
                                    v.changed();
                                    v.s.sync()
                                }
                            },
                        )
                    })),
            )
    }
    pub fn volume_line(&self, r: Route, l: hypewave::dsp::Level, peak: [f32; 2], cx: &Cx) -> Div {
        row()
            .gap(px(12.))
            .child(self.fader(cx, r, l, peak).flex_1())
            .child(small(db(l.gain)).w(px(64.)))
    }
    fn channel_editor(&self, i: usize, fx: bool, cx: &Cx) -> Div {
        let p = self.s.p();
        let c = &p.channels[i];
        let ch = |name: &str, b: bool| {
            action(
                cx,
                name,
                if b {
                    "audio-waveform"
                } else {
                    "sliders-horizontal"
                },
                fx == b,
                move |v, _, _| v.open(Panel::Channel(i, b)),
            )
        };
        let mut form = col().gap(px(10.)).child(
            row()
                .gap(px(8.))
                .child(ch("Channel", false))
                .child(ch("Audio effects", true)),
        );
        if fx {
            return self.effect_rack(i, cx);
        }
        form = form
            .child(self.identity(false, i, cx))
            .child(
                self.volume_line(
                    Route::Channel(i),
                    c.bus.level,
                    self.s
                        .status
                        .peaks
                        .channels
                        .get(i)
                        .copied()
                        .unwrap_or_default(),
                    cx,
                ),
            )
            .child(row().child(section("Sources")).child(space()).child(action(
                cx,
                "Add source",
                "plus",
                false,
                move |v, _, _| v.open(Panel::Source(i)),
            )));
        for d in &c.bus.devices {
            let dev = d.clone();
            let present = available(&self.s.inventory, &d.id, false);
            form = form.child(option(
                cx,
                format!("Remove {}", d.id),
                d.name.clone(),
                if present {
                    "Remove"
                } else {
                    "Offline · Remove"
                },
                true,
                move |v, _, cx| v.assign(false, i, dev.clone(), false, cx),
            ));
            if !present && d.id.starts_with("app:") {
                let items: Vec<_> = self
                    .s
                    .inventory
                    .apps
                    .iter()
                    .filter(|a| {
                        detection::normalize(&a.name) == detection::normalize(&d.name)
                            && !p.sources().any(|s| s.id == a.id)
                    })
                    .collect();
                if let [replacement] = items.as_slice() {
                    let old = d.id.clone();
                    let next = (*replacement).clone();
                    form = form.child(action(
                        cx,
                        format!("Reconnect {}", d.name),
                        "refresh-cw",
                        false,
                        move |v, _, cx| {
                            let mut p = v.s.p().clone();
                            if let Some(slot) =
                                p.channels[i].bus.devices.iter_mut().find(|d| d.id == old)
                            {
                                *slot = next.clone();
                                v.edit(p, Edit::Sources(i), cx)
                            }
                        },
                    ))
                }
            }
        }
        if let Some(list) = self.s.detected.get(i) {
            for d in list {
                form = form.child(small(format!("{} · Auto-detected", d.name)))
            }
        }
        for (idx, app) in c.linked.iter().enumerate() {
            form = form.child(option(
                cx,
                format!("Unlink {idx}"),
                app.clone(),
                "Saved app · Unlink",
                false,
                move |v, _, _| {
                    if v.busy.is_empty() {
                        v.s.w.profile.channels[i].linked.remove(idx);
                        v.s.sync();
                        v.changed()
                    }
                },
            ))
        }
        form = form.child(section("Send to mixes"));
        for (j, m) in p.mixes.iter().enumerate() {
            let send = c.sends[j];
            let mut entry = row().gap(px(14.)).child(tap(
                cx,
                format!("Toggle mix {j}"),
                row()
                    .w(px(205.))
                    .gap(px(8.))
                    .child(icon(
                        if send.is_some() {
                            "circle-check"
                        } else {
                            "plus"
                        },
                        17.,
                        if send.is_some() { MINT } else { DIM },
                    ))
                    .child(txt(m.name.clone())),
                move |v, _, _| v.toggle_route(i, j),
            ));
            if let Some(l) = send {
                entry = entry.child(self.volume_line(Route::Send(i, j), l, [0.; 2], cx).flex_1())
            } else {
                entry = entry.child(small("Off"))
            }
            form = form.child(entry)
        }
        if p.channels.len() > 1 {
            form = form.child(
                action(cx, "Remove channel", "trash-2", false, move |v, _, _| {
                    v.open(Panel::Remove(false, i))
                })
                .text_color(rgb(RED)),
            )
        }
        form
    }
    fn source_editor(&self, i: usize, cx: &Cx) -> Div {
        let p = self.s.p();
        let mut form = col().gap(px(5.)).child(
            row()
                .child(section(format!("Sources for {}", p.channels[i].bus.name)))
                .child(space())
                .child(tool(cx, "Scan devices", "refresh-cw", |v, _, cx| {
                    v.refresh(cx)
                })),
        );
        for (title, list) in [
            (
                "Audio devices",
                self.s
                    .inventory
                    .inputs
                    .iter()
                    .filter(|d| !self.reserved_for_stream(d))
                    .cloned()
                    .collect(),
            ),
            ("Apps playing audio", self.s.inventory.apps.clone()),
            ("Built in", vec![board(), tone()]),
        ] {
            form = form.child(section(title));
            if list.is_empty() {
                form = form.child(note("No sources found. Start playback and refresh."))
            }
            for d in list {
                let owner = p
                    .channels
                    .iter()
                    .position(|c| c.bus.devices.iter().any(|s| s.id == d.id));
                let selected = owner == Some(i);
                let hint = if selected {
                    "Remove".to_owned()
                } else if let Some(j) = owner {
                    p.channels[j].bus.name.clone()
                } else if d.id == "tone" {
                    "Continuous · Start at low volume".into()
                } else {
                    "Add".into()
                };
                form = form.child(option(
                    cx,
                    format!("Source {}", d.id),
                    d.name.clone(),
                    hint,
                    selected,
                    move |v, _, cx| {
                        if owner.is_some() && !selected {
                            v.error = "Remove this source from its current channel first.".into();
                            return;
                        }
                        v.assign(false, i, d.clone(), !selected, cx)
                    },
                ))
            }
        }
        form
    }
    pub fn assign(&mut self, out: bool, i: usize, d: Device, attach: bool, cx: &mut Cx) {
        self.work(
            "Updating devices…",
            cx,
            move |s| s.assigned(out, i, d, attach),
            |v, _, _| v.changed(),
        )
    }
    fn mix_editor(&self, j: usize, cx: &Cx) -> Div {
        let p = self.s.p();
        let m = &p.mixes[j];
        let mut form = col()
            .gap(px(10.))
            .child(self.identity(true, j, cx))
            .child(
                self.volume_line(
                    Route::Master(j),
                    m.level,
                    self.s
                        .status
                        .peaks
                        .mixes
                        .get(j)
                        .copied()
                        .unwrap_or_default(),
                    cx,
                ),
            )
            .child(option(
                cx,
                "Listen to mix",
                "Listen to this mix",
                p.monitor
                    .as_ref()
                    .map_or("Choose headphones", |d| d.name.as_str())
                    .to_owned(),
                p.monitor.is_some() && p.listen == j,
                move |v, _, cx| {
                    if v.s.p().monitor.is_none() {v.panel=None;}
                    v.listen_to(j,cx)
                },
            ))
            .child(section("Outputs"))
            .child(note(
                "Choose a destination or listen here. Each output has its own volume and mute inside HYPEWave.",
            ));
        for d in self.s.inventory.outputs.iter().chain(
            p.outputs(j)
                .filter(|d| !available(&self.s.inventory, &d.id, true)),
        ) {
            let dev = d.clone();
            let owner = p
                .mixes
                .iter()
                .position(|b| b.devices.iter().any(|x| x.id == d.id));
            let mon = p.monitor.as_ref().is_some_and(|x| x.id == d.id);
            let selected = owner == Some(j);
            let hint = if mon {
                if p.listen == j {
                    "Monitoring".to_owned()
                } else {
                    "Listen here".to_owned()
                }
            } else if selected {
                "Remove".to_owned()
            } else if let Some(i) = owner {
                format!("Move from {}", p.mixes[i].name)
            } else {
                "Add output".to_owned()
            };
            let mut line = row().gap(px(8.)).child(
                option(
                    cx,
                    format!("Output {}", d.id),
                    d.name.clone(),
                    hint,
                    selected || mon && p.listen == j,
                    move |v, _, cx| {
                        if mon {
                            v.listen_to(j, cx)
                        } else if let Some(i) = owner.filter(|_| !selected) {
                            let mut next = v.s.p().clone();
                            next.mixes[i].devices.retain(|x| x.id != dev.id);
                            next.mixes[j].devices.push(dev.clone());
                            v.edit(next, Edit::Outputs, cx)
                        } else {
                            v.assign(true, j, dev.clone(), !selected, cx)
                        }
                    },
                )
                .flex_1(),
            );
            if available(&self.s.inventory, &d.id, true) {
                let dev = d.clone();
                line = line.child(tap(
                    cx,
                    format!("Listen on {}", d.id),
                    row()
                        .rounded(px(7.))
                        .p(px(8.))
                        .bg(rgb(HEAD))
                        .gap(px(7.))
                        .child(icon("headphones", 16., PURPLE))
                        .child(small(if mon && p.listen == j {
                            "Stop monitoring"
                        } else {
                            "Listen here"
                        })),
                    move |v, _, cx| {
                        let next = (!(mon && v.s.p().listen == j)).then(|| dev.clone());
                        v.select_monitor(j, next, cx)
                    },
                ))
            }
            form = form.child(line);
            if let Some(slot) = p.outputs(j).position(|output| output.id == d.id) {
                form = form.child(self.device_fader(j, slot, cx))
            }
        }
        if p.mixes.len() > 1 {
            form = form.child(
                action(cx, "Remove mix", "trash-2", false, move |v, _, _| {
                    v.open(Panel::Remove(true, j))
                })
                .text_color(rgb(RED)),
            )
        }
        form
    }
    fn remove_dialog(&self, out: bool, i: usize, cx: &Cx) -> Div {
        col()
            .gap(px(16.))
            .child(note(format!(
                "Remove {} and all its routes?",
                self.s.p().bus(out, i).name
            )))
            .child(action(cx, "Remove", "trash-2", true, move |v, _, cx| {
                let mut p = v.s.p().clone();
                if let Err(e) = p.remove(out, i) {
                    v.error = e;
                    return;
                }
                v.work(
                    "Removing…",
                    cx,
                    move |s| s.apply(p, if out { Edit::Layout } else { Edit::Remove(i) }),
                    move |v, _, _| {
                        v.panel = None;
                        v.field = None;
                        // Both hold positions that just moved.
                        v.flow_trace = None;
                        if out {
                            v.compact_mix = match v.compact_mix {
                                Some(j) if j == i => None,
                                Some(j) if j > i => Some(j - 1),
                                other => other,
                            }
                        }
                        v.changed()
                    },
                )
            }))
    }
}
impl Mixer {
    pub fn update_fx(&mut self, i: usize, cx: &mut Cx, f: impl FnOnce(&mut Channel)) {
        self.fx_selection.clear();
        let mut p = self.s.p().clone();
        f(&mut p.channels[i]);
        self.edit(p, Edit::Effects(i), cx)
    }
    pub fn scan_plugins(&mut self, i: usize, cx: &mut Cx) {
        self.work(
            "Finding installed effects…",
            cx,
            |s| {
                s.discover();
                Ok(())
            },
            move |v, _, _| v.open(Panel::Plugins(i)),
        );
    }
    pub fn inspect(&mut self, i: usize, j: usize, cx: &mut Cx) {
        self.inspect_after(i, j, None, cx);
    }
    pub fn inspect_after(&mut self, i: usize, j: usize, reason: Option<String>, cx: &mut Cx) {
        let Some(path) = self.s.p().channels[i].inserts[j].path.clone() else {
            return;
        };
        let state = self.s.p().channels[i].inserts[j].state.clone();
        let applied = self.s.p().channels[i].inserts[j].parameters.clone();
        self.work(
            "Reading parameters…",
            cx,
            move |s| {
                if s.simulated {
                    return Err("Unavailable in preview".into());
                }
                plugins::editor_parameters(&path, state.as_deref(), &applied)?
                    .as_array()
                    .cloned()
                    .ok_or("Invalid response from plugin".into())
            },
            move |v, params, _| {
                v.params = params;
                v.overrides = v.s.p().channels[i].inserts[j].parameters.clone();
                v.open(Panel::Parameters(i, j));
                if let Some(message) = reason {
                    v.error = format!(
                        "{message} Showing saved parameters. Apply changes to reload the chain."
                    );
                }
            },
        )
    }
    fn parameters(&self, i: usize, j: usize, cx: &Cx) -> Div {
        let fx = &self.s.p().channels[i].inserts[j];
        let mut list = col()
            .gap(px(9.))
            .child(section(fx.name.clone()))
            .child(note(
                "Use arrow keys for small changes. Double-click a slider to restore the preset. New values without labels show as percentages until you apply and reopen.",
            ));
        for param in self.params.iter().filter(|p| p["readOnly"] == false) {
            let Some(id) = param["id"].as_u64().map(|x| x as u32) else {
                continue;
            };
            let value = self
                .overrides
                .get(&id)
                .copied()
                .or_else(|| param["current"].as_f64())
                .or_else(|| param["default"].as_f64())
                .unwrap_or_default();
            let label = parameter_label(
                param,
                value,
                self.overrides.get(&id).copied(),
                fx.parameters.get(&id).copied(),
            );
            list = list.child(
                row()
                    .gap(px(9.))
                    .h(px(32.))
                    .child(
                        txt(param["name"].as_str().unwrap_or("Parameter").to_owned()).w(px(174.)),
                    )
                    .child(self.slider(cx, Slider::Parameter(id), value as f32, None, false))
                    .child(small(label).w(px(90.)))
                    .child(tool(cx, format!("Clear {id}"), "undo-2", move |v, _, _| {
                        v.overrides.remove(&id);
                    })),
            );
        }
        if !self.params.iter().any(|p| p["readOnly"] == false) {
            list = list.child(note("This effect exposes no editable parameters."))
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_labels_follow_the_selected_step_override_and_reset() {
        let p = serde_json::json!({"display":"Low","appliedDisplay":"High","steps":2,"choices":["Low","Mid","High"]});
        assert_eq!(parameter_label(&p, 0., None, Some(1.)), "Low");
        assert_eq!(parameter_label(&p, 0.5, Some(0.5), Some(1.)), "Mid");
        assert_eq!(parameter_label(&p, 1., Some(1.), Some(1.)), "High");
        let p = serde_json::json!({"display":"20 Hz","appliedDisplay":"15005 Hz","steps":0});
        assert_eq!(
            parameter_label(&p, 0.75, Some(0.75), Some(0.75)),
            "15005 Hz"
        );
        assert_eq!(parameter_label(&p, 0.25, Some(0.25), Some(0.75)), "25.0%");
    }
}
