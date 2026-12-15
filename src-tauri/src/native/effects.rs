//! VST editors run in the worker that already owns the live processor.
//! Only the UI thread mutates the profile. Never recreate a live insert on editor close.
use super::*;

#[derive(Clone)]
struct InsertDrag(usize, usize, String);
impl Render for InsertDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .rounded(px(8.))
            .bg(rgb(HEAD))
            .p(px(10.))
            .text_color(rgb(TEXT))
            .child(self.2.clone())
    }
}

fn display_name(name: &str) -> &str {
    if let Some((base, ext)) = name.rsplit_once('.') {
        if ["vst3", "vst", "so", "dll", "au"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
        {
            return base;
        }
    }
    name
}

fn unique_name(items: &[Fx], name: &str) -> String {
    let base = display_name(name);
    let mut proposed = base.to_string();
    let mut n = 1;
    while items
        .iter()
        .any(|fx| fx.name.eq_ignore_ascii_case(&proposed))
    {
        n += 1;
        proposed = format!("{base} ({n})");
    }
    proposed
}

impl Mixer {
    pub(super) fn edit_effect(&mut self, i: usize, j: usize, cx: &mut Cx) {
        let fx = &self.s.p().channels[i].inserts[j];
        if !fx.active()
            || fx
                .path
                .as_deref()
                .is_some_and(plugins::parameter_editor_only)
        {
            self.inspect(i, j, cx);
        } else {
            self.edit_native(i, j, cx)
        }
    }

    pub fn edit_native(&mut self, i: usize, j: usize, cx: &mut Cx) {
        if !self.busy.is_empty() {
            return;
        }
        if self.editing.is_some() {
            self.error = "Close the current plugin window before opening another.".into();
            return;
        }
        let ch = &self.s.p().channels[i];
        if let Err(e) = ch.active_slot(j) {
            self.error = e;
            return;
        }
        let identity = (ch.uid.clone(), ch.inserts[j].path.clone());
        self.editing = Some((i, j));
        self.close_warned = false;
        self.error.clear();
        self.info = "Editing live audio. Close the plugin window to save its settings.".into();
        let s = self.s.clone();
        let job = cx.background_spawn(async move { s.open_editor(i, j)?.wait() });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                v.editing = None;
                v.info.clear();
                match result {
                    Ok(saved) => {
                        let slot =
                            v.s.w
                                .profile
                                .channels
                                .get_mut(i)
                                .filter(|c| c.uid == identity.0)
                                .and_then(|c| c.inserts.get_mut(j))
                                .filter(|fx| fx.path == identity.1);
                        if let Some(fx) = slot {
                            if let Some(state) = saved.state {
                                fx.state = Some(state);
                            } else {
                                v.info="Saved exposed parameters only. This plugin did not return a complete preset.".into();
                            }
                            fx.parameters = saved.parameters;
                            v.changed();
                        } else {
                            v.error =
                                "The original insert is gone. Its settings were not overwritten."
                                    .into();
                        }
                    }
                    Err(e) if v.panel==Some(Panel::Channel(i,true)) && v.field.is_none()
                        && !v.s.simulated && v.s.p().channels.get(i).is_some_and(|ch|ch.uid==identity.0 && ch.inserts.get(j).is_some_and(|f|f.path==identity.1)) => {
                        v.inspect_after(i,j,Some(e),cx);
                    }
                    Err(e) => v.error=format!("{e} Use Parameters for the plugin’s individual controls."),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn select_fx(&mut self, j: usize, multi: bool, range: bool) {
        if let Some(&anchor) = self.fx_selection.first().filter(|_| range) {
            self.fx_selection = (anchor.min(j)..=anchor.max(j)).collect();
        } else if multi {
            if self.fx_selection.contains(&j) {
                self.fx_selection.retain(|k| *k != j)
            } else {
                self.fx_selection.push(j)
            }
        } else {
            self.fx_selection = vec![j]
        }
    }
    fn copy_fx(&mut self, i: usize) {
        if self.fx_selection.is_empty() {
            return;
        }
        self.fx_clipboard = self.s.p().channels[i]
            .inserts
            .iter()
            .enumerate()
            .filter(|(j, _)| self.fx_selection.contains(j))
            .map(|(_, fx)| fx.clone())
            .collect();
        self.info = format!(
            "Copied {} effect(s) with settings.",
            self.fx_clipboard.len()
        );
    }
    fn paste_fx(&mut self, i: usize, cx: &mut Cx) {
        if self.fx_clipboard.is_empty() {
            return;
        }
        let copies = self.fx_clipboard.clone();
        self.update_fx(i, cx, |c| {
            for mut fx in copies {
                fx.name = unique_name(&c.inserts, &fx.name);
                c.inserts.push(fx)
            }
        });
    }
    fn remove_fx(&mut self, i: usize, cx: &mut Cx) {
        if self.fx_selection.is_empty() {
            return;
        }
        let mut indices = std::mem::take(&mut self.fx_selection);
        indices.sort_unstable();
        self.update_fx(i, cx, |c| {
            for j in indices.into_iter().rev() {
                if j < c.inserts.len() {
                    c.inserts.remove(j);
                }
            }
        });
    }
    pub fn effect_key(&mut self, i: usize, e: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let m = e.keystroke.modifiers;
        let cmd = m.control || m.platform;
        match e.keystroke.key.as_str() {
            "a" if cmd => self.fx_selection = (0..self.s.p().channels[i].inserts.len()).collect(),
            "c" if cmd => self.copy_fx(i),
            "v" if cmd => self.paste_fx(i, cx),
            "delete" | "backspace" => self.remove_fx(i, cx),
            "f2" if self.fx_selection.len() == 1 => {
                self.start_text(Field::Effect(i, self.fx_selection[0]), w, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub fn effect_rack(&self, i: usize, cx: &Cx) -> Div {
        let ch = &self.s.p().channels[i];
        let peak = self
            .s
            .status
            .peaks
            .channels
            .get(i)
            .copied()
            .unwrap_or_default();
        let source = ch
            .bus
            .devices
            .first()
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "No source assigned".into());
        let left = col()
            .flex_1()
            .min_w_0()
            .gap(px(10.))
            .child(
                row()
                    .gap(px(13.))
                    .p(px(8.))
                    .child(tile(&ch.bus.kind, 64., false))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap(px(8.))
                            .child(bold(source))
                            .child(self.volume_line(Route::Channel(i), ch.bus.level, peak, cx)),
                    )
                    .child(tool(cx, "Channel settings", "settings", move |v, _, _| {
                        v.open(Panel::Channel(i, false))
                    })),
            )
            .child(self.filters(i, cx))
            .child(self.sound_check(i, cx));
        let mut list = col()
            .min_h(px(478.))
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .bg(rgb(CARD))
            .rounded(px(10.))
            .p(px(12.))
            .child(
                row()
                    .gap(px(5.))
                    .child(section("Software effects"))
                    .child(space())
                    .when(!self.fx_clipboard.is_empty(), |d| {
                        d.child(action(cx, "Paste", "", false, move |v, _, cx| {
                            v.paste_fx(i, cx)
                        }))
                    }),
            );
        let status = &self.s.status;
        if let Some(Some(fault)) = status.plugin_faults.get(i) {
            list = list
                .child(note(fault.clone()).text_color(rgb(RED)))
                .child(action(
                    cx,
                    "Retry effects",
                    "refresh-cw",
                    false,
                    move |v, _, cx| v.update_fx(i, cx, |_| {}),
                ));
        }
        let mut active = 0;
        for (j, fx) in ch.inserts.iter().enumerate() {
            let selected = self.fx_selection.contains(&j);
            let on = fx.active();
            let available = fx.reason.is_none() && fx.path.is_some();
            let detail = if let Some(reason) = &fx.reason {
                reason.clone()
            } else if fx.path.is_none() {
                "Plugin missing".into()
            } else if !on {
                "Bypassed".into()
            } else {
                let state = status.plugin_activity.get(i).and_then(|r| r.get(active));
                active += 1;
                use plugins::Activity::*;
                match state {
                    Some(Changed) => "Processing audio",
                    Some(Unchanged) => "Passing audio unchanged",
                    Some(Bypassed) => "Bypassed after an error",
                    _ => "Waiting for signal",
                }
                .to_owned()
            };
            let title = col()
                .min_w_0()
                .flex_1()
                .cursor_pointer()
                .child(bold(fx.name.clone()))
                .child(small(detail).text_color(rgb(if available { DIM } else { AMBER })))
                .id(("effect-title", j))
                .on_click(cx.listener(move |v, e: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if !v.busy.is_empty() {
                        return;
                    }
                    let m = e.modifiers();
                    v.select_fx(j, m.control || m.platform, m.shift);
                    if e.click_count() == 2 {
                        v.edit_effect(i, j, cx)
                    }
                    cx.notify()
                }))
                .on_drag(InsertDrag(i, j, fx.name.clone()), |drag, _, _, cx| {
                    cx.new(|_| drag.clone())
                });
            let mut line = row()
                .w_full()
                .gap(px(7.))
                .p(px(6.))
                .rounded(px(7.))
                .bg(rgb(if selected { 0x504068 } else { CARD }))
                .hover(|s| s.bg(rgb(HOVER)))
                .child(icon("grip-vertical", 13., MUTED))
                .child(tap(
                    cx,
                    format!("Enable effect {j}"),
                    row()
                        .w(px(36.))
                        .h(px(19.))
                        .px(px(3.))
                        .rounded_full()
                        .bg(rgb(if on { PURPLE } else { MUTED }))
                        .when(on, |d| d.justify_end())
                        .child(div().size(px(13.)).rounded_full().bg(rgb(if on {
                            INK
                        } else {
                            TEXT
                        }))),
                    move |v, _, cx| {
                        if available {
                            v.update_fx(i, cx, |c| c.inserts[j].bypass = !c.inserts[j].bypass)
                        } else {
                            v.error = "Resolve this effect in Settings → Effects first.".into()
                        }
                    },
                ))
                .child(title);
            if available {
                line = line.child(
                    tool(
                        cx,
                        format!("Plugin editor {j}"),
                        "sliders-horizontal",
                        move |v, _, cx| v.edit_effect(i, j, cx),
                    )
                    .when(self.editing == Some((i, j)), |b| b.bg(rgb(PURPLE))),
                );
            }
            list = list.child(
                line.child(tool(
                    cx,
                    format!("Effect options {j}"),
                    "ellipsis-vertical",
                    move |v, _, _| {
                        if v.fx_selection.as_slice() == [j] {
                            v.fx_selection.clear()
                        } else {
                            v.select_fx(j, false, false)
                        }
                    },
                ))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |v, _, _, cx| {
                        if !v.fx_selection.contains(&j) {
                            v.select_fx(j, false, false)
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_drop(cx.listener(move |v, d: &InsertDrag, _, cx| {
                    if d.0 == i
                        && d.1 != j
                        && v.busy.is_empty()
                        && d.1 < v.s.p().channels[i].inserts.len()
                    {
                        v.update_fx(i, cx, |c| {
                            let fx = c.inserts.remove(d.1);
                            c.inserts.insert(j, fx)
                        });
                    }
                })),
            );
            if selected && self.fx_selection.len() == 1 {
                list = list.child(
                    row()
                        .gap(px(4.))
                        .when(available, |d| {
                            d.child(action(cx, "Parameters", "", false, move |v, _, cx| {
                                v.inspect(i, j, cx)
                            }))
                        })
                        .child(tool(cx, "Rename effect", "pencil", move |v, w, cx| {
                            v.start_text(Field::Effect(i, j), w, cx)
                        }))
                        .when(j > 0, |d| {
                            d.child(tool(cx, "Earlier", "arrow-up", move |v, _, cx| {
                                v.update_fx(i, cx, |c| c.inserts.swap(j, j - 1))
                            }))
                        })
                        .when(j + 1 < ch.inserts.len(), |d| {
                            d.child(tool(cx, "Later", "arrow-down", move |v, _, cx| {
                                v.update_fx(i, cx, |c| c.inserts.swap(j, j + 1))
                            }))
                        }),
                );
            }
        }
        if !self.fx_selection.is_empty() {
            list = list.child(
                row()
                    .gap(px(6.))
                    .child(action(cx, "Copy", "", false, move |v, _, _| v.copy_fx(i)))
                    .child(action(cx, "Remove", "trash-2", false, move |v, _, cx| {
                        v.remove_fx(i, cx)
                    }))
                    .child(space())
                    .child(small(format!("{} selected", self.fx_selection.len()))),
            );
        }
        if let Some(path) = &ch.plugin {
            list = list
                .child(small(format!("Preview · {}", label(path))))
                .child(
                    row()
                        .gap(px(6.))
                        .child(action(cx, "Keep effect", "check", true, move |v, _, cx| {
                            v.update_fx(i, cx, Channel::pin)
                        }))
                        .child(action(cx, "Discard", "x", false, move |v, _, cx| {
                            v.update_fx(i, cx, |c| c.plugin = None)
                        })),
                );
        }
        list = list
            .child(note(if ch.inserts.is_empty() {
                "Add a trusted plugin to process this channel."
            } else {
                "Double-click to edit. Drag to reorder or right-click for more options."
            }))
            .child(space())
            .child(action(cx, "Add effect", "plus", false, move |v, _, cx| {
                v.scan_plugins(i, cx)
            }));
        row().items_start().gap(px(18.)).child(left).child(list)
    }
    fn filters(&self, i: usize, cx: &Cx) -> Div {
        let e = self.s.p().channels[i].effects.clone();
        let dial = |name: &'static str, target: Slider, pos: f32, db: f32| {
            row()
                .gap(px(8.))
                .h(px(31.))
                .child(txt(name).w(px(78.)))
                .child(self.slider(cx, target, pos, None, false))
                .child(small(format!("{db:+.0} dB")).w(px(60.)).text_right())
        };
        let mut rack = card()
            .child(section("Built-in effects"))
            .child(toggle(
                cx,
                "High-pass filter",
                e.high_pass,
                move |v, _, _| {
                    v.s.w.profile.channels[i].effects.high_pass = !e.high_pass;
                    v.change_levels()
                },
            ))
            .child(toggle(cx, "Compressor", e.compressor, move |v, _, _| {
                v.s.w.profile.channels[i].effects.compressor = !e.compressor;
                v.change_levels()
            }))
            .child(toggle(
                cx,
                "Noise gate",
                e.gate.is_some(),
                move |v, _, _| {
                    v.s.w.profile.channels[i].effects.gate = e.gate.is_none().then_some(-48.);
                    v.change_levels()
                },
            ));
        if let Some(gate) = e.gate {
            rack = rack.child(dial("Threshold", Slider::Gate(i), (gate + 75.) / 63., gate))
        }
        rack.child(dial("Bass", Slider::Bass(i), (e.bass + 12.) / 24., e.bass))
            .child(dial(
                "Treble",
                Slider::Treble(i),
                (e.treble + 12.) / 24.,
                e.treble,
            ))
    }

    pub fn plugins(&self, i: usize, cx: &Cx) -> Div {
        let mut list = col()
            .gap(px(8.))
            .child(note(
                "Choose a trusted plugin to add it. Use the play button to preview it first.",
            ))
            .child(action(
                cx,
                "Scan again",
                "refresh-cw",
                false,
                move |v, _, cx| v.scan_plugins(i, cx),
            ));
        let mut count = 0;
        for (k, file) in self.s.plugins.iter().enumerate() {
            if self.s.w.blocked_plugins.contains(file) {
                continue;
            }
            count += 1;
            let path = file.clone();
            let preview = path.clone();
            list = list.child(
                row()
                    .gap(px(5.))
                    .child(div().flex_1().min_w_0().child(option(
                        cx,
                        format!("Plugin {k}"),
                        display_name(label(file)).to_owned(),
                        file.clone(),
                        false,
                        move |v, _, cx| {
                            let mut next = v.s.p().clone();
                            let ch = &mut next.channels[i];
                            let mut fx = Fx::new(path.clone());
                            fx.name = unique_name(&ch.inserts, &fx.name);
                            ch.plugin = None;
                            ch.inserts.push(fx);
                            v.work(
                                "Loading effect…",
                                cx,
                                move |s| s.apply(next, Edit::Effects(i)),
                                move |v, _, _| {
                                    v.changed();
                                    v.open(Panel::Channel(i, true))
                                },
                            )
                        },
                    )))
                    .child(tool(cx, format!("Preview {k}"), "play", move |v, _, cx| {
                        let mut next = v.s.p().clone();
                        next.channels[i].plugin = Some(preview.clone());
                        v.work(
                            "Previewing effect…",
                            cx,
                            move |s| s.apply(next, Edit::Effects(i)),
                            move |v, _, _| v.open(Panel::Channel(i, true)),
                        )
                    })),
            );
        }
        if count == 0 {
            list = list.child(note(
                "No available plugins found. Check your plugin folders in Settings → Effects.",
            ));
        }
        list
    }
}

impl Mixer {
    pub(super) fn show_new_plugins(&mut self) {
        if !std::mem::take(&mut self.s.plugins_refreshed) {
            return;
        }
        let Some(known) = self.s.w.known_plugins.as_mut() else {
            return;
        };
        let Some(added) = scan_changes(known, &self.s.plugins) else {
            return;
        };
        if added > 0 && self.info.is_empty() {
            self.info = if added == 1 {
                "Found one new plugin. Open Settings → Effects to review.".into()
            } else {
                format!("Found {added} new plugins. Open Settings → Effects to review.")
            };
        }
        self.changed()
    }
    pub fn refresh_plugins(&mut self, cx: &mut Cx) {
        self.work(
            "Finding installed plugins…",
            cx,
            |s| {
                s.discover();
                Ok(())
            },
            |_, _, _| {},
        );
    }
    fn change_vst2_directory(&mut self, clear: bool, cx: &mut Cx) {
        self.work(
            "Checking VST2 folder…",
            cx,
            move |studio| {
                if studio.simulated {
                    return Ok(false);
                }
                let directory = if clear {
                    None
                } else {
                    let Some(path) = rfd::FileDialog::new()
                        .set_title("Choose a trusted VST2 plugin folder")
                        .pick_folder()
                    else {
                        return Ok(false);
                    };
                    if !path.is_absolute() || path.parent().is_none() || !path.is_dir() {
                        return Err("Select a dedicated plugin folder.".into());
                    }
                    Some(path)
                };
                if studio.w.vst2_directory == directory {
                    return Ok(false);
                }
                plugins::set_vst2_directory(directory.clone());
                studio.w.vst2_directory = directory;
                studio.discover();
                Ok(true)
            },
            |v, changed, _| {
                if changed {
                    v.changed()
                }
            },
        );
    }

    pub fn plugin_manager(&self, cx: &Cx) -> Div {
        let mut form=col().gap(px(11.)).child(section("Plugin paths"))
            .child(note(if cfg!(target_os="macos") {
                "Scan the standard VST3 and VST2 folders and installed Audio Units. Only load plugins you trust."
            }else{
                "Scan the standard VST3 and VST2 folders. VST2 files are checked when you load them. Only choose plugins you trust."
            }))
            .child(row().gap(px(6.))
                .child(action(cx,"Check for plugins","refresh-cw",false,|v,_,cx|v.refresh_plugins(cx)))
                .child(action(cx,"Choose VST2 folder","",false,|v,_,cx|v.change_vst2_directory(false,cx))))
            .when_some(self.s.w.vst2_directory.as_ref(),|d,folder|d.child(row().gap(px(6.))
                .child(small(folder.display().to_string()).flex_1())
                .child(action(cx,"Clear folder","",false,|v,_,cx|v.change_vst2_directory(true,cx)))))
            .child(card()
                .when(cfg!(windows),|d|d.child(toggle(cx,"Auto-scale VST3 windows",!self.s.w.fixed_editor_scale,|v,_,_|{
                    v.s.w.fixed_editor_scale = !v.s.w.fixed_editor_scale;
                    v.changed()
                })))
                .child(toggle(cx,"Notify me about new plugins",self.s.w.known_plugins.is_some(),|v,_,_|{
                    v.s.w.known_plugins=v.s.w.known_plugins.is_none().then(|| v.s.plugins.iter().cloned().collect());
                    v.changed()
                }))
                .child(note("Checks for new plugin files at launch and on each scan. The previous list stays on this computer.")))
            .child(section("Manage plugins"))
            .child(row().gap(px(6.)).child(action(cx,"Scanned","",!self.blocked_only,|v,_,_|v.blocked_only=false))
                .child(action(cx,"Blocked","",self.blocked_only,|v,_,_|v.blocked_only=true)))
            .child(note("Blocking an effect bypasses every copy of it. After unblocking, enable it again in the channel."));
        let files = if self.blocked_only {
            &self.s.w.blocked_plugins
        } else {
            &self.s.plugins
        };
        let mut count = 0;
        for path in files {
            let blocked = self.s.w.blocked_plugins.contains(path);
            if blocked != self.blocked_only {
                continue;
            }
            count += 1;
            let file = path.clone();
            form = form.child(
                card()
                    .child(
                        row()
                            .gap(px(8.))
                            .child(bold(label(path).to_owned()).flex_1())
                            .child(tap(
                                cx,
                                format!("block-plugin-{count}"),
                                row()
                                    .min_w(px(83.))
                                    .h(px(31.))
                                    .justify_center()
                                    .bg(rgb(HEAD))
                                    .rounded(px(7.))
                                    .hover(|d| d.bg(rgb(HOVER)))
                                    .child(if blocked { "Unblock" } else { "Block" }),
                                move |v, _, cx| {
                                    let file = file.clone();
                                    v.work(
                                        "Updating plugins…",
                                        cx,
                                        move |s| {
                                            if blocked {
                                                s.w.blocked_plugins.retain(|p| p != &file)
                                            } else {
                                                s.w.blocked_plugins.push(file)
                                            }
                                            let mut next = s.p().clone();
                                            next.restrict_plugins(&s.w.blocked_plugins);
                                            if &next != s.p() {
                                                s.apply(next, Edit::Layout)?
                                            }
                                            Ok(())
                                        },
                                        |v, _, _| v.changed(),
                                    )
                                },
                            )),
                    )
                    .child(small(path.clone())),
            );
        }
        if count == 0 {
            form = form.child(note(if self.blocked_only {
                "No blocked plugins."
            } else {
                "No available plugins found."
            }))
        }
        form
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_slot_skips_bypassed_and_unresolved_inserts_and_ignores_preview() {
        let mut ch = Channel::new("Test", "mic", &[1.]);
        ch.plugin = Some("preview.vst3".into());
        ch.inserts = (0..5).map(|i| Fx::new(format!("{i}.vst3"))).collect();
        ch.inserts[0].bypass = true;
        ch.inserts[2].path = None;
        ch.inserts[3].reason = Some("blocked".into());
        assert_eq!(ch.active_slot(4), Ok(1));
        assert_eq!(ch.active_slot(1), Ok(0));
        for j in [0, 2, 3, 5] {
            assert!(ch.active_slot(j).is_err())
        }
    }
    #[test]
    fn pasted_names_are_distinct() {
        let mut list = vec![];
        for (file, name) in [
            ("Limiter.vst3", "Limiter"),
            ("Limiter.DLL", "Limiter (2)"),
            ("Limiter.so", "Limiter (3)"),
            ("Limiter.vst", "Limiter (4)"),
            ("Limiter.au", "Limiter (5)"),
            ("Limiter.Pro", "Limiter.Pro"),
        ] {
            let mut fx = Fx::new(file.into());
            fx.name = unique_name(&list, &fx.name);
            assert_eq!(fx.name, name);
            list.push(fx);
        }
    }
}
fn scan_changes(known: &mut std::collections::BTreeSet<String>, files: &[String]) -> Option<usize> {
    let scanned = files
        .iter()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    if *known == scanned {
        return None;
    }
    let added = scanned.difference(known).count();
    *known = scanned;
    Some(added)
}

#[test]
fn plugin_notifications_only_count_new_scan_results() {
    let mut seen = std::collections::BTreeSet::from(["A".to_string()]);
    assert_eq!(
        scan_changes(&mut seen, &["A".into(), "B".into(), "B".into()]),
        Some(1)
    );
    assert_eq!(scan_changes(&mut seen, &["B".into(), "A".into()]), None);
    assert_eq!(scan_changes(&mut seen, &["A".into()]), Some(0));
    assert_eq!(scan_changes(&mut seen, &["A".into(), "B".into()]), Some(1));
}
