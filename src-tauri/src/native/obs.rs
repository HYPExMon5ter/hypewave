//! User-initiated OBS audio backup. The connection is session-only and never
//! included in a workspace, usage event, agent snapshot or portable document.
use super::*;
use client::Connection;
use gpui::Focusable;
use snapshot::{Backup, Entry, Plan, Snapshot};
use std::path::{Path, PathBuf};

mod add_sources;
mod client;
mod routing;
pub(crate) use routing::Assignment;
#[cfg(test)]
mod route_tests;
mod snapshot;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct ObsUi {
    open: bool,
    fields: Option<(Entity<text::TextInput>, Entity<text::TextInput>)>,
    port: Option<u16>,
    connection: Option<Connection>,
    current: Option<Snapshot>,
    last_auto: Option<Snapshot>,
    due: Option<Instant>,
    busy: bool,
    route_stale: bool,
    new_sources: Option<add_sources::Preview>,
    notice: String,
    failed: bool,
    entries: Vec<Entry>,
    filter: Option<bool>,
    preview: Option<PreviewRestore>,
    rename: Option<(PathBuf, Entity<text::TextInput>)>,
    delete: Option<PathBuf>,
}
struct PreviewRestore {
    backup: Backup,
    plan: Plan,
    selected: Vec<bool>,
}
enum Job {
    Connect(u16, String),
    List,
    Refresh,
    Assign(routing::Report),
    PreviewSources(routing::Report),
    AddSources(add_sources::Preview),
    Save(bool),
    Preview(Option<PathBuf>),
    Apply(PreviewRestore),
    Rename(PathBuf, String),
    Delete(PathBuf),
    Export(PathBuf),
}
#[derive(Default)]
struct Update {
    snapshot: Option<Snapshot>,
    preview: Option<PreviewRestore>,
    new_sources: Option<add_sources::Preview>,
    message: String,
    stale: bool,
}
fn file_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("OBS audio backup", &["json"])
}

fn run_job(
    dir: &Path,
    job: Job,
    connection: &mut Option<Connection>,
    previous: Option<Snapshot>,
) -> Result<Update> {
    let mut update = Update::default();
    match job {
        Job::List => {}
        Job::Connect(port, password) => {
            let mut socket = Connection::connect(port, password)?;
            update.snapshot = Some(client::capture(&mut socket)?);
            *connection = Some(socket);
            update.message = "Connected to this computer’s OBS WebSocket server.".into();
        }
        Job::Refresh | Job::Save(_) => {
            let snapshot = client::capture(connection.as_mut().ok_or("Connect to OBS first.")?)?;
            if let Job::Save(auto) = job {
                if auto && snapshot.sources.is_empty() {
                    update.message = "This OBS scene collection has no audio to back up.".into();
                } else if auto && previous.is_some_and(|p| p.same_settings(&snapshot)) {
                    update.message =
                        "Automatic backup checked. Audio settings are unchanged.".into();
                } else {
                    let name = if auto { "Automatic" } else { "Manual backup" };
                    Backup::new(snapshot.clone(), name, auto).store(dir)?;
                    update.message = format!("{name} saved locally.");
                }
            }
            update.snapshot = Some(snapshot);
        }
        Job::Assign(preview) => {
            let obs = connection
                .as_mut()
                .ok_or("Reconnect to OBS before applying tracks.")?;
            update.snapshot = Some(routing::apply(obs, dir, &preview)?);
            update.message =
                "OBS cable tracks checked after applying. A recovery copy is in OBS audio backups."
                    .into();
        }
        Job::PreviewSources(report) => {
            let obs = connection
                .as_mut()
                .ok_or("Connect to OBS before adding sources.")?;
            update.new_sources = Some(add_sources::preview(obs, &report)?);
        }
        Job::AddSources(preview) => {
            let obs = connection
                .as_mut()
                .ok_or("Connect to OBS before adding sources.")?;
            update.snapshot = Some(add_sources::add(obs, &preview)?);
            update.message=format!("Added the reviewed inputs to {}. To undo, remove those new sources in OBS. Check each scene before going live.",preview.scene);
        }
        Job::Preview(path) => {
            let Some(path) = path.or_else(|| file_dialog().pick_file()) else {
                return Ok(update);
            };
            let backup = Backup::load(&path)?;
            let live = client::capture(connection.as_mut().ok_or("Connect to OBS first.")?)?;
            let plan = snapshot::diff(&backup.snapshot, &live)?;
            let selected = vec![true; plan.changes.len()];
            update.preview = Some(PreviewRestore {
                backup,
                plan,
                selected,
            });
            update.snapshot = Some(live);
        }
        Job::Apply(preview) => {
            let obs = connection.as_mut().ok_or("Reconnect to OBS first.")?;
            update.message = client::restore(
                obs,
                dir,
                &preview.backup.snapshot,
                &preview.plan,
                &preview.selected,
            )?;
            // Show what OBS holds now. The restore itself already succeeded.
            update.snapshot = client::capture(obs).ok();
            update.stale = update.snapshot.is_none();
        }
        Job::Rename(path, name) => {
            let mut doc = Backup::load(&path)?;
            doc.name = name;
            doc.save(&path)?;
        }
        Job::Delete(path) => {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
            update.message = "Backup deleted.".into();
        }
        Job::Export(path) => {
            if let Some(dest) = file_dialog().set_file_name("OBS audio.json").save_file() {
                Backup::load(&path)?.save(&dest)?;
                update.message = "OBS audio backup exported.".into();
            }
        }
    }
    Ok(update)
}

impl Mixer {
    pub fn obs_tick(&mut self, cx: &mut Cx) {
        let visible =
            self.panel == Some(Panel::Settings) && self.settings_page == panels::SettingsPage::Obs;
        if self.obs.open != visible {
            self.obs.open = visible;
            self.obs.fields = None;
            self.obs.rename = None;
            self.obs.delete = None;
            self.obs.preview = None;
            if visible && !self.obs.busy {
                self.obs_job(Job::List, cx);
            }
            cx.notify();
        }
        if visible && self.obs.current.is_none() && self.obs.fields.is_none() && !self.obs.busy {
            let port = self.obs.port.unwrap_or(4455).to_string();
            self.obs.fields = Some((text::field(port, cx), text::password(cx)));
            cx.notify();
        }
        if self.obs.due.is_some_and(|d| d <= Instant::now())
            && !self.obs.busy
            && self.obs.preview.is_none()
            && self.obs.new_sources.is_none()
        {
            self.obs.due = Some(Instant::now() + Duration::from_secs(300));
            self.obs_job(Job::Save(true), cx)
        }
    }

    fn obs_job(&mut self, job: Job, cx: &mut Cx) {
        if self.obs.busy || self.s.simulated {
            return;
        }
        let Some(dir) = self.s.dir.as_ref().map(|path| path.join("obs-backups")) else {
            self.obs.failed = true;
            self.obs.notice = "Cannot find the application data folder.".into();
            return;
        };
        let auto = matches!(job, Job::Save(true));
        let changing = matches!(
            job,
            Job::Assign(_) | Job::AddSources(_) | Job::PreviewSources(_) | Job::Apply(_)
        );
        self.obs.new_sources = None;
        let previous = if auto {
            self.obs.last_auto.clone()
        } else {
            None
        };
        let mut connection = self.obs.connection.take();
        self.obs.busy = true;
        self.obs.notice.clear();
        self.obs.failed = false;
        let task = cx.background_spawn(async move {
            let outcome = jobs::guarded(|| run_job(&dir, job, &mut connection, previous));
            connection.take_if(|c| c.lost());
            let entries = snapshot::list(&dir);
            (outcome, connection, entries)
        });
        cx.spawn(async move |this, cx| {
            let (result, connection, entries) = task.await;
            let _ = this.update(cx, |v, cx| {
                let ui = &mut v.obs;
                ui.busy = false;
                ui.connection = connection;
                if ui.connection.is_none() {
                    ui.current = None;
                    ui.preview = None;
                    ui.due = None;
                    ui.last_auto = None;
                }
                match result {
                    Ok(update) => {
                        ui.new_sources = update.new_sources;
                        if let Some(snapshot) = update.snapshot {
                            if auto {
                                ui.last_auto = Some(snapshot.clone());
                            }
                            ui.current = Some(snapshot);
                            ui.route_stale = false;
                        }
                        ui.route_stale |= update.stale;
                        if ui.open && update.preview.is_some() {
                            ui.preview = update.preview;
                        }
                        ui.notice = update.message;
                    }
                    Err(error) => {
                        // A full disk or an unreadable file is no reason to
                        // disconnect. Only a broken exchange ends the session.
                        if changing {
                            // Do not display an old preview after a refused or
                            // partially completed write. Refresh before retrying.
                            ui.route_stale = true;
                            ui.preview = None;
                        }
                        ui.notice = error;
                        ui.failed = true;
                    }
                }
                match entries {
                    Ok(entries) => ui.entries = entries,
                    Err(e) => {
                        ui.failed = true;
                        ui.notice = format!("Could not list OBS backups. {e}");
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn connect_obs(&mut self, cx: &mut Cx) {
        let Some((port, secret)) = &self.obs.fields else {
            return;
        };
        let Some(port) = port
            .read(cx)
            .content
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
        else {
            self.obs.failed = true;
            self.obs.notice = "Enter the OBS WebSocket port from 1 to 65535.".into();
            return;
        };
        let password = secret.read(cx).content.to_string();
        self.obs.fields = None;
        self.obs.port = Some(port);
        self.obs_job(Job::Connect(port, password), cx);
    }
    pub fn obs_settings(&self, cx: &Cx) -> Div {
        let ui = &self.obs;
        let mut body = col().gap(px(10.)).child(section("OBS Studio"));
        body = body.child(action(
            cx,
            "Set up streaming or recording",
            "radio",
            false,
            |v, _, _| v.start_obs_setup(),
        ));
        if !ui.notice.is_empty() {
            body = body.child(note(ui.notice.clone()).text_color(rgb(if ui.failed {
                RED
            } else {
                MINT
            })));
        }
        if ui.busy {
            return body.child(note("Checking OBS audio and local backups…"));
        }
        if let Some(preview) = &ui.preview {
            return body.child(self.obs_preview(preview, cx));
        }
        if let Some(current) = &ui.current {
            body=body.child(card()
                .child(bold(format!("OBS {}  ·  {} audio sources",current.obs_version,current.sources.len())))
                .child(small(format!("localhost:{}  ·  {}",ui.port.unwrap_or(4455),current.collection)))
                .child(row().gap(px(7.)).flex_wrap()
                    .when(!current.sources.is_empty(),|d|d.child(action(cx,"Back up now","save",true,|v,_,cx|v.obs_job(Job::Save(false),cx))))
                    .child(action(cx,"Refresh","refresh-cw",false,|v,_,cx|v.obs_job(Job::Refresh,cx)))
                    .child(action(cx,"Disconnect","unplug",false,|v,_,_|{
                        v.obs.connection=None; v.obs.current=None;v.obs.last_auto=None;v.obs.due=None;v.obs.notice.clear();v.obs.new_sources=None;
                    })))
                .when(current.sources.is_empty(),|d|d.child(note("This collection has no audio inputs yet. Close Settings and use Stream & record to add the first ones.")))
                .when(!current.sources.is_empty(),|d|d.child(toggle(cx,"Automatic backups this session",ui.due.is_some(),|v,_,_|{
                    v.obs.due=v.obs.due.is_none().then(Instant::now);
                }))
                .child(note("Checks every five minutes. Keeps the last 10 automatic copies when audio changes."))));
        } else {
            let mut form=card().child(bold("Connect to OBS on this computer"))
                .child(note("In OBS, open Tools → WebSocket Server Settings and enable the server. Enter its port and password. HYPEWave forgets the password after connecting."));
            if let Some((port, password)) = &ui.fields {
                form = form
                    .child(
                        row()
                            .gap(px(10.))
                            .flex_wrap()
                            .child(
                                col()
                                    .w(px(92.))
                                    .gap(px(4.))
                                    .child(small("Local port"))
                                    .child(port.clone()),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w(px(150.))
                                    .gap(px(4.))
                                    .child(small("Password"))
                                    .child(password.clone()),
                            ),
                    )
                    .child(
                        row().child(action(cx, "Connect", "link-2-off", true, |v, _, cx| {
                            v.connect_obs(cx)
                        })),
                    );
            }
            body = body.child(form);
        }
        body=body.child(section("OBS audio backups"))
            .child(note("Includes available devices, volume, mute, balance, sync, monitoring and tracks. Restore compares existing sources in the same scene collection first."))
            .child(row().gap(px(6.)).flex_wrap()
                .children([("All",None),("Manual",Some(false)),("Automatic",Some(true))].into_iter().map(|(name,f)|
                    action(cx,name,"",ui.filter==f,move|v,_,_|v.obs.filter=f)))
                .when(ui.current.is_some(),|d|d.child(action(cx,"Open file","folder-open",false,|v,_,cx|v.obs_job(Job::Preview(None),cx)))));
        let mut shown = false;
        for entry in ui
            .entries
            .iter()
            .filter(|e| ui.filter.is_none_or(|auto| auto == e.automatic))
        {
            shown = true;
            body = body.child(self.obs_entry(entry, cx));
        }
        if !shown {
            body = body.child(note("No backups in this view."));
        }
        body
    }

    fn obs_entry(&self, e: &Entry, cx: &Cx) -> Div {
        let path = e.path.clone();
        let age = snapshot::now().saturating_sub(e.saved_at) / 60;
        let relative = if age < 1 {
            "Just now".into()
        } else if age < 60 {
            format!("{age} min ago")
        } else if age < 1440 {
            format!("{} hours ago", age / 60)
        } else {
            format!("{} days ago", age / 1440)
        };
        let mut card = card()
            .id(SharedString::from(path.to_string_lossy().into_owned()))
            .child(bold(e.name.clone()))
            .child(small(format!(
                "{relative}  ·  {} sources  ·  {}",
                e.count,
                if e.automatic { "Automatic" } else { "Manual" }
            )));
        let mut actions = row().gap(px(6.)).flex_wrap();
        if let Some((_, field)) = self.obs.rename.as_ref().filter(|r| r.0 == path) {
            card = card.child(field.clone());
            actions = actions
                .child(action(cx, "Save name", "check", true, |v, _, cx| {
                    if let Some((path, field)) = v.obs.rename.take() {
                        let name = field.read(cx).content.trim().to_string();
                        v.obs_job(Job::Rename(path, name), cx)
                    }
                }))
                .child(action(cx, "Cancel", "x", false, |v, _, _| {
                    v.obs.rename = None
                }));
        } else if self.obs.delete.as_ref() == Some(&path) {
            actions = actions
                .child(action(cx, "Delete backup", "trash-2", false, |v, _, cx| {
                    if let Some(path) = v.obs.delete.take() {
                        v.obs_job(Job::Delete(path), cx)
                    }
                }))
                .child(action(cx, "Keep", "x", true, |v, _, _| v.obs.delete = None));
        } else {
            let rename = path.clone();
            let copy = path.clone();
            let delete = path.clone();
            let name = e.name.clone();
            actions = actions
                .when(self.obs.current.is_some(), |d| {
                    d.child(action(
                        cx,
                        "Review restore",
                        "undo-2",
                        false,
                        move |v, _, cx| v.obs_job(Job::Preview(Some(path.clone())), cx),
                    ))
                })
                .child(tool(cx, "Export OBS backup", "upload", move |v, _, cx| {
                    v.obs_job(Job::Export(copy.clone()), cx)
                }))
                .child(tool(cx, "Rename OBS backup", "pencil", move |v, w, cx| {
                    let field = text::field(name.clone(), cx);
                    w.focus(&field.focus_handle(cx), cx);
                    v.obs.delete = None;
                    v.obs.rename = Some((rename.clone(), field));
                }))
                .child(tool(cx, "Delete OBS backup", "trash-2", move |v, _, _| {
                    v.obs.rename = None;
                    v.obs.delete = Some(delete.clone())
                }));
        }
        col().flex_shrink_0().child(card.child(actions))
    }

    fn obs_preview(&self, preview: &PreviewRestore, cx: &Cx) -> Div {
        let selected = preview.selected.iter().filter(|b| **b).count();
        let mut body=col().gap(px(9.)).child(bold(preview.backup.name.clone()))
            .child(note("Review the changes below. Applying them changes live OBS audio. HYPEWave saves a local backup first."));
        for (i, change) in preview.plan.changes.iter().enumerate() {
            body = body.child(
                card()
                    .id(("obs-change", i))
                    .child(toggle(
                        cx,
                        change.name.clone(),
                        preview.selected[i],
                        move |v, _, _| {
                            if let Some(p) = &mut v.obs.preview {
                                p.selected[i] = !p.selected[i];
                            }
                        },
                    ))
                    .child(note(change.description.clone())),
            );
        }
        for reason in &preview.plan.skipped {
            body = body.child(note(reason.clone()).text_color(rgb(AMBER)));
        }
        if preview.plan.changes.is_empty() {
            body = body.child(note("No applicable changes."));
        }
        body.child(
            row()
                .gap(px(8.))
                .flex_wrap()
                .child(action(cx, "Cancel", "x", false, |v, _, _| {
                    v.obs.preview = None
                }))
                .when(selected > 0, |d| {
                    d.child(action(
                        cx,
                        format!("Apply {selected} changes"),
                        "check",
                        true,
                        |v, _, cx| {
                            if let Some(preview) = v.obs.preview.take() {
                                v.obs_job(Job::Apply(preview), cx);
                            }
                        },
                    ))
                }),
        )
    }
}
impl Mixer {
    fn obs_preferences(&mut self, cx: &mut Cx) {
        self.settings_page = panels::SettingsPage::Obs;
        self.open(Panel::Settings);
        self.obs_tick(cx);
    }
    pub fn obs_route_help(&self, targets: Vec<Assignment>, cx: &Cx) -> Div {
        let ui = &self.obs;
        let mut body = card().child(bold("Check cable tracks in OBS  ·  optional"));
        if ui.busy {
            return body.child(note("Reading OBS audio settings…"));
        }
        if !ui.notice.is_empty() {
            body = body.child(note(ui.notice.clone()).text_color(rgb(if ui.failed {
                RED
            } else {
                MINT
            })));
        }
        let settings = action(cx, "OBS audio settings", "settings", false, |v, _, cx| {
            v.obs_preferences(cx)
        });
        let Some(current) = &ui.current else {
            return body.child(note("Connect to OBS on this computer and close Settings to come back. You can preview adding missing cables or setting the track boxes. The steps below also work by hand.")).child(settings);
        };
        let mut controls = row()
            .gap(px(7.))
            .flex_wrap()
            .child(action(
                cx,
                "Refresh OBS",
                "refresh-cw",
                false,
                |v, _, cx| v.obs_job(Job::Refresh, cx),
            ))
            .child(settings);
        if ui.route_stale {
            return body
                .child(note("Refresh OBS to check the current tracks."))
                .child(controls);
        }
        let report = routing::inspect(current, targets);
        body=body.child(note(format!("Collection  ·  {}. Check the active scene, any separate app sources and output settings yourself.",report.collection)));
        if let Some(preview) = ui.new_sources.as_ref().filter(|p| p.report == report) {
            body = body.child(bold(format!(
                "Add to the current scene · {}",
                preview.scene
            )));
            for target in &preview.missing {
                let tracks = (1..=6)
                    .filter(|n| target.tracks & (1 << (n - 1)) != 0)
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(" + ");
                body = body.child(
                    note(format!(
                        "{}  ·  {}  →  tracks {tracks}",
                        add_sources::label(target),
                        target.device.name
                    ))
                    .text_color(rgb(TEXT)),
                );
            }
            let request = preview.clone();
            return body.child(note("Stop recording, streaming and Replay Buffer first. The new inputs will be checked while hidden, then enabled. Existing sources stay in place. To undo, remove the new inputs in OBS."))
                .child(controls.child(action(cx,"Cancel","x",false,|v,_,_|v.obs.new_sources=None))
                .child(action(cx,"Add to OBS","plus",true,move|v,_,cx|v.obs_job(Job::AddSources(request.clone()),cx))));
        }
        for text in &report.matched {
            body = body.child(note(text.clone()).text_color(rgb(TEXT)));
        }
        for text in report.blocked.iter().chain(&report.warnings) {
            body = body.child(note(text.clone()).text_color(rgb(AMBER)));
        }
        if !report.blocked.is_empty() {
            controls = controls.child(action(
                cx,
                "Preview new sources",
                "plus",
                true,
                move |v, _, cx| v.obs_job(Job::PreviewSources(report.clone()), cx),
            ));
        } else if report.ready() {
            body=body.child(note("This saves an OBS audio backup, then changes the listed track boxes in every scene that uses these sources. Stop streaming, recording and Replay Buffer first."));
            controls = controls.child(action(
                cx,
                "Apply OBS tracks",
                "check",
                true,
                move |v, _, cx| v.obs_job(Job::Assign(report.clone()), cx),
            ));
        }
        body.child(controls)
    }
}
#[cfg(feature = "visual-test")]
impl Mixer {
    pub fn preview_obs_inputs(&mut self, targets: Vec<Assignment>, adding: bool) {
        use serde_json::json;
        use snapshot::{Property, Source};
        let mut live = Snapshot {
            obs_version: "30.0.2".into(),
            collection: "My stream".into(),
            sources: Vec::new(),
        };
        if adding {
            self.obs.new_sources = Some(add_sources::Preview {
                scene: "Gameplay".into(),
                scene_uuid: None,
                report: routing::inspect(&live, targets.clone()),
                missing: targets,
            });
        } else {
            for target in targets {
                let mut source = Source {
                    name: add_sources::label(&target),
                    kind: "wasapi_input_capture".into(),
                    ..Default::default()
                };
                let id = target.device.id.strip_prefix("wasapi:").unwrap().to_owned();
                source.properties.insert(Property::Device, json!(id));
                source.properties.insert(Property::Volume, json!(1.));
                source.properties.insert(
                    Property::Tracks,
                    json!({"1":true,"2":true,"3":false,"4":false,"5":false,"6":false}),
                );
                source.devices.push((id, target.device.name));
                live.sources.push(source);
            }
        }
        self.obs.current = Some(live);
    }
}
