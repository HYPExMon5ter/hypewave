//! GPUI soundboard. Rendering reads immutable clips and a small playback snapshot.
//! Decoding and archiving always happen on the executor.
use super::*;
use gpui::Focusable;
use hypewave::board::{self as sounds, Bank, Category, Clip, PlaybackMode};
use std::path::PathBuf;

#[path = "soundboard/editor.rs"]
mod editor;
#[path = "soundboard/shortcuts.rs"]
mod shortcuts;

const COLORS: [u32; 8] = [
    0xff728a, 0xff9459, 0xffca69, 0x53dfaa, 0x62d8ee, 0x699bff, PURPLE, 0xe980ea,
];
const MODES: [(PlaybackMode, &str); 4] = [
    (PlaybackMode::PlayStop, "Play / Stop"),
    (PlaybackMode::Loop, "Loop"),
    (PlaybackMode::Restart, "Restart"),
    (PlaybackMode::Multi, "Multi"),
];
fn mode_name(mode: PlaybackMode) -> &'static str {
    MODES.iter().find(|m| m.0 == mode).unwrap().1
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum EditParam {
    Master,
    Volume,
    Start,
    End,
    FadeIn,
    FadeOut,
}
impl EditParam {
    pub fn default_level(self) -> f32 {
        match self {
            Self::Master | Self::Volume | Self::End => 1.,
            Self::Start | Self::FadeIn | Self::FadeOut => 0.,
        }
    }
}

#[derive(Default)]
pub(crate) struct BoardUi {
    editor: Option<PadEdit>,
    category: Option<(Option<String>, Entity<text::TextInput>)>,
    review: Option<Review>,
    choose_output: bool,
    selecting: bool,
    selected: Vec<u32>,
    last_random: Option<u32>,
    undo: Option<Bank>,
    save_volume: Option<Instant>,
    #[cfg(windows)]
    global: Option<shortcuts::GlobalKeys>,
}

struct PadEdit {
    clip: Clip,
    name: Entity<text::TextInput>,
    emoji: Entity<text::TextInput>,
    recording: bool,
}

struct Review {
    bank: Bank,
    pending: Vec<u32>,
    category: Option<String>,
    warnings: Vec<String>,
}

#[derive(Clone)]
struct DragPad {
    ids: Vec<u32>,
    label: String,
}
impl Render for DragPad {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .gap(px(7.))
            .p(px(10.))
            .rounded(px(9.))
            .bg(rgb(HEAD))
            .shadow_lg()
            .child(icon("audio-lines", 17., PURPLE))
            .child(bold(self.label.clone()).max_w(px(180.)))
    }
}

fn audio_dialog() -> FileDialog {
    FileDialog::new().add_filter("Sounds", &["wav", "mp3", "flac", "ogg"])
}

impl Mixer {
    pub fn board_tick(&mut self, cx: &mut Cx) {
        #[cfg(windows)]
        self.check_global_keys(cx);
        if self
            .board_ui
            .save_volume
            .is_some_and(|deadline| Instant::now() >= deadline)
            && self.drag.is_none()
            && self.busy.is_empty()
            && self.editing.is_none()
        {
            self.board_ui.save_volume = None;
            self.work(
                "Saving board volume…",
                cx,
                |s| s.change_board(s.bank.clone(), s.p().overlap),
                |v, _, _| v.changed(),
            );
        }
    }
    /// Save a volume change that was still settling when the window closed.
    pub fn keep_board_volume(&mut self) {
        if self.board_ui.save_volume.take().is_none() || self.s.simulated {
            return;
        }
        // A running job copied the board, volume included, before it began
        // and may be saving it now. A second save from this older copy could
        // interleave with it and undo the newer edit.
        if !self.busy.is_empty() {
            return;
        }
        if let Some(dir) = &self.s.dir {
            let _ = storage::save_board(dir, &self.s.bank, self.s.p().overlap);
        }
    }

    pub fn board_page(&self, cx: &Cx) -> Stateful<Div> {
        let ui = &self.board_ui;
        let page = col().flex_1().px(px(20.)).pb(px(20.)).gap(px(12.));
        if let Some(editor) = &ui.editor {
            return page
                .id("edit-sound")
                .overflow_y_scroll()
                .child(self.pad_editor(editor, cx));
        }
        if let Some(review) = &ui.review {
            return page
                .id("review-sounds")
                .overflow_y_scroll()
                .child(self.review_sounds(review, cx));
        }
        let bank = &self.s.bank;
        let mut page = page
            .id("board")
            .overflow_y_scroll()
            .drag_over::<gpui::ExternalPaths>(|s, _, _, _| {
                s.border_2().border_color(rgb(PURPLE)).rounded(px(12.))
            })
            .on_drop(cx.listener(|v, files: &gpui::ExternalPaths, _, cx| {
                if v.panel.is_none() && !v.s.simulated {
                    v.add_sounds(Some(files.paths().to_vec()), None, cx)
                }
            }))
            .child(self.board_toolbar(cx));
        if ui.choose_output {
            page = page.child(self.board_outputs(cx));
        }
        if let Some((old, field)) = &ui.category {
            page = page.child(
                card()
                    .child(
                        row()
                            .gap(px(9.))
                            .flex_wrap()
                            .child(bold(if old.is_some() {
                                "Rename category"
                            } else {
                                "New category"
                            }))
                            .child(div().flex_1().min_w(px(150.)).child(field.clone()))
                            .child(action(cx, "Save", "check", true, |v, _, cx| {
                                v.save_category(cx)
                            }))
                            .child(action(cx, "Cancel", "x", false, |v, _, _| {
                                v.board_ui.category = None
                            })),
                    )
                    .when_some(old.as_ref(), |card, name| {
                        let name = name.clone();
                        card.child(
                            row()
                                .gap(px(9.))
                                .child(action(
                                    cx,
                                    "Delete category",
                                    "trash-2",
                                    false,
                                    move |v, _, cx| {
                                        let mut next = v.s.bank.clone();
                                        next.change_category(&name, None);
                                        v.change_board(next, cx);
                                    },
                                ))
                                .child(small("Sounds move to Uncategorized.")),
                        )
                    }),
            );
        }
        if ui.selecting {
            page = page.child(self.selection_actions(cx));
        }
        if bank.clips().is_empty() && bank.settings.categories.is_empty() {
            return page.child(
                col()
                    .h(px(285.))
                    .flex_shrink_0()
                    .bg(rgb(VOID))
                    .rounded(px(14.))
                    .items_center()
                    .justify_center()
                    .gap(px(11.))
                    .child(tile("effects", 52., false))
                    .child(bold("Add your first sound").text_size(px(17.)))
                    .child(note(
                        "Drop WAV, MP3, FLAC or OGG files here, or import a shared board.",
                    ))
                    .child(action(
                        cx,
                        "Import soundboard",
                        "folder-open",
                        false,
                        |v, _, cx| v.import_file(Import::Backup, cx),
                    )),
            );
        }
        for (i, category) in bank.settings.categories.iter().enumerate() {
            page =
                page.child(self.board_group(Some(i), Some(&category.name), category.collapsed, cx));
        }
        page.child(self.board_group(None, None, bank.settings.uncategorized_collapsed, cx))
    }

    fn board_channel(&self) -> Option<usize> {
        self.s
            .p()
            .channels
            .iter()
            .position(|c| c.bus.devices.iter().any(|d| d.id == "board"))
    }

    fn board_toolbar(&self, cx: &Cx) -> Div {
        let config = &self.s.bank.settings;
        let target = self.board_channel();
        let label = target
            .map(|i| self.s.p().channels[i].bus.name.clone())
            .unwrap_or_else(|| "Choose channel".into());
        let main = row()
            .gap(px(8.))
            .flex_wrap()
            .child(action(cx, "Add sounds", "plus", true, |v, _, cx| {
                v.add_sounds(None, None, cx)
            }))
            .child(action(
                cx,
                "New category",
                "folder-open",
                false,
                |v, w, cx| v.edit_category(None, w, cx),
            ))
            .child(action(
                cx,
                "Shuffle",
                "arrow-right-left",
                false,
                |v, _, _| v.shuffle(None),
            ))
            .child(action(cx, "Stop all", "square-stop", false, |v, _, _| {
                v.pad(None)
            }))
            .when(self.board_ui.undo.is_some(), |d| {
                d.child(action(cx, "Undo", "undo-2", false, |v, _, cx| {
                    if let Some(mut undo) = v.board_ui.undo.clone() {
                        // Undo covers sounds, not the live volume controls.
                        undo.settings.volume = v.s.bank.settings.volume;
                        undo.settings.muted = v.s.bank.settings.muted;
                        v.commit_board(undo, None, cx);
                    }
                }))
            })
            .child(space())
            .child(action(
                cx,
                if self.board_ui.selecting {
                    "Done"
                } else {
                    "Select"
                },
                "check",
                self.board_ui.selecting,
                |v, _, _| {
                    v.board_ui.selecting = !v.board_ui.selecting;
                    v.board_ui.selected.clear()
                },
            ))
            .child(tool(cx, "Import soundboard", "download", |v, _, cx| {
                v.import_file(Import::Backup, cx)
            }))
            .child(tool(cx, "Export soundboard", "upload", |v, _, cx| {
                v.export_file(false, true, cx)
            }));
        let controls = row()
            .gap(px(9.))
            .flex_wrap()
            .bg(rgb(VOID))
            .rounded(px(10.))
            .p(px(8.))
            .child(tap(
                cx,
                "Choose soundboard output",
                row()
                    .h(px(34.))
                    .bg(rgb(HEAD))
                    .rounded(px(8.))
                    .px(px(11.))
                    .gap(px(9.))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(icon(
                        "audio-lines",
                        17.,
                        if target.is_some() { PURPLE } else { AMBER },
                    ))
                    .child(small("Output"))
                    .child(bold(label).max_w(px(138.)))
                    .child(icon("chevron-down", 14., DIM)),
                |v, _, _| v.board_ui.choose_output = !v.board_ui.choose_output,
            ))
            .when_some(target, |d, i| {
                d.child(tool(
                    cx,
                    "Edit channel routing",
                    "sliders-horizontal",
                    move |v, _, _| v.open(Panel::Channel(i, false)),
                ))
            })
            .child(
                row()
                    .w(px(210.))
                    .gap(px(10.))
                    .child(tool(
                        cx,
                        if config.muted {
                            "Unmute soundboard"
                        } else {
                            "Mute soundboard"
                        },
                        if config.muted { "volume-x" } else { "volume-2" },
                        |v, _, _| {
                            v.s.bank.settings.muted = !v.s.bank.settings.muted;
                            v.monitor_volume();
                        },
                    ))
                    .child(self.slider(
                        cx,
                        Slider::Board(EditParam::Master),
                        config.volume,
                        None,
                        config.muted,
                    ))
                    .child(small(format!("{:.0}%", config.volume * 100.)).w(px(36.))),
            )
            .child(space())
            .child(div().w(px(164.)).child(toggle(
                cx,
                "Allow overlap",
                self.s.p().overlap,
                |v, _, cx| {
                    v.work(
                        "Updating playback…",
                        cx,
                        |s| s.change_board(s.bank.clone(), !s.p().overlap),
                        |v, _, _| v.changed(),
                    )
                },
            )));
        #[cfg(windows)]
        let controls = controls.child(div().w(px(176.)).child(toggle(
            cx,
            "Global hotkeys",
            self.board_ui.global.is_some(),
            |v, _, cx| v.toggle_global_keys(cx),
        )));
        col()
            .gap(px(11.))
            .flex_shrink_0()
            .child(main)
            .child(controls)
    }

    fn board_outputs(&self, cx: &Cx) -> Div {
        let mut choices = card().child(section("Play through a channel")).child(note(
            "The soundboard follows the selected channel’s mix levels and effects.",
        ));
        for (i, channel) in self.s.p().channels.iter().enumerate() {
            choices = choices.child(option(
                cx,
                format!("Board output {i}"),
                channel.bus.name.clone(),
                "",
                self.board_channel() == Some(i),
                move |v, _, cx| v.move_output(Some(i), cx),
            ));
        }
        if self.s.p().channels.len() < 32 {
            choices = choices.child(action(
                cx,
                "Create soundboard channel",
                "plus",
                false,
                |v, _, cx| v.move_output(None, cx),
            ));
        }
        choices
    }

    fn move_output(&mut self, channel: Option<usize>, cx: &mut Cx) {
        self.board_ui.choose_output = false;
        let old = self.board_channel();
        if old.is_some() && old == channel {
            return;
        }
        let mut next = self.s.p().clone();
        if let Some(i) = old {
            next.channels[i].bus.devices.retain(|d| d.id != "board");
        }
        let edit = if let Some(i) = channel {
            next.channels[i].bus.devices.push(board());
            Edit::Sources(i)
        } else {
            let mut gains = vec![0.; next.mixes.len()];
            gains[next.listen] = 1.;
            next.channels
                .push(Channel::new("Soundboard", "effects", &gains));
            Edit::Add
        };
        // Moving between two strips is one transaction to avoid duplicate sources.
        self.edit(next, if old.is_some() { Edit::Layout } else { edit }, cx);
    }

    fn board_group(
        &self,
        index: Option<usize>,
        category: Option<&str>,
        collapsed: bool,
        cx: &Cx,
    ) -> Div {
        let items: Vec<_> = self
            .s
            .bank
            .clips()
            .iter()
            .enumerate()
            .filter(|(_, c)| c.settings.category.as_deref() == category)
            .collect();
        let name = category.unwrap_or("Uncategorized");
        let label = category.map(String::from);
        let mut header = row()
            .gap(px(7.))
            .child(tap(
                cx,
                format!("Collapse group {index:?}"),
                row()
                    .gap(px(9.))
                    .rounded(px(7.))
                    .p(px(6.))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(icon(
                        if collapsed {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        17.,
                        DIM,
                    ))
                    .child(bold(name.to_string()).max_w(px(222.)).text_size(px(15.)))
                    .child(small(items.len().to_string())),
                move |v, _, cx| {
                    let mut next = v.s.bank.clone();
                    if let Some(i) = index {
                        next.settings.categories[i].collapsed = !collapsed;
                    } else {
                        next.settings.uncategorized_collapsed = !collapsed;
                    }
                    // Folding a category keeps the last real edit undoable.
                    let undo = v.board_ui.undo.clone();
                    v.commit_board(next, undo, cx);
                },
            ))
            .when(!items.is_empty(), |d| {
                let label = label.clone();
                d.child(tool(
                    cx,
                    format!("Shuffle {name}"),
                    "arrow-right-left",
                    move |v, _, _| v.shuffle(Some(label.as_deref())),
                ))
            })
            .child(space());
        if let Some(i) = index {
            let edit_name = name.to_string();
            for (target, glyph) in [
                (i.checked_sub(1), "arrow-up"),
                (
                    ((i + 1) < self.s.bank.settings.categories.len()).then_some(i + 1),
                    "arrow-down",
                ),
            ] {
                if let Some(j) = target {
                    header = header.child(tool(
                        cx,
                        format!("Move category {i} to {j}"),
                        glyph,
                        move |v, _, cx| {
                            let mut next = v.s.bank.clone();
                            next.settings.categories.swap(i, j);
                            v.change_board(next, cx)
                        },
                    ));
                }
            }
            header = header.child(tool(
                cx,
                format!("Edit category {name}"),
                "pencil",
                move |v, w, cx| v.edit_category(Some(edit_name.clone()), w, cx),
            ));
        }
        let add_label = label.clone();
        header = header.child(tool(
            cx,
            format!("Add sounds to {name}"),
            "plus",
            move |v, _, cx| v.add_sounds(None, add_label.clone(), cx),
        ));
        let group = col()
            .gap(px(8.))
            .flex_shrink_0()
            .rounded(px(11.))
            .drag_over::<DragPad>(|d, _, _, _| d.bg(rgb(HEAD)))
            .on_drop(cx.listener(move |v, drag: &DragPad, _, cx| {
                cx.stop_propagation();
                v.move_pads(&drag.ids, label.clone(), None, cx);
            }))
            .child(header);
        if collapsed {
            return group;
        }
        if items.is_empty() {
            return group.child(
                row()
                    .h(px(54.))
                    .bg(rgb(VOID))
                    .rounded(px(10.))
                    .justify_center()
                    .child(small("Drag a sound here or use + to add files.")),
            );
        }
        let mut grid = row()
            .items_stretch()
            .flex_wrap()
            .flex_shrink_0()
            .gap(px(10.));
        for (i, clip) in items {
            grid = grid.child(self.pad_tile(i, clip, cx));
        }
        group.child(grid)
    }

    fn pad_tile(&self, i: usize, clip: &Clip, cx: &Cx) -> Div {
        let id = clip.id;
        let cfg = &clip.settings;
        let color = COLORS[cfg.color];
        let active = self.s.status.clips.contains(&id);
        let progress = self
            .s
            .status
            .clip_progress
            .iter()
            .rev()
            .find(|(pad, _)| *pad == id)
            .map_or(0., |(_, pos)| *pos);
        let selected = self.board_ui.selected.contains(&id);
        let shortcut = cfg
            .hotkey
            .clone()
            .or_else(|| (i < 9).then(|| (i + 1).to_string()))
            .unwrap_or_default();
        let category = cfg.category.clone();
        let drag = if selected {
            DragPad {
                ids: self.board_ui.selected.clone(),
                label: format!("{} sounds", self.board_ui.selected.len()),
            }
        } else {
            DragPad {
                ids: vec![id],
                label: clip.name.clone(),
            }
        };
        let graphic = row()
            .size(px(38.))
            .rounded(px(10.))
            .bg(rgb(color))
            .justify_center()
            .when(cfg.emoji.is_empty(), |d| {
                d.child(icon(if active { "audio-lines" } else { "play" }, 21., INK))
            })
            .when(!cfg.emoji.is_empty(), |d| {
                d.child(txt(cfg.emoji.clone()).text_size(px(22.)))
            });
        let button = tap(
            cx,
            format!("Play pad {id}"),
            col()
                .gap(px(7.))
                .flex_1()
                .p(px(9.))
                .rounded(px(9.))
                .hover(|d| d.bg(rgb(HOVER)))
                .child(
                    row().gap(px(8.)).child(graphic).child(
                        col()
                            .gap(px(2.))
                            .flex_1()
                            .child(small(mode_name(cfg.mode)))
                            .child(small(format!("{:.2} s", clip.duration()))),
                    ),
                )
                .child(bold(clip.name.clone()).text_size(px(14.))),
            move |v, _, _| {
                if v.board_ui.selecting {
                    if let Some(index) = v.board_ui.selected.iter().position(|p| *p == id) {
                        v.board_ui.selected.remove(index);
                    } else {
                        v.board_ui.selected.push(id);
                    }
                } else {
                    v.pad(Some(id));
                }
            },
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |v, _, w, cx| {
                cx.stop_propagation();
                if v.busy.is_empty() {
                    v.edit_pad(id, w, cx);
                    cx.notify();
                }
            }),
        )
        .on_drag(drag, |info, _, _, cx| cx.new(|_| info.clone()))
        .drag_over::<DragPad>(|style, _, _, _| style.border_l_2().border_color(rgb(PURPLE)))
        .on_drop(cx.listener(move |v, drag: &DragPad, _, cx| {
            cx.stop_propagation();
            v.move_pads(&drag.ids, category.clone(), Some(id), cx);
        }));
        let controls = col()
            .gap(px(5.))
            .items_center()
            .w(px(37.))
            .pt(px(4.))
            .child(tool(
                cx,
                format!("Edit sound {id}"),
                "ellipsis-vertical",
                move |v, w, cx| v.edit_pad(id, w, cx),
            ))
            .when(active, |d| {
                d.child(tool(
                    cx,
                    format!("Stop sound {id}"),
                    "square-stop",
                    move |v, _, _| v.stop_sound(id),
                ))
            })
            .when(!active && self.board_ui.selecting, |d| {
                d.child(icon(
                    if selected { "circle-check" } else { "square" },
                    17.,
                    if selected { MINT } else { DIM },
                ))
            })
            .when(
                !active && !self.board_ui.selecting && !shortcut.is_empty(),
                |d| {
                    d.child(
                        small(if shortcut.len() > 4 {
                            "⌨".into()
                        } else {
                            shortcut.clone()
                        })
                        .text_color(rgb(color)),
                    )
                },
            );
        col()
            .w(px(198.))
            .flex_shrink_0()
            .rounded(px(12.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(if active || selected { color } else { LINE }))
            .bg(rgb(CARD))
            .child(
                row()
                    .items_stretch()
                    .p(px(3.))
                    .child(button)
                    .child(controls),
            )
            .child(
                row()
                    .w_full()
                    .h(px(3.))
                    .bg(rgb(VOID))
                    .child(div().h_full().w(gpui::relative(progress)).bg(rgb(color))),
            )
    }

    fn shuffle(&mut self, filter: Option<Option<&str>>) {
        let mut choices: Vec<_> = self
            .s
            .bank
            .clips()
            .iter()
            .filter(|c| filter.is_none_or(|group| c.settings.category.as_deref() == group))
            .map(|c| c.id)
            .collect();
        if choices.is_empty() {
            self.info = "Add a sound first.".into();
            return;
        }
        if choices.len() > 1 {
            choices.retain(|id| Some(*id) != self.board_ui.last_random);
        }
        let id = choices[uuid::Uuid::new_v4().as_u128() as usize % choices.len()];
        self.board_ui.last_random = Some(id);
        self.pad(Some(id));
    }
    fn stop_sound(&mut self, id: u32) {
        self.toast(self.s.board_session(|session| session.stop_clip(id)))
    }

    fn move_pads(
        &mut self,
        ids: &[u32],
        category: Option<String>,
        target: Option<u32>,
        cx: &mut Cx,
    ) {
        if ids.is_empty() || target.is_some_and(|id| ids.contains(&id)) {
            return;
        }
        let mut next = self.s.bank.clone();
        for clip in self.s.bank.clips().iter().filter(|c| ids.contains(&c.id)) {
            next.move_pad(clip.id, category.clone(), target);
        }
        if let Some(c) = next
            .settings
            .categories
            .iter_mut()
            .find(|c| Some(&c.name) == category.as_ref())
        {
            c.collapsed = false;
        } else {
            next.settings.uncategorized_collapsed = false;
        }
        self.change_board(next, cx);
    }

    fn selection_actions(&self, cx: &Cx) -> Div {
        let n = self.board_ui.selected.len();
        let mut line = row()
            .gap(px(8.))
            .flex_wrap()
            .child(bold(format!("{n} selected")))
            .child(action(cx, "Select all", "check", false, |v, _, _| {
                v.board_ui.selected = v.s.bank.clips().iter().map(|c| c.id).collect()
            }));
        if n > 0 {
            line = line
                .child(action(
                    cx,
                    "Delete selected",
                    "trash-2",
                    false,
                    |v, _, cx| {
                        let mut next = v.s.bank.clone();
                        for &id in &v.board_ui.selected {
                            next.remove(id);
                        }
                        v.change_board(next, cx);
                    },
                ))
                .child(small("Move to"));
            for category in self.board_categories() {
                line = line.child(action(
                    cx,
                    category.clone().unwrap_or_else(|| "Uncategorized".into()),
                    "",
                    false,
                    move |v, _, cx| {
                        let ids = v.board_ui.selected.clone();
                        v.move_pads(&ids, category.clone(), None, cx);
                    },
                ));
            }
        }
        line
    }

    fn board_categories(&self) -> impl Iterator<Item = Option<String>> + '_ {
        std::iter::once(None).chain(
            self.s
                .bank
                .settings
                .categories
                .iter()
                .map(|c| Some(c.name.clone())),
        )
    }

    fn edit_category(&mut self, old: Option<String>, w: &mut Window, cx: &mut Cx) {
        let field = text::field(old.clone().unwrap_or_default(), cx);
        w.focus(&field.focus_handle(cx), cx);
        self.board_ui.category = Some((old, field));
    }
    fn save_category(&mut self, cx: &mut Cx) {
        let Some((old, field)) = &self.board_ui.category else {
            return;
        };
        let name = field.read(cx).content.trim().to_string();
        let mut next = self.s.bank.clone();
        if let Some(old) = old {
            next.change_category(old, Some(&name));
        } else {
            next.settings.categories.push(Category {
                name,
                collapsed: false,
            });
        }
        self.change_board(next, cx)
    }

    /// Save an edit and offer to undo it.
    fn change_board(&mut self, next: Bank, cx: &mut Cx) {
        self.commit_board(next, Some(self.s.bank.clone()), cx)
    }
    fn commit_board(&mut self, next: Bank, undo: Option<Bank>, cx: &mut Cx) {
        if let Err(e) = next.validate() {
            self.error = e;
            return;
        }
        self.work(
            "Saving sounds…",
            cx,
            move |s| s.change_board(next, s.p().overlap),
            move |v, _, _| {
                v.board_ui.undo = undo;
                if v.board_ui.editor.is_some() {
                    v.check = Default::default();
                }
                v.board_ui.editor = None;
                v.board_ui.category = None;
                v.board_ui.review = None;
                v.board_ui.selecting = false;
                v.board_ui.selected.clear();
                v.board_ui.save_volume = None;
                if matches!(v.panel, Some(Panel::ConfirmPad(_))) {
                    v.dismiss();
                }
                v.changed();
            },
        )
    }
    pub fn remove_pad(&mut self, id: u32, cx: &mut Cx) {
        let mut next = self.s.bank.clone();
        next.remove(id);
        self.change_board(next, cx)
    }
}

#[cfg(feature = "visual-test")]
pub fn sample_board() -> Bank {
    Bank::sample_board()
}
