use super::*;

impl Mixer {
    pub(in crate::broadcast) fn track_table(&self) -> Div {
        let plan = &self.broadcast.plan;
        let mut table = card().gap(px(8.)).child(
            row()
                .gap(px(12.))
                .child(
                    small(if plan.method == Method::Direct {
                        "Sound"
                    } else {
                        "HYPEWave mix"
                    })
                    .flex_1(),
                )
                .child(small(format!("Choose in {}", plan.host.name())).flex_1())
                .child(small("Send to").w(px(185.))),
        );
        for feed in plan.feeds(self.s.p()) {
            let device = feed
                .device
                .map(|d| d.name)
                .unwrap_or_else(|| "Add directly in the app".into());
            table = table.child(
                row()
                    .gap(px(12.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(8.))
                    .child(note(feed.source).text_color(rgb(TEXT)).flex_1())
                    .child(note(device).text_color(rgb(TEXT)).flex_1())
                    .child(note(feed.destination).text_color(rgb(PURPLE)).w(px(185.))),
            );
        }
        table
    }

    fn stream_problem(&self) -> Option<String> {
        let plan = &self.broadcast.plan;
        let p = self.s.p();
        if let Err(msg) = plan.validate(p, &self.s.inventory) {
            return Some(msg);
        }
        for c in &plan.choices {
            let Some(j) = c.index(p).ok().flatten() else {
                return Some("The mixer changed. Confirm the new mix before continuing.".into());
            };
            if !c
                .pair
                .as_ref()
                .is_some_and(|pair| p.mixes[j].devices.iter().any(|d| d.id == pair.output.id))
            {
                return Some(
                    "A cable was disconnected. Check the mix and its output again.".into(),
                );
            }
            if p.channels
                .iter()
                .any(|row| !c.role.allows(plan, row) && row.sends[j].is_some())
            {
                return Some(format!(
                    "The channels in {} changed. Check for sounds that should stay separate.",
                    p.mixes[j].name
                ));
            }
            if c.needs_source(&self.s, plan) {
                return Some(format!("{} has no connected source. Go back and connect your microphone or a running app.",p.mixes[j].name));
            }
        }
        if plan.method != Method::Direct
            && (!self.s.status.running || self.s.status.fault.is_some())
        {
            return Some("Audio is unavailable. Refresh devices or check the mixer.".into());
        }
        None
    }

    fn repair_stream(&self, message: String, cx: &Cx) -> Div {
        col().gap(px(7.)).child(advice(message, true)).child(
            row()
                .gap(px(8.))
                .child(action(
                    cx,
                    "Check connections",
                    "cable",
                    false,
                    |v, _, _| {
                        v.stream_stage(Stage::Audio);
                        v.refresh_stream_choices();
                    },
                ))
                .child(action(
                    cx,
                    "Open mixer",
                    "sliders-horizontal",
                    false,
                    |v, _, _| v.navigate(Page::Mixer),
                )),
        )
    }

    pub(super) fn stream_guide(&self, cx: &Cx) -> Div {
        let state = &self.broadcast;
        let plan = &state.plan;
        let mut page=col().gap(px(12.)).child(heading(format!("Connect {}",plan.host.name()),
            if plan.method==Method::Direct {"Follow these steps inside your app. Check off each one as you go."}
            else if plan.host==Host::Obs{"Choose Set up in OBS for help adding cables, or follow the steps by hand. Use each cable only once."}
            else{"Use the recording names below. The other app treats each cable as a microphone."}))
            .child(self.track_table());
        let problem = self.stream_problem();
        if let Some(message) = problem.clone() {
            page = page.child(self.repair_stream(message, cx));
        }
        let steps = plan.steps();
        let mut header = row()
            .gap(px(8.))
            .child(bold("In your app"))
            .child(small(format!(
                "{} of {} done",
                state.done.count_ones(),
                steps.len()
            )))
            .child(space());
        let show_obs = plan.host == Host::Obs && plan.method != Method::Direct && problem.is_none();
        if show_obs {
            header = header.child(action(
                cx,
                if state.obs_tools {
                    "Hide OBS setup"
                } else {
                    "Set up in OBS"
                },
                "settings",
                false,
                |v, _, _| v.broadcast.obs_tools = !v.broadcast.obs_tools,
            ));
        }
        if let Some(url) = plan.host.docs(plan.goal) {
            header = header.child(action(
                cx,
                "Official guide",
                "external-link",
                false,
                move |v, _, cx| {
                    if !v.s.simulated {
                        cx.open_url(url)
                    }
                },
            ));
        }
        page = page.child(header);
        if show_obs && state.obs_tools {
            page = page.child(self.obs_route_help(plan.obs_targets(self.s.p()), cx));
        }
        for (i, step) in steps.into_iter().enumerate() {
            let checked = state.done & (1 << i) != 0;
            page = page.child(tap(
                cx,
                format!("Step {} · {}", i + 1, step.title),
                row()
                    .items_start()
                    .p(px(12.))
                    .gap(px(13.))
                    .flex_shrink_0()
                    .bg(rgb(CARD))
                    .rounded(px(11.))
                    .hover(|s| s.bg(rgb(HEAD)))
                    .child(
                        row()
                            .size(px(27.))
                            .justify_center()
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(if checked { MINT } else { HOVER }))
                            .when(checked, |s| s.child(icon("check", 15., INK)))
                            .when(!checked, |s| {
                                s.child(bold((i + 1).to_string()).text_color(rgb(PURPLE)))
                            }),
                    )
                    .child(
                        col()
                            .gap(px(4.))
                            .flex_1()
                            .child(bold(step.title))
                            .child(note(step.text)),
                    ),
                move |v, _, _| v.broadcast.done ^= 1 << i,
            ));
        }
        if plan.goal == Goal::Replay {
            page=page.child(advice("Use music you have permission to stream. Excluding it from a replay cannot remove music embedded in another source.",false));
        }
        page
    }

    pub(super) fn stream_test(&self, cx: &Cx) -> Div {
        let state = &self.broadcast;
        let plan = &state.plan;
        let mut page=col().gap(px(12.)).child(heading("Try it before going live","This guide never starts a stream. Check HYPEWave first, then make a local recording in the other app."));
        if let Some(message) = self.stream_problem() {
            page = page.child(self.repair_stream(message, cx))
        }
        if !plan.choices.is_empty() {
            let mut cards = row().gap(px(10.)).items_stretch().flex_shrink_0();
            for (i, ch) in plan.choices.iter().enumerate() {
                let Some(j) = ch.index(self.s.p()).ok().flatten() else {
                    continue;
                };
                let mix = &self.s.p().mixes[j];
                let [a, b] = self
                    .s
                    .status
                    .peaks
                    .mixes
                    .get(j)
                    .copied()
                    .unwrap_or_default();
                let peak = if self.s.status.running { a.max(b) } else { 0. };
                let active = i == state.test;
                cards = cards.child(tap(
                    cx,
                    format!("Listen to mix {i}"),
                    card()
                        .flex_1()
                        .border_1()
                        .border_color(rgb(if active { PURPLE } else { LINE }))
                        .hover(|d| d.bg(rgb(HEAD)))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(tile(&mix.kind, 28., true))
                                .child(bold(mix.name.clone()).flex_1())
                                .child(small(if peak > 0.001 { "Signal" } else { "Quiet" })),
                        )
                        .child(
                            div().rounded_full().h(px(6.)).bg(rgb(VOID)).child(
                                div()
                                    .rounded_full()
                                    .h_full()
                                    .w(gpui::relative(meter(peak)))
                                    .bg(rgb(if peak >= 0.98 { AMBER } else { MINT })),
                            ),
                        ),
                    move |v, _, _| {
                        if v.broadcast.test != i {
                            v.check = Default::default();
                            v.broadcast.test = i;
                        }
                    },
                ));
            }
            page = page.child(cards);
            if let Some(i) = plan
                .choices
                .get(state.test)
                .and_then(|c| c.index(self.s.p()).ok().flatten())
            {
                page=page.child(self.mix_check(i,cx))
                    .child(note("Select a mix above, press Record test, then play it through headphones. The ten-second sample stays in memory. It checks the mix before cable volume and app settings."));
            }
        }
        page = page.child(
            card()
                .child(bold(format!("Last check in {}", plan.host.name())))
                .child(note(plan.test_notes()).text_color(rgb(TEXT))),
        );
        if plan.goal.split() {
            page=page.child(note("Most players play one audio track at a time. Use the player’s audio track menu or open the file in a video editor."));
        }
        page.child(advice("If you hear an echo, mute duplicate desktop or microphone sources in the app. If the file is silent, check the cable name, mix level and selected recording track.",false))
    }

    pub(super) fn stream_done(&self, cx: &Cx) -> Div {
        let setup = &self.broadcast;
        let mut page = col()
            .gap(px(13.))
            .child(heading(
                "Guide complete",
                format!("{}  ·  {}", setup.plan.host.name(), setup.plan.goal.label()),
            ))
            .child(self.track_table());
        if let Some(message) = self.stream_problem() {
            page = page.child(self.repair_stream(message, cx));
        }
        page=page.child(advice("Come back to Stream & record to review the steps or retest. HYPEWave cannot confirm what viewers hear from the guide alone.",false));
        if setup.plan.method != Method::Direct {
            page=page.child(note("Keep HYPEWave open while you stream or record. If you use temporary cables, reconnect them in Virtual devices after restarting HYPEWave."));
        }
        if setup.applied {
            page=page.child(note("To undo the mixer setup in this session, open Settings → General → Restore previous mixer."));
        }
        page.child(
            row()
                .gap(px(8.))
                .child(action(
                    cx,
                    "View app steps",
                    "book-open",
                    false,
                    |v, _, _| v.stream_stage(Stage::Guide),
                ))
                .child(action(
                    cx,
                    if setup.copied { "Copied" } else { "Copy steps" },
                    "share-2",
                    false,
                    |v, _, cx| v.stream_copy(cx),
                )),
        )
    }
}
