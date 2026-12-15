use super::*;

fn apply_param(clip: &mut Clip, param: EditParam, t: f32) {
    let settings = &mut clip.settings;
    let value = (t.clamp(0., 1.) * 1000.).round() / 1000.;
    let minimum = (1. / clip.audio.len().max(1) as f32).max(0.001);
    match param {
        EditParam::Master => return,
        EditParam::Volume => settings.volume = value,
        EditParam::Start => settings.start = value.min((settings.end - minimum).max(0.)),
        EditParam::End => settings.end = value.max((settings.start + minimum).min(1.)),
        EditParam::FadeIn => settings.fade_in = value,
        EditParam::FadeOut => settings.fade_out = value,
    }
    let span = settings.end - settings.start;
    settings.fade_in = settings.fade_in.min(span);
    settings.fade_out = settings.fade_out.min(span);
}

impl Mixer {
    pub fn set_board_param(&mut self, param: EditParam, t: f32) {
        if param == EditParam::Master {
            self.s.bank.settings.volume = (t.clamp(0., 1.) * 100.).round() / 100.;
            self.monitor_volume()
        } else if let Some(editor) = &mut self.board_ui.editor {
            apply_param(&mut editor.clip, param, t);
        }
    }
    pub(super) fn monitor_volume(&mut self) {
        let gain = self.s.bank.settings.gain();
        if self.s.status.running {
            self.toast(self.s.board_session(|s| s.board_volume(gain)));
        }
        self.board_ui.save_volume = Some(Instant::now() + Duration::from_millis(400));
    }
    pub(super) fn edit_pad(&mut self, id: u32, w: &mut Window, cx: &mut Cx) {
        self.prepare_pad(id, cx);
        if let Some(edit) = &self.board_ui.editor {
            w.focus(&edit.name.focus_handle(cx), cx);
        }
    }
    #[cfg(feature = "visual-test")]
    pub fn editing_pad(&self) -> Option<&Clip> {
        self.board_ui.editor.as_ref().map(|e| &e.clip)
    }
    #[cfg(feature = "visual-test")]
    pub fn preview_pad(&mut self, cx: &mut Cx) {
        if let Some(clip) = self.s.bank.clips().first() {
            self.prepare_pad(clip.id, cx);
        }
    }
    fn prepare_pad(&mut self, id: u32, cx: &mut Cx) {
        if let Ok(clip) = self.s.bank.clip(id) {
            let name = text::field(clip.name.clone(), cx);
            let emoji = text::field(clip.settings.emoji.clone(), cx);
            self.board_ui.editor = Some(PadEdit {
                clip: clip.clone(),
                name,
                emoji,
                recording: false,
            });
        }
    }
    pub(super) fn close_pad(&mut self, w: &mut Window, cx: &mut Cx) {
        self.check = Default::default();
        if let Some(edit) = self.board_ui.editor.take() {
            if self.s.status.clips.contains(&edit.clip.id) {
                self.stop_sound(edit.clip.id);
            }
        }
        self.error.clear();
        w.focus(&self.focus, cx);
    }
    fn save_pad(&mut self, cx: &mut Cx) {
        let Some(edit) = &self.board_ui.editor else {
            return;
        };
        let mut updated = edit.clip.clone();
        updated.name = edit.name.read(cx).content.trim().to_owned();
        updated.settings.emoji = edit.emoji.read(cx).content.trim().to_owned();
        if updated.name.is_empty() {
            self.error = "Name this sound first.".into();
            return;
        }
        let mut bank = self.s.bank.clone();
        if let Err(e) = bank.update(updated) {
            self.error = e;
            return;
        }
        self.change_board(bank, cx)
    }
    fn replace_sound(&mut self, cx: &mut Cx) {
        if self.s.simulated {
            return;
        }
        let Some(edit) = &self.board_ui.editor else {
            return;
        };
        let id = edit.clip.id;
        self.work(
            "Reading sound…",
            cx,
            move |_| {
                audio_dialog()
                    .pick_file()
                    .map(|path| sounds::decode(&path, id))
                    .transpose()
            },
            |v, clip, _| {
                if let (Some(mut clip), Some(edit)) = (clip, v.board_ui.editor.as_mut()) {
                    clip.settings = edit.clip.settings.clone();
                    clip.settings.start = 0.;
                    clip.settings.end = 1.;
                    clip.settings.fade_in = 0.;
                    clip.settings.fade_out = 0.;
                    edit.clip = clip;
                }
            },
        );
    }

    pub(super) fn pad_editor(&self, edit: &PadEdit, cx: &Cx) -> Div {
        let clip = &edit.clip;
        let cfg = &clip.settings;
        let id = clip.id;
        let channel = self
            .board_channel()
            .map(|i| self.s.p().channels[i].bus.name.as_str())
            .unwrap_or("soundboard channel");
        let header = row()
            .gap(px(8.))
            .flex_wrap()
            .child(action(cx, "Back", "chevron-left", false, |v, w, cx| {
                v.close_pad(w, cx)
            }))
            .child(bold("Edit sound").text_size(px(17.)))
            .child(space())
            .child(action(cx, "Delete", "trash-2", false, move |v, _, _| {
                v.open(Panel::ConfirmPad(id))
            }))
            .child(action(cx, "Save changes", "check", true, |v, _, cx| {
                v.save_pad(cx)
            }));
        let mut palette = row().gap(px(8.)).flex_wrap();
        for (index, color) in COLORS.iter().copied().enumerate() {
            palette = palette.child(tap(
                cx,
                format!("Pad color {index}"),
                row()
                    .size(px(25.))
                    .rounded(px(7.))
                    .bg(rgb(color))
                    .justify_center()
                    .when(index == cfg.color, |d| d.child(icon("check", 16., INK))),
                move |v, _, _| {
                    if let Some(edit) = v.board_ui.editor.as_mut() {
                        edit.clip.settings.color = index;
                    }
                },
            ));
        }
        let fields = row()
            .gap(px(12.))
            .flex_wrap()
            .child(
                col()
                    .gap(px(5.))
                    .min_w(px(154.))
                    .flex_1()
                    .child(small("Name"))
                    .child(edit.name.clone()),
            )
            .child(
                col()
                    .gap(px(5.))
                    .w(px(106.))
                    .child(small("Emoji"))
                    .child(edit.emoji.clone()),
            )
            .child(col().gap(px(8.)).child(small("Pad color")).child(palette));
        let mut modes = row()
            .flex_wrap()
            .gap(px(7.))
            .child(bold("Playback").w(px(90.)));
        for (mode, label) in MODES {
            modes = modes.child(action(cx, label, "", cfg.mode == mode, move |v, _, _| {
                if let Some(edit) = v.board_ui.editor.as_mut() {
                    edit.clip.settings.mode = mode;
                }
            }));
        }
        let detail = match cfg.mode {
            PlaybackMode::PlayStop => "Press again to stop the sound.",
            PlaybackMode::Loop => "Repeat continuously until you press the pad again.",
            PlaybackMode::Restart => "Press again to start from the beginning.",
            PlaybackMode::Multi => "Layer repeated plays of this sound when Allow overlap is on.",
        };
        let mut categories = row()
            .gap(px(7.))
            .flex_wrap()
            .child(bold("Category").w(px(90.)));
        for category in self.board_categories() {
            let chosen = category == cfg.category;
            let label = category.clone().unwrap_or_else(|| "Uncategorized".into());
            categories = categories.child(tap(
                cx,
                format!("Pick category {category:?}"),
                row()
                    .px(px(11.))
                    .h(px(32.))
                    .rounded(px(8.))
                    .bg(rgb(if chosen { PURPLE } else { HEAD }))
                    .text_color(rgb(if chosen { INK } else { TEXT }))
                    .child(txt(label).max_w(px(190.))),
                move |v, _, _| {
                    if let Some(edit) = v.board_ui.editor.as_mut() {
                        edit.clip.settings.category = category.clone();
                    }
                },
            ));
        }
        let binding = if edit.recording {
            "Press keys…".to_string()
        } else {
            cfg.hotkey
                .clone()
                .unwrap_or_else(|| "Assign shortcut".into())
        };
        let keys = row()
            .gap(px(8.))
            .flex_wrap()
            .child(bold("Hotkey").w(px(90.)))
            .child(action(
                cx,
                binding,
                "keyboard",
                edit.recording,
                |v, w, cx| {
                    if let Some(edit) = v.board_ui.editor.as_mut() {
                        edit.recording = !edit.recording;
                    }
                    w.focus(&v.focus, cx);
                },
            ))
            .when(cfg.hotkey.is_some(), |d| {
                d.child(tool(cx, "Clear shortcut", "x", |v, _, _| {
                    if let Some(edit) = v.board_ui.editor.as_mut() {
                        edit.clip.settings.hotkey = None;
                        edit.recording = false;
                    }
                }))
            })
            .child(small("Letters, numbers or F keys · Ctrl / Shift / Alt"));
        let transport = row()
            .gap(px(8.))
            .flex_wrap()
            .child(action(
                cx,
                if self.is_previewing() {
                    "Stop preview"
                } else {
                    "Preview"
                },
                "headphones",
                false,
                |v, _, cx| {
                    let pad = v.board_ui.editor.as_ref().map(|edit| edit.clip.clone());
                    v.monitor_preview(pad, cx)
                },
            ))
            .child(action(
                cx,
                format!("Play on {channel}"),
                "play",
                false,
                |v, _, _| {
                    if let Some(edit) = &v.board_ui.editor {
                        let mut draft = edit.clip.clone();
                        draft.settings.mode = PlaybackMode::Restart;
                        v.check = Default::default();
                        v.toast(v.s.play_draft(&draft));
                    }
                },
            ))
            .child(tool(cx, "Stop sound", "square-stop", move |v, _, _| {
                v.check = Default::default();
                v.stop_sound(id)
            }))
            .child(small(format!(
                "{:.2} s  /  {:.2} s",
                clip.duration(),
                clip.seconds
            )))
            .child(space())
            .child(action(
                cx,
                "Replace file",
                "folder-open",
                false,
                |v, _, cx| v.replace_sound(cx),
            ));
        let mut timeline = card()
            .gap(px(7.))
            .child(transport)
            .child(
                small(format!(
                    "Preview → {}   ·   Play on {channel} goes to all connected mixes.",
                    self.s
                        .p()
                        .monitor
                        .as_ref()
                        .map_or("Choose a listening device", |d| d.name.as_str())
                ))
                .text_color(rgb(AMBER)),
            )
            .child(self.waveform(clip));
        for (param, label, value) in [
            (EditParam::Start, "Start", cfg.start),
            (EditParam::End, "End", cfg.end),
            (EditParam::FadeIn, "Fade in", cfg.fade_in),
            (EditParam::FadeOut, "Fade out", cfg.fade_out),
            (EditParam::Volume, "Volume", cfg.volume),
        ] {
            let display = if param == EditParam::Volume {
                format!("{:.0}%", value * 100.)
            } else {
                format!("{:.3} s", value * clip.seconds)
            };
            timeline = timeline.child(
                row()
                    .gap(px(14.))
                    .child(txt(label).w(px(72.)))
                    .child(self.slider(cx, Slider::Board(param), value, None, false))
                    .child(small(display).w(px(77.)).text_right())
                    .child(tool(
                        cx,
                        format!("Reset {label}"),
                        "undo-2",
                        move |v, _, _| {
                            v.set_board_param(
                                param,
                                if matches!(param, EditParam::End | EditParam::Volume) {
                                    1.
                                } else {
                                    0.
                                },
                            )
                        },
                    )),
            );
        }
        col()
            .gap(px(10.))
            .flex_shrink_0()
            .child(header)
            .child(
                card()
                    .gap(px(11.))
                    .child(fields)
                    .child(modes)
                    .child(note(detail))
                    .child(categories)
                    .child(keys),
            )
            .child(timeline)
    }

    fn waveform(&self, clip: &Clip) -> Div {
        let cfg = &clip.settings;
        let color = COLORS[cfg.color];
        let progress = self
            .s
            .status
            .clip_progress
            .iter()
            .rev()
            .find(|(id, _)| *id == clip.id)
            .map(|(_, p)| cfg.start + p * (cfg.end - cfg.start));
        let mut waveform = row()
            .h(px(70.))
            .bg(rgb(SIDE))
            .gap(px(1.))
            .rounded(px(8.))
            .px(px(6.))
            .overflow_hidden();
        for (i, peak) in clip.waveform.iter().enumerate() {
            let t = (i as f32 + 0.5) / clip.waveform.len() as f32;
            let gain = if t < cfg.start || t > cfg.end {
                0.
            } else {
                ((t - cfg.start) / cfg.fade_in.max(0.0001)).min(1.)
                    * ((cfg.end - t) / cfg.fade_out.max(0.0001)).min(1.)
            };
            let c = if gain <= 0. {
                LINE
            } else if progress.is_some_and(|p| t <= p) {
                MINT
            } else {
                color
            };
            waveform = waveform.child(
                div()
                    .flex_1()
                    .h(px(3.
                        + 56.
                            * peak.min(1.).sqrt()
                            * if gain > 0. { gain } else { 0.6 }))
                    .rounded(px(2.))
                    .bg(rgb(c)),
            );
        }
        waveform
    }

    pub(super) fn add_sounds(
        &mut self,
        files: Option<Vec<PathBuf>>,
        category: Option<String>,
        cx: &mut Cx,
    ) {
        if self.s.simulated {
            return;
        }
        self.work(
            "Reading sounds…",
            cx,
            move |s| {
                let Some(files) = files.or_else(|| audio_dialog().pick_files()) else {
                    return Ok(None);
                };
                let mut bank = s.bank.clone();
                let mut pending = Vec::new();
                let mut warnings = Vec::new();
                for path in files.iter().take(32) {
                    match bank.add(path) {
                        Ok(clip) => pending.push(clip.id),
                        Err(e) => warnings.push(format!(
                            "{} · {e}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        )),
                    }
                }
                if files.len() > 32 {
                    warnings.push("Only the first 32 files were read.".into())
                }
                if pending.is_empty() {
                    return Err(warnings
                        .into_iter()
                        .next()
                        .unwrap_or_else(|| "No sounds to add.".into()));
                }
                Ok(Some(Review {
                    bank,
                    pending,
                    category,
                    warnings,
                }))
            },
            |v, review, _| v.board_ui.review = review,
        )
    }

    pub(super) fn review_sounds(&self, review: &Review, cx: &Cx) -> Div {
        let mut page = col().flex_shrink_0().gap(px(10.)).child(
            row()
                .gap(px(9.))
                .flex_wrap()
                .child(section(format!("Review {} sounds", review.pending.len())))
                .child(space())
                .child(action(cx, "Cancel", "x", false, |v, _, _| {
                    v.board_ui.review = None
                }))
                .child(action(cx, "Add to board", "check", true, |v, _, cx| {
                    let Some(review) = &v.board_ui.review else {
                        return;
                    };
                    let mut bank = review.bank.clone();
                    for id in &review.pending {
                        bank.move_pad(*id, review.category.clone(), None);
                    }
                    if let Some(category) = bank
                        .settings
                        .categories
                        .iter_mut()
                        .find(|c| Some(&c.name) == review.category.as_ref())
                    {
                        category.collapsed = false
                    } else {
                        bank.settings.uncategorized_collapsed = false;
                    }
                    v.change_board(bank, cx);
                })),
        );
        let mut categories = row().gap(px(7.)).flex_wrap().child(small("Add to"));
        for group in self.board_categories() {
            categories = categories.child(action(
                cx,
                group.clone().unwrap_or_else(|| "Uncategorized".into()),
                "",
                group == review.category,
                move |v, _, _| {
                    if let Some(review) = v.board_ui.review.as_mut() {
                        review.category = group.clone();
                    }
                },
            ));
        }
        page=page.child(categories).child(note("Audio is copied into the board. You can move or delete the original files after saving."));
        for warning in &review.warnings {
            page = page.child(note(warning.clone()).text_color(rgb(AMBER)));
        }
        for &id in &review.pending {
            if let Ok(clip) = review.bank.clip(id) {
                page = page.child(
                    row()
                        .bg(rgb(CARD))
                        .rounded(px(9.))
                        .p(px(8.))
                        .gap(px(10.))
                        .child(icon("audio-lines", 20., PURPLE))
                        .child(txt(clip.name.clone()).flex_1())
                        .child(small(format!("{:.2} s", clip.seconds)))
                        .child(tool(cx, format!("Skip file {id}"), "x", move |v, _, _| {
                            if let Some(review) = v.board_ui.review.as_mut() {
                                review.bank.remove(id);
                                review.pending.retain(|i| *i != id);
                                if review.pending.is_empty() {
                                    v.board_ui.review = None;
                                }
                            }
                        })),
                );
            }
        }
        page
    }
}
