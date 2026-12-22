use super::*;
use hypewave::archive::Document;
use rfd::FileDialog;
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub enum SettingsPage {
    #[default]
    General,
    Devices,
    Effects,
    Ducking,
    Obs,
    Backups,
    Help,
    Network,
    Deck,
    Updates,
}
impl Mixer {
    pub fn settings(&self, cx: &Cx) -> Div {
        use SettingsPage::*;
        let mut nav = col().w(px(162.)).gap(px(3.)).flex_shrink_0();
        for (page, label, glyph) in [
            (General, "General", "settings"),
            (Devices, "Audio devices", "monitor-speaker"),
            (Effects, "Effects", "audio-waveform"),
            (Ducking, "Ducking", "sliders-horizontal"),
            (Obs, "OBS Studio", "radio"),
            (Backups, "Backups", "undo-2"),
            (Help, "Help", "book-open"),
            (Network, "Network audio", "radio"),
            (Deck, "Stream Deck", "keyboard"),
            (Updates, "Updates", "download"),
        ] {
            let selected = self.settings_page == page;
            nav = nav.child(tap(
                cx,
                format!("settings-{label}"),
                row()
                    .rounded(px(7.))
                    .px(px(7.))
                    .gap(px(10.))
                    .h(px(38.))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .when(selected, |d| d.bg(rgb(HEAD)))
                    .child(
                        div()
                            .w(px(3.))
                            .h(px(16.))
                            .rounded_full()
                            .when(selected, |d| d.bg(rgb(PURPLE))),
                    )
                    .child(icon(glyph, 16., if selected { PURPLE } else { TEXT }))
                    .child(txt(label)),
                move |v, _, cx| {
                    v.settings_page = page;
                    v.obs_tick(cx);
                    if page == Effects {
                        v.refresh_plugins(cx)
                    }
                    if page == Backups {
                        v.refresh_backups(cx)
                    }
                },
            ));
        }
        let body=match self.settings_page {
            General => self.general_settings(cx),
            Ducking => col().gap(px(12.)).child(section("Ducking")).child(self.duck_settings(cx)),
            Devices=>self.device_settings(cx),
            Effects=>self.plugin_manager(cx),
            Backups=>self.backup_settings(cx),
            Obs=>self.obs_settings(cx),
            Network=>self.peer_settings(cx),
            Deck=>self.stream_deck_controls(cx),
            Updates=>self.update_settings(cx),
            Help=>col().gap(px(12.)).child(section("Learn HYPEWave"))
                .child(note("Get help with monitoring, app audio, stream outputs and music-free VOD tracks."))
                .child(action(cx,"Open guides","book-open",false,|v,_,_|v.navigate(Page::Guides)))
                .child(action(cx,"Set up streaming or recording","radio",false,|v,_,_|v.open_broadcast()))
                .child(action(cx,"Walk through setup","sliders-horizontal",false,|v,_,_|v.begin_setup()))
                .child(section("Additional resources"))
                .child(action(cx,"Save health report","save",false,|v,_,cx|v.save_health_report(cx)))
                .child(note("Saves audio counters and version details locally. Excludes names, paths, recordings and plugin settings."))
                .child(action(cx,"View session log","activity",false,|v,_,_|v.open(Panel::Log)))
                .child(action(cx,"Third-party notices","book-open",false,|v,_,_|v.open(Panel::Licenses)))
                .child(section("About"))
                .child(note(concat!("HYPEWave  ",env!("CARGO_PKG_VERSION"),"  ·  GPUI")))
                .child(note("Offline documentation, the source code and third-party notices are included with the release.")),
        };
        row()
            .items_start()
            .gap(px(18.))
            .min_h(px(415.))
            .child(nav)
            .child(div().flex_1().min_w_0().child(body))
    }
    fn general_settings(&self, cx: &Cx) -> Div {
        let w = &self.s.w;
        let mut body = col()
            .gap(px(10.))
            .child(section("Workspace"))
            .child(
                row()
                    .gap(px(8.))
                    .child(action(
                        cx,
                        "Set up mixer",
                        "sliders-horizontal",
                        false,
                        |v, _, _| v.begin_setup(),
                    ))
                    .child(action(
                        cx,
                        "Import or export",
                        "arrow-right-left",
                        false,
                        |v, _, _| v.open(Panel::Files),
                    ))
                    .child(action(cx, "Auto-detect", "scan-search", false, |v, _, _| {
                        v.open(Panel::Auto)
                    })),
            )
            .child(
                card()
                    .child(toggle(cx, "Compact mixer", w.profile.compact, |v, _, _| {
                        v.s.w.profile.compact = !v.s.p().compact;
                        v.changed()
                    }))
                    .child(toggle(cx, "Hide idle send sliders", w.profile.hide_sliders, |v, _, _| {
                        v.s.w.profile.hide_sliders = !v.s.p().hide_sliders;
                        v.changed()
                    }))
                    .child(toggle(
                        cx,
                        "Show sidebar labels",
                        !w.profile.collapsed,
                        |v, _, _| {
                            v.s.w.profile.collapsed = !v.s.p().collapsed;
                            v.changed()
                        },
                    )),
            )
            .child(self.preferences(cx))
            .child(section("Automation"))
            .child(
                card()
                    .child(toggle(cx, "Local agent control", w.agent, |v, _, _| {
                        if !v.s.simulated {
                            v.enable_agent(!v.s.w.agent)
                        }
                    }))
                    .child(note(
                        "Allow programs running as you to read app and mixer names, edit routing and effects, and play sounds. Use HYPEWave --mcp or --control help. Close dialogs before editing.",
                    )),
            )
            .child(section("Privacy"))
            .child(
                card()
                    .child(toggle(
                        cx,
                        "Share basic usage counts",
                        w.usage.unwrap_or(true),
                        |v, _, _| v.choose_usage(!v.s.w.usage.unwrap_or(true)),
                    ))
                    .child(note(usage::origin().map_or_else(
                        || "This build has no analytics server. No usage data leaves this computer. Privacy and agent permissions stay out of backups.".into(),
                        |origin| {
                            format!(
                                "Every 15 minutes, {} receives a random install ID, OS family and version after you save your choice. No audio or mixer settings.",
                                origin
                            )
                        },
                    ))),
            )
            .child(section("Reset"));
        if self.s.last.is_some() {
            body = body.child(action(
                cx,
                "Restore previous mixer",
                "undo-2",
                false,
                |v, _, cx| {
                    if let Some(p) = v.s.last.clone() {
                        v.use_layout(p, cx)
                    }
                },
            ))
        }
        body.child(
            action(
                cx,
                "Restore default workspace",
                "undo-2",
                false,
                |v, _, _| v.open(Panel::Reset),
            )
            .text_color(rgb(RED)),
        )
        .child(small(concat!(
            "HYPEWave  ",
            env!("CARGO_PKG_VERSION"),
            "  ·  GPUI"
        )))
    }
    fn device_settings(&self, cx: &Cx) -> Div {
        let stats = &self.s.status;
        let mut body = col()
            .gap(px(9.))
            .child(section("Audio engine"))
            .child(
                card().children(
                    [
                        ("Sample rate", "48,000 Hz · stereo".to_owned()),
                        ("Processing block", "240 frames · 5 ms".to_owned()),
                        ("Dropped frames", stats.dropped.to_string()),
                        ("Buffer underruns", stats.underruns.to_string()),
                        ("Device glitches", stats.glitches.to_string()),
                    ]
                    .into_iter()
                    .map(|(name, value)| {
                        row()
                            .h(px(23.))
                            .child(txt(name))
                            .child(space())
                            .child(small(value))
                    }),
                ),
            )
            .child(
                row()
                    .gap(px(7.))
                    .child(action(cx, "Virtual devices", "cable", false, |v, _, _| {
                        v.open(Panel::Cables)
                    }))
                    .child(action(cx, "Refresh", "refresh-cw", false, |v, _, cx| {
                        v.refresh(cx)
                    })),
            );
        for (label, list) in [
            ("Playback devices", &self.s.inventory.outputs),
            ("Recording devices", &self.s.inventory.inputs),
        ] {
            body = body
                .child(section(label))
                .child(card().children(list.iter().map(|d| {
                    row()
                        .h(px(27.))
                        .child(txt(d.name.clone()).flex_1())
                        .when(d.default, |r| {
                            r.child(small("System default").text_color(rgb(MINT)))
                        })
                })));
        }
        body
    }
    fn auto_changed(&mut self) {
        self.s.sync();
        self.changed();
        self.scan_due = Instant::now()
    }
    pub fn auto_panel(&self, cx: &Cx) -> Div {
        let p = self.s.p();
        let a = &p.auto;
        let mut form = col()
            .gap(px(10.))
            .child(toggle(
                cx,
                "Automatically connect running apps",
                a.enabled,
                |v, _, _| {
                    v.s.w.profile.auto.enabled = !v.s.p().auto.enabled;
                    v.auto_changed()
                },
            ))
            .child(note(
                "Checks running apps every five seconds while enabled. Manual assignments come first. Customize matches with comma-separated app names.",
            ))
            .child(toggle(
                cx,
                "Only match apps saved in this mixer",
                a.linked_only,
                |v, _, _| {
                    v.s.w.profile.auto.linked_only = !v.s.p().auto.linked_only;
                    v.auto_changed()
                },
            ));
        if !self.scan_error.is_empty() {
            form = form.child(note(self.scan_error.clone()).text_color(rgb(RED)))
        }
        for (g, (key, title, _)) in GROUPS.into_iter().enumerate() {
            let rule = &a.rules[key];
            let matched = detection::target(p, g)
                .map(|i| p.channels[i].bus.name.as_str())
                .unwrap_or("No unique channel");
            let mut choice = row().flex_wrap().gap(px(5.));
            for (k, b) in std::iter::once(None)
                .chain(p.channels.iter().map(Some))
                .enumerate()
            {
                let id = b.map_or(String::new(), |c| c.uid.clone());
                let selected = rule.target == id;
                choice = choice.child(tap(
                    cx,
                    format!("Destination {g} {k}"),
                    row()
                        .h(px(28.))
                        .rounded(px(7.))
                        .px(px(9.))
                        .bg(rgb(if selected { PURPLE } else { HEAD }))
                        .text_color(rgb(if selected { INK } else { TEXT }))
                        .child(
                            txt(b.map_or_else(|| "Auto".into(), |c| c.bus.name.clone()))
                                .max_w(px(160.)),
                        ),
                    move |v, _, _| {
                        v.s.w.profile.auto.rules.get_mut(key).unwrap().target = id.clone();
                        v.auto_changed()
                    },
                ))
            }
            form = form.child(
                card()
                    .child(toggle(cx, title, rule.enabled, move |v, _, _| {
                        let r = v.s.w.profile.auto.rules.get_mut(key).unwrap();
                        r.enabled = !r.enabled;
                        v.auto_changed()
                    }))
                    .child(small(format!("Route to  ·  {matched}")))
                    .child(choice)
                    .child(
                        row()
                            .gap(px(9.))
                            .child(
                                txt(if rule.names.is_empty() {
                                    "Add app names".into()
                                } else {
                                    rule.names.clone()
                                })
                                .flex_1(),
                            )
                            .child(tool(
                                cx,
                                format!("Edit {title}"),
                                "pencil",
                                move |v, w, cx| v.start_text(Field::Rule(g), w, cx),
                            )),
                    ),
            );
        }
        form.child(section("Never connect automatically")).child(
            row()
                .gap(px(7.))
                .child(
                    txt(if a.excluded.is_empty() {
                        "No exclusions".into()
                    } else {
                        a.excluded.clone()
                    })
                    .flex_1(),
                )
                .child(tool(cx, "Edit exclusions", "pencil", |v, w, cx| {
                    v.start_text(Field::Excluded, w, cx)
                })),
        )
    }
    pub fn offer_cable(&self) -> bool {
        #[cfg(windows)]
        if !self.s.w.cable_dismissed && self.page == Page::Mixer {
            return self.installing
                || self.s.w.finish_cables
                || self
                    .s
                    .cables
                    .as_ref()
                    .is_some_and(|c| c.installer.is_some());
        }
        false
    }
    pub fn cable_banner(&self, cx: &Cx) -> Div {
        let msg = if self.installing {
            self.usb.clone()
        } else if self.restart {
            "Restart Windows to finish virtual cable setup.".into()
        } else if self.s.w.finish_cables {
            "Choose how many virtual cables to connect.".into()
        } else {
            "Send a mix to OBS or Discord with a virtual cable.".into()
        };
        row()
            .flex_shrink_0()
            .mx(px(20.))
            .mb(px(10.))
            .gap(px(10.))
            .bg(rgb(HEAD))
            .rounded(px(9.))
            .py(px(5.))
            .px(px(11.))
            .child(icon("cable", 17., PURPLE))
            .child(txt(msg).flex_1())
            .child(
                action(
                    cx,
                    if self.installing {
                        "View progress"
                    } else {
                        "Set up cables"
                    },
                    "",
                    false,
                    |v, _, _| v.open(Panel::Cables),
                )
                .text_color(rgb(PURPLE)),
            )
            .child(tool(cx, "Hide cable reminder", "x", |v, _, _| {
                v.s.w.cable_dismissed = true;
                v.changed()
            }))
    }
    pub fn cable_panel(&self, cx: &Cx) -> Div {
        let mut body = col()
            .gap(px(11.))
            .child(section("Connect to another app"))
            .child(note(
                "Choose a cable’s playback side as a mix output. In OBS or your chat app, choose the recording side as its microphone. Use different cables for incoming and outgoing sound to avoid feedback.",
            ))
            .child(
                row()
                    .child(section("Temporary cables"))
                    .child(space())
                    .child(tool(cx, "Check virtual devices", "refresh-cw", |v, _, cx| {
                        v.refresh(cx)
                    })),
            );
        if let Some(c) = &self.s.cables {
            body = body.child(note(c.message.clone()));
            #[cfg(windows)]
            {
                if self.installing || self.restart || !self.usb.is_empty() {
                    body = body.child(note(self.usb.clone()).text_color(rgb(PURPLE)))
                }
                if let Some(pkg) = &c.installer {
                    if !self.installing && !self.restart {
                        body = body.child(
                            card()
                                .child(bold(format!(
                                    "USB/IP for Windows  {}  ·  {}  ·  {:.1} MB",
                                    pkg.version,
                                    pkg.architecture,
                                    pkg.bytes as f64 / 1_000_000.
                                )))
                                .child(note(
                                    "Downloads usbip-win2 from its official GitHub release, verifies the file and requests administrator approval. This installs a system driver. USB devices may briefly reconnect and Windows may need a restart. Save your work first.",
                                ))
                                .child(action(
                                    cx,
                                    "Download and install",
                                    "download",
                                    true,
                                    |v, _, cx| v.install(cx),
                                )),
                        );
                    }
                }
            }
            if self.connecting_cables() {
                body = body.child(note("Connecting the cables from last time…"))
            } else if c.supported && !self.restart && !self.installing {
                body = body
                    .child(
                        row()
                            .gap(px(9.))
                            .child(tool(cx, "Fewer cables", "minus", |v, _, _| {
                                v.count = v.count.saturating_sub(1)
                            }))
                            .child(bold(self.count.to_string()))
                            .child(tool(cx, "More cables", "plus", |v, _, _| {
                                v.count = (v.count + 1).min(5)
                            }))
                            .child(space())
                            .child(action(cx, "Apply cables", "check", true, |v, _, cx| {
                                let n = v.count;
                                v.work(
                                    "Connecting cables…",
                                    cx,
                                    move |s| Ok(s.resize(n)),
                                    |v, r, _| {
                                        v.toast(r);
                                        v.refresh_stream_choices();
                                        v.changed()
                                    },
                                )
                            })),
                    )
                    .child(note(format!(
                        "{} connected. HYPEWave reconnects the same number when it opens and releases them when it quits. Select zero to stop using cables.",
                        c.count
                    )));
            }
        }
        body.child(section("Available outputs"))
            .children(self.s.inventory.outputs.iter().map(|d| {
                row()
                    .gap(px(9.))
                    .child(icon("speaker", 15., DIM))
                    .child(txt(d.name.clone()))
            }))
            .child(section("Available inputs"))
            .children(self.s.inventory.inputs.iter().map(|d| {
                row()
                    .gap(px(9.))
                    .child(icon("mic", 15., DIM))
                    .child(txt(d.name.clone()))
            }))
    }
    #[cfg(windows)]
    fn install(&mut self, cx: &mut Cx) {
        use hypewave::virtuals::{SetupOutcome, SetupProgress};
        if self.installing || self.restart || self.s.simulated {
            return;
        }
        self.installing = true;
        self.usb = "Preparing download…".into();
        self.error.clear();
        let s = self.s.clone();
        let (tx, rx) = async_channel::unbounded();
        let job = background(cx, move || {
            s.setup_usbip(|p| tx.try_send(p).map_err(|_| "HYPEWave closed.".into()))
        });
        cx.spawn(async move |this, cx| {
            while let Ok(progress) = rx.recv().await {
                if this
                    .update(cx, |v, cx| {
                        v.usb = match progress {
                            SetupProgress::Downloading { percent } => {
                                format!("Downloading usbip-win2  ·  {percent}%")
                            }
                            SetupProgress::Verifying => "Verifying download and publisher…".into(),
                            SetupProgress::Installing => {
                                "Approve the Windows prompt to finish installation.".into()
                            }
                        };
                        cx.notify()
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                v.installing = false;
                match result {
                    Ok(outcome) => {
                        v.restart = outcome == SetupOutcome::Restart;
                        v.installed = true;
                        v.usb = if v.restart {
                            "Restart Windows to finish setting up virtual cables.".into()
                        } else {
                            "Installation complete. Check devices and choose a cable count.".into()
                        };
                    }
                    Err(e) => {
                        v.usb.clear();
                        v.error = e
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
}
impl Mixer {
    fn import_file(&mut self, kind: Import, cx: &mut Cx) {
        if self.s.simulated {
            return;
        }
        self.work(
            "Reading settings…",
            cx,
            move |s| {
                let path = match kind {
                    Import::Backup => FileDialog::new()
                        .add_filter("HYPEWave", &["hypewave"])
                        .pick_file(),
                    Import::Wave => FileDialog::new()
                        .add_filter("Wave Link settings", &["json"])
                        .pick_file(),
                    Import::Installed => Some(
                        hypewave::wave::installed()
                            .ok_or("No Wave Link settings found. Choose Settings.json instead.")?,
                    ),
                };
                let Some(path) = path else { return Ok(None) };
                s.discover();
                storage::preview(kind, &path, &s.inventory, &s.plugins).map(Some)
            },
            |v, result, _| {
                if let Some(preview) = result {
                    v.include_mixer = preview.profile.is_some();
                    v.link = false;
                    v.trust_effects = false;
                    v.how = if preview.bank.is_some() && v.s.bank.clips().is_empty() {
                        BoardAction::Replace
                    } else if !v.include_mixer {
                        BoardAction::Append
                    } else {
                        BoardAction::Keep
                    };
                    v.preview = Some(preview);
                    v.open(Panel::Preview);
                }
            },
        )
    }
    fn export_file(&mut self, mixer: bool, board: bool, cx: &mut Cx) {
        if self.s.simulated {
            return;
        }
        self.work(
            "Saving backup…",
            cx,
            move |s| {
                let name = match (mixer, board) {
                    (true, true) => "HYPEWave",
                    (true, false) => "Mixer",
                    _ => "Soundboard",
                };
                let Some(mut path) = FileDialog::new()
                    .add_filter("HYPEWave", &["hypewave"])
                    .set_file_name(format!("{name}.hypewave"))
                    .save_file()
                else {
                    return Ok(false);
                };
                if path.extension().is_none() {
                    path.set_extension("hypewave");
                    if path.exists() {
                        return Err("This backup already exists. Choose the complete file name to confirm replacement.".into());
                    }
                }
                let doc = Document {
                    mixer: if mixer { Some(storage::portable(s.p())?) } else { None },
                    board: board.then(|| s.bank.clone()),
                    overlap: s.p().overlap,
                };
                doc.save(&path)?;
                Ok(true)
            },
            |v, saved, _| {
                if saved {
                    v.info = "Backup saved.".into()
                }
            },
        )
    }
    pub fn file_panel(&self, panel: Panel, cx: &Cx) -> Div {
        let mut form = col().gap(px(12.));
        if panel == Panel::Preview {
            let Some(data) = &self.preview else {
                return form.child(note("Choose a file first."));
            };
            if let Some(p) = &data.profile {
                form = form.child(
                    card()
                        .child(toggle(
                            cx,
                            "Replace mixer",
                            self.include_mixer,
                            |v, _, _| v.include_mixer = !v.include_mixer,
                        ))
                        .child(note(format!(
                            "{} channels and {} mixes · {}",
                            p.channels.len(),
                            p.mixes.len(),
                            p.mixes
                                .iter()
                                .map(|m| m.name.clone())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ))),
                );
                if self.include_mixer
                    && (p.auto.enabled || p.channels.iter().any(|c| !c.linked.is_empty()))
                {
                    form = form.child(toggle(
                        cx,
                        "Reconnect matching apps automatically",
                        self.link,
                        |v, _, _| v.link = !v.link,
                    ))
                }
                if self.include_mixer {
                    let effects = p
                        .channels
                        .iter()
                        .flat_map(|c| &c.inserts)
                        .filter(|fx| fx.active())
                        .map(|fx| fx.name.as_str())
                        .collect::<Vec<_>>();
                    if !effects.is_empty() {
                        form = form.child(
                            card()
                                .child(toggle(
                                    cx,
                                    "Enable trusted effects",
                                    self.trust_effects,
                                    |v, _, _| v.trust_effects = !v.trust_effects,
                                ))
                                .child(note(effects.join("  ·  ")))
                                .child(note(
                                    "Leave off to import effects bypassed. You can enable them individually from Audio effects.",
                                )),
                        );
                    }
                }
            }
            if let Some(bank) = &data.bank {
                form = form.child(section(format!(
                    "Soundboard  ·  {} sounds",
                    bank.clips().len()
                )));
                for (how, title, detail) in [
                    (
                        BoardAction::Keep,
                        "Keep current board",
                        "Skip the imported sounds",
                    ),
                    (
                        BoardAction::Append,
                        "Add sounds",
                        "Keep existing sounds and add these pads",
                    ),
                    (
                        BoardAction::Replace,
                        "Replace board",
                        "Remove current pads and load this board",
                    ),
                ] {
                    form = form.child(option(
                        cx,
                        title,
                        title,
                        detail,
                        self.how == how,
                        move |v, _, _| v.how = how,
                    ));
                }
            }
            for msg in &data.warnings {
                form = form.child(note(msg.clone()).text_color(rgb(AMBER)))
            }
            return form.child(action(
                cx,
                "Import selection",
                "download",
                true,
                |v, _, cx| {
                    let Some(data) = v.preview.clone() else {
                        return;
                    };
                    let (m, b, link, trust) = (v.include_mixer, v.how, v.link, v.trust_effects);
                    v.work(
                        "Importing…",
                        cx,
                        move |s| s.import(data, m, b, link, trust),
                        move |v, _, _| {
                            v.preview = None;
                            if b != BoardAction::Keep {
                                v.board_ui = Default::default();
                            }
                            v.navigate(if m { Page::Mixer } else { Page::Board });
                            v.info = "Import complete.".into();
                            v.changed()
                        },
                    )
                },
            ));
        }
        if panel == Panel::Offer {
            form = form
                .child(note(
                    "Wave Link settings were found on this computer. Review the channels, output assignments, effects and sounds before you import. Wave Link stays unchanged.",
                ))
                .child(note(
                    "You can also import later from Settings → Import or export.",
                ))
        } else {
            form = form
                .child(section("HYPEWave backup"))
                .child(action(
                    cx,
                    "Open a .hypewave file",
                    "folder-open",
                    false,
                    |v, _, cx| v.import_file(Import::Backup, cx),
                ))
                .child(note(
                    "Review the mixer and soundboard separately before applying a backup.",
                ))
                .child(section("Wave Link"))
        }
        form = form.child(action(
            cx,
            "Review Wave Link settings",
            "download",
            true,
            |v, _, cx| v.import_file(Import::Installed, cx),
        ));
        if panel == Panel::Offer {
            return form;
        }
        form.child(action(
            cx,
            "Choose Settings.json",
            "folder-open",
            false,
            |v, _, cx| v.import_file(Import::Wave, cx),
        ))
        .child(note(
            "Import from the installed app to include supported local soundboard files. A standalone settings file only imports settings.",
        ))
        .child(section("Export"))
        .child(note(
            "Sounds are packed into one shareable file. Mixer backups include app names and effect settings. They exclude plugin binaries and local permissions.",
        ))
        .child(
            row()
                .gap(px(6.))
                .child(action(cx, "Everything", "save", false, |v, _, cx| {
                    v.export_file(true, true, cx)
                }))
                .child(action(
                    cx,
                    "Mixer only",
                    "sliders-horizontal",
                    false,
                    |v, _, cx| v.export_file(true, false, cx),
                ))
                .child(action(cx, "Soundboard", "audio-lines", false, |v, _, cx| {
                    v.export_file(false, true, cx)
                })),
        )
    }
}

#[path = "soundboard.rs"]
pub(crate) mod soundboard;
