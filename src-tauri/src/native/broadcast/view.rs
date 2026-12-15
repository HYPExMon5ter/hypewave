use super::*;

mod audio;
mod guide;

fn heading(title: impl Into<SharedString>, detail: impl Into<SharedString>) -> Div {
    col()
        .gap(px(5.))
        .flex_shrink_0()
        .child(bold(title).text_size(px(19.)).line_height(px(26.)))
        .child(note(detail))
}

fn glyph(glyph: &'static str, color: u32) -> Div {
    row()
        .justify_center()
        .size(px(38.))
        .flex_shrink_0()
        .rounded(px(11.))
        .bg(rgb(VOID))
        .child(icon(glyph, 20., color))
}

fn choice_tile(
    cx: &Cx,
    id: impl Into<SharedString>,
    title: &'static str,
    description: &'static str,
    symbol: (&'static str, u32),
    select: impl Fn(&mut Mixer) + 'static,
) -> Stateful<Div> {
    tap(
        cx,
        id,
        row()
            .flex_1()
            .min_h(px(102.))
            .rounded(px(12.))
            .p(px(15.))
            .gap(px(12.))
            .border_1()
            .border_color(rgb(LINE))
            .bg(rgb(CARD))
            .hover(|d| d.bg(rgb(HEAD)).border_color(rgb(PURPLE)))
            .child(glyph(symbol.0, symbol.1))
            .child(
                col()
                    .flex_1()
                    .gap(px(4.))
                    .child(bold(title).text_size(px(14.)))
                    .child(note(description)),
            )
            .child(icon("chevron-right", 15., DIM)),
        move |v, _, _| select(v),
    )
}

fn advice(text: impl Into<SharedString>, warn: bool) -> Div {
    let tint = if warn { AMBER } else { PURPLE };
    row()
        .items_start()
        .gap(px(10.))
        .rounded(px(9.))
        .p(px(11.))
        .bg(rgb(VOID))
        .flex_shrink_0()
        .child(icon(
            if warn { "circle-alert" } else { "book-open" },
            16.,
            tint,
        ))
        .child(
            note(text)
                .flex_1()
                .text_color(rgb(if warn { AMBER } else { DIM })),
        )
}

fn progress(stage: Stage) -> Div {
    let mut bar = row().w_full().gap(px(9.)).flex_shrink_0();
    for (i, title) in ["App", "Goal", "Audio", "Connect", "Test"]
        .into_iter()
        .enumerate()
    {
        let current = i == stage.index();
        let past = i < stage.index() || stage == Stage::Done;
        let color = if past {
            MINT
        } else if current {
            PURPLE
        } else {
            MUTED
        };
        if i > 0 {
            bar = bar.child(div().flex_1().h(px(1.)).bg(rgb(if i <= stage.index() {
                0x6a597d
            } else {
                LINE
            })))
        }
        bar = bar.child(
            row()
                .gap(px(7.))
                .child(
                    row()
                        .size(px(25.))
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(if current || past { color } else { HEAD }))
                        .when(past, |d| d.child(icon("check", 14., INK)))
                        .when(!past, |d| {
                            d.child(
                                bold((i + 1).to_string())
                                    .text_color(rgb(if current { INK } else { DIM }))
                                    .text_size(px(12.)),
                            )
                        }),
                )
                .child(bold(title).text_color(rgb(if current || past { TEXT } else { DIM }))),
        );
    }
    bar
}

impl Mixer {
    pub fn broadcast_page(&self, width: f32, cx: &Cx) -> Div {
        let state = &self.broadcast;
        let step = state.stage;
        let mut body = col().gap(px(13.)).w_full().pb(px(12.));
        let picker = state.picker.is_some();
        let narrow = width < 910.;
        let page = match step {
            Stage::App => self.stream_apps(narrow, cx),
            Stage::Task => self.stream_tasks(cx),
            Stage::Audio => {
                if let Some(picker) = &state.picker {
                    self.audio_picker(picker, cx)
                } else {
                    self.audio_setup(narrow, cx)
                }
            }
            Stage::Review => self.stream_review(cx),
            Stage::Guide => self.stream_guide(cx),
            Stage::Test => self.stream_test(cx),
            Stage::Done => self.stream_done(cx),
        };
        body = body.child(page);
        let mut nav = row()
            .pt(px(11.))
            .pb(px(13.))
            .gap(px(9.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(action(
                cx,
                if step == Stage::App { "Mixer" } else { "Back" },
                "chevron-left",
                false,
                |v, _, _| v.broadcast_back(),
            ));
        if step != Stage::App && !picker {
            nav = nav.child(small(state.plan.host.name()).flex_shrink_0());
            if step != Stage::Task && !narrow {
                nav = nav.child(small("·")).child(small(state.plan.goal.label()))
            }
        }
        nav = nav.child(space());
        if state.scroll.max_offset().y > px(1.) {
            if state.scroll.offset().y < px(-1.) {
                nav = nav.child(tool(cx, "Previous page", "chevron-up", |v, _, _| {
                    v.broadcast.page_by(-1.)
                }));
            }
            if state.scroll.max_offset().y + state.scroll.offset().y > px(1.) {
                nav = nav.child(action(
                    cx,
                    "More below",
                    "chevron-down",
                    false,
                    |v, _, _| v.broadcast.page_by(1.),
                ));
            }
        }
        if picker {
            if matches!(state.picker, Some(Picker::Channels(_) | Picker::Music)) {
                nav = nav.child(action(cx, "Done", "check", true, |v, _, _| {
                    v.broadcast_back()
                }));
            }
        } else {
            match step {
                Stage::Audio => {
                    if state.plan.validate(self.s.p(), &self.s.inventory).is_ok() {
                        nav = nav.child(action(
                            cx,
                            if state.plan.method == Method::Direct {
                                "Show app steps"
                            } else {
                                "Review connections"
                            },
                            "arrow-right",
                            true,
                            |v, _, cx| v.review_stream(cx),
                        ));
                    } else if state.plan.choices.iter().any(|c| c.pair.is_none()) {
                        nav =
                            nav.child(action(cx, "Virtual devices", "cable", false, |v, _, _| {
                                v.open_stream_cables()
                            }));
                    } else if let Some(i) = state.plan.choices.iter().position(|c| {
                        !self.s.p().channels.iter().any(|row| {
                            c.send(self.s.p(), &state.plan, row)
                                .is_some_and(|s| !s.mute && s.gain > 0.)
                        })
                    }) {
                        nav = nav.child(action(
                            cx,
                            "Choose channels",
                            "sliders-horizontal",
                            false,
                            move |v, _, _| v.broadcast.pick(Some(Picker::Channels(i))),
                        ));
                    } else {
                        nav = nav.child(action(
                            cx,
                            "Open mixer",
                            "sliders-horizontal",
                            false,
                            |v, _, _| v.navigate(Page::Mixer),
                        ));
                    }
                }
                Stage::Review => {
                    nav = nav.child(action(
                        cx,
                        "Apply to HYPEWave",
                        "check",
                        true,
                        |v, _, cx| v.apply_stream(cx),
                    ))
                }
                Stage::Guide => {
                    nav = nav
                        .child(action(
                            cx,
                            if state.copied { "Copied" } else { "Copy steps" },
                            "share-2",
                            false,
                            |v, _, cx| v.stream_copy(cx),
                        ))
                        .child(action(
                            cx,
                            "Test my sound",
                            "headphones",
                            true,
                            |v, _, _| v.stream_stage(Stage::Test),
                        ));
                }
                Stage::Test => {
                    nav = nav.child(action(cx, "Finish guide", "check", true, |v, _, _| {
                        v.stream_stage(Stage::Done)
                    }))
                }
                Stage::Done => {
                    nav = nav
                        .child(action(
                            cx,
                            "Set up another app",
                            "plus",
                            false,
                            |v, _, _| v.stream_stage(Stage::App),
                        ))
                        .child(action(
                            cx,
                            "Go to mixer",
                            "sliders-horizontal",
                            true,
                            |v, _, _| v.navigate(Page::Mixer),
                        ))
                }
                _ => {}
            }
        }
        let id = format!(
            "stream-{:?}-{}",
            step,
            match state.picker {
                None => "page",
                Some(Picker::Mix(_)) => "mix",
                Some(Picker::Channels(_)) => "channels",
                Some(Picker::Music) => "music",
                Some(Picker::Cable(_)) => "cable",
                Some(Picker::Output(_)) => "output",
                Some(Picker::Input(..)) => "input",
            }
        );
        col().flex_1().items_center().px(px(20.)).child(
            col()
                .w_full()
                .max_w(px(1080.))
                .flex_1()
                .gap(px(15.))
                .child(progress(step))
                .child(
                    col()
                        .id(SharedString::from(id))
                        .flex_1()
                        .overflow_y_scroll()
                        .track_scroll(&state.scroll)
                        .child(body.flex_shrink_0()),
                )
                .child(nav.id("broadcast-footer")),
        )
    }

    fn stream_apps(&self, narrow: bool, cx: &Cx) -> Div {
        let mut page = col().gap(px(13.)).child(heading(
            "Which app do you use?",
            "Choose where you’ll stream or record. Your current mixer stays in place.",
        ));
        if let Some(last) = &self.s.w.broadcast {
            page = page.child(tap(
                cx,
                "Continue previous setup",
                row()
                    .bg(rgb(HEAD))
                    .px(px(16.))
                    .h(px(50.))
                    .gap(px(11.))
                    .rounded(px(10.))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(icon("undo-2", 16., PURPLE))
                    .child(bold("Continue setup"))
                    .child(
                        small(format!("{}  ·  {}", last.host.name(), last.goal.label())).flex_1(),
                    )
                    .child(icon("chevron-right", 16., TEXT)),
                |v, _, _| v.resume_stream(),
            ));
        }
        for hosts in Host::ALL[..6].chunks(if narrow { 2 } else { 3 }) {
            let mut tiles = row().gap(px(12.)).items_stretch().flex_shrink_0();
            for &host in hosts {
                tiles = tiles.child(choice_tile(
                    cx,
                    host.name(),
                    host.name(),
                    host.platform(),
                    host.glyph(),
                    move |v| v.choose_host(host),
                ));
            }
            page = page.child(tiles);
        }
        page.child(card().p(px(6.)).child(option(cx,"Another streaming or recording app","Another app",
            "Any app with a microphone input",false,|v,_,_|v.choose_host(Host::Other))))
            .child(advice("New to mixing? A mix combines sounds you pick. A virtual cable sends that mix to another app like a microphone. You can also follow the guide without a cable.",false))
    }

    fn stream_tasks(&self, cx: &Cx) -> Div {
        let host = self.broadcast.plan.host;
        let mut page = col().gap(px(13.)).child(heading(
            "What would you like to do?",
            format!(
                "Choose a setup for {}. You can try another one later.",
                host.name()
            ),
        ));
        let tasks = Goal::ALL
            .into_iter()
            .filter(|&g| host.supports(g))
            .collect::<Vec<_>>();
        for goals in tasks.chunks(2) {
            let mut line = row().gap(px(12.)).items_stretch().flex_shrink_0();
            for &goal in goals {
                line = line.child(choice_tile(
                    cx,
                    goal.label(),
                    goal.label(),
                    goal.explain(),
                    (goal.glyph(), if goal.split() { PURPLE } else { MINT }),
                    move |v| v.choose_goal(goal),
                ));
            }
            if goals.len() == 1 {
                line = line.child(space())
            }
            page = page.child(line);
        }
        if !host.available_here() {
            page=page.child(advice(format!("{} is for {}. You can read the guide here. Use cables on the computer running both apps.",host.name(),host.platform()),true));
        }
        if !host.supports(Goal::Replay) {
            page=page.child(advice("Want to leave music out of Twitch replays? Choose OBS Studio, Streamlabs Desktop or Meld Studio for that walkthrough.",false))
        }
        page
    }

    fn stream_review(&self, cx: &Cx) -> Div {
        let setup = &self.broadcast;
        let mut changes = card().child(bold("Changes in HYPEWave"));
        for item in &setup.review {
            changes = changes.child(
                row()
                    .gap(px(9.))
                    .child(icon("arrow-right", 14., PURPLE))
                    .child(note(item.clone()).flex_1().text_color(rgb(TEXT))),
            );
        }
        let mut body=col().gap(px(13.)).child(heading("Review your connections",
            "Check which audio will leave HYPEWave. Your other app is configured in the next step."))
            .child(self.track_table()).child(changes)
            .child(advice("Changing the mix layout can briefly reconnect audio. Apply before going live. You can undo this from Settings → General → Restore previous mixer during this session.",true));
        if let Err(msg) = setup.plan.validate(self.s.p(), &self.s.inventory) {
            body = body.child(advice(msg, true)).child(action(
                cx,
                "Choose devices again",
                "cable",
                false,
                |v, _, _| v.stream_stage(Stage::Audio),
            ))
        }
        body
    }
}
