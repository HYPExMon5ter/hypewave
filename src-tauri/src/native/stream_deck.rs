//! Stream Deck exports are local, user-initiated and never write into Elgato's
//! profile store. Profiles point to mixer names, not audio files or endpoints.
use super::*;
use serde_json::{json, Map};
use std::io::{Cursor, Write};
use uuid::Uuid;
use zip::{write::SimpleFileOptions, ZipWriter};

const INSTALLER: &[u8] = include_bytes!("../../../stream-deck/HYPEWave.streamDeckPlugin");
const PLUGIN: &str = "app.hypewave.mixer";
const MAX_PAGES: usize = 10;

#[derive(Clone, Copy)]
struct Model {
    name: &'static str,
    id: &'static str,
    columns: usize,
    rows: usize,
    dials: usize,
}
// The identifiers and geometry correspond to the 7.6.1 default profiles.
const MODELS: [Model; 5] = [
    Model {
        name: "15 keys",
        id: "20GAA9902",
        columns: 5,
        rows: 3,
        dials: 0,
    },
    Model {
        name: "Mini",
        id: "20GAI9901",
        columns: 3,
        rows: 2,
        dials: 0,
    },
    Model {
        name: "XL",
        id: "20GAT9902",
        columns: 8,
        rows: 4,
        dials: 0,
    },
    Model {
        name: "+",
        id: "20GBD9901",
        columns: 4,
        rows: 2,
        dials: 4,
    },
    Model {
        name: "Neo",
        id: "20GBJ9901",
        columns: 4,
        rows: 2,
        dials: 0,
    },
];

#[derive(Clone, PartialEq)]
enum Group {
    Mixer,
    Mix(String),
    Sounds,
}

pub(super) struct Options {
    model: usize,
    groups: Vec<Group>,
    saving: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            model: 0,
            groups: vec![Group::Mixer],
            saving: false,
        }
    }
}

#[cfg(feature = "visual-test")]
impl Options {
    pub(super) fn preview(&self) -> (usize, usize) {
        (self.model, self.groups.len())
    }
}
impl Mixer {
    pub fn stream_deck_controls(&self, cx: &Cx) -> Div {
        let panel = col().gap(px(9.)).child(section("Stream Deck")).child(card()
            .child(note("Install the plugin once. Double-click the saved file in Windows or macOS with Stream Deck 7.1 or newer."))
            .child(action(cx,"Save Stream Deck plugin","download",false,|v,_,cx|v.export_deck(true,cx)))
            .child(note("To use the keys, enable Local agent control in General and close Settings. Keep HYPEWave running.")));
        let mut models = row().gap(px(5.));
        for (i, model) in MODELS.iter().enumerate() {
            let selected = self.deck.model == i;
            models = models.child(tap(
                cx,
                format!("Deck {}", model.name),
                row()
                    .flex_1()
                    .h(px(32.))
                    .rounded(px(7.))
                    .justify_center()
                    .bg(rgb(if selected { PURPLE } else { HEAD }))
                    .text_color(rgb(if selected { INK } else { TEXT }))
                    .hover(|s| s.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                    .child(model.name),
                move |v, _, _| v.deck.model = i,
            ));
        }
        let mut config=card()
            .child(section("Build a profile")).child(models)
            .child(note("Choose pages. Keys toggle mute or play sounds. Stream Deck + dials adjust volume. Each profile includes the selected names, without audio files."))
            .child(self.deck_group(cx,Group::Mixer,"Channel and mix levels".into()));
        for mix in &self.s.p().mixes {
            config = config.child(self.deck_group(
                cx,
                Group::Mix(mix.name.clone()),
                format!("Sends to {}", mix.name),
            ));
        }
        if !self.s.bank.clips().is_empty() {
            config = config.child(self.deck_group(cx, Group::Sounds, "Soundboard pads".into()));
        }
        panel.child(config.child(action(
            cx,
            "Export Stream Deck profile",
            "save",
            true,
            |v, _, cx| v.export_deck(false, cx),
        )))
    }

    fn deck_group(&self, cx: &Cx, group: Group, title: String) -> Stateful<Div> {
        toggle(
            cx,
            title,
            self.deck.groups.contains(&group),
            move |v, _, _| {
                let selected = &mut v.deck.groups;
                if selected.contains(&group) {
                    selected.retain(|g| g != &group)
                } else {
                    selected.push(group.clone())
                }
            },
        )
    }

    fn export_deck(&mut self, installer: bool, cx: &mut Cx) {
        if self.s.simulated || self.deck.saving {
            return;
        }
        self.deck.saving = true;
        let model = MODELS[self.deck.model];
        let groups = self.deck.groups.clone();
        let profile = self.s.p().clone();
        let bank = self.s.bank.clone();
        // Exporting only reads a copy. The mixer stays usable behind the dialog.
        let task = cx.background_spawn(async move {
            if installer {
                return save("streamDeckPlugin", INSTALLER);
            }
            let pads = bank
                .clips()
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>();
            save(
                "streamDeckProfile",
                &profile_bytes(&profile, &pads, model, &groups)?,
            )
        });
        cx.spawn(async move |this, cx| {
            let saved = task.await;
            let _ = this.update(cx, |v, cx| {
                v.deck.saving = false;
                match saved {
                    Ok(true) => {
                        v.info = if installer {
                            "Open the saved plugin to install it in Stream Deck."
                        } else {
                            "Open the saved profile in Stream Deck after installing the HYPEWave plugin."
                        }
                        .into()
                    }
                    Ok(false) => (),
                    Err(e) => v.error = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn save(extension: &str, bytes: &[u8]) -> Result<bool> {
    let Some(path) = rfd::FileDialog::new()
        .set_file_name(format!("HYPEWave.{extension}"))
        .add_filter("Stream Deck", &[extension])
        .save_file()
    else {
        return Ok(false);
    };
    if !path
        .extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| x.eq_ignore_ascii_case(extension))
    {
        return Err(format!("Choose a file ending in .{extension}."));
    }
    let parent = path.parent().ok_or("Invalid export folder.")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(storage::error)?;
    temp.write_all(bytes).map_err(storage::error)?;
    temp.as_file().sync_all().map_err(storage::error)?;
    temp.persist(path).map_err(storage::error)?;
    Ok(true)
}

// Stream Deck v2 page directories encode the 128 UUID bits from left to
// right. Two trailing zero bits finish the last symbol. The final Z is literal.
fn page_folder(id: Uuid) -> String {
    const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHIJKLMNOPQRSTVW";
    let bits = id.as_u128();
    let mut folder = String::with_capacity(27);
    for i in 0..26 {
        let index = ((bits << (i * 5)) >> 123) as usize;
        folder.push(ALPHABET[index] as char)
    }
    folder.push('Z');
    folder
}

fn command(kind: &str, settings: Value) -> Value {
    let (name, uuid) = match kind {
        "previous" => (
            "Previous Page",
            "com.elgato.streamdeck.page.previous".into(),
        ),
        "next" => ("Next Page", "com.elgato.streamdeck.page.next".into()),
        "stop" => ("Stop All Sounds", format!("{PLUGIN}.stop")),
        "pad" => ("Play Sound", format!("{PLUGIN}.pad")),
        _ => ("Mute & Volume", format!("{PLUGIN}.level")),
    };
    json!({"ActionID":Uuid::new_v4().to_string(),"LinkedTitle":true,"Name":name,"Settings":settings,
        "State":0,"States":[{}],"UUID":uuid})
}

struct Page {
    name: String,
    keys: Vec<Value>,
    dials: Vec<Value>,
}

fn validate_labels<'a>(names: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    for name in names {
        if name.trim().is_empty() || !seen.insert(name.trim().to_ascii_lowercase()) {
            return Err(
                "Assign unique, nonempty names before exporting a Stream Deck profile.".into(),
            );
        }
    }
    Ok(())
}

fn build_pages(p: &Profile, pads: &[&str], model: Model, groups: &[Group]) -> Result<Vec<Page>> {
    let mut pages = Vec::new();
    let room = model.columns * model.rows - 2; // previous and next
    if groups.iter().any(|g| *g != Group::Sounds) {
        validate_labels(p.channels.iter().map(|c| c.bus.name.as_str()))?;
        validate_labels(p.mixes.iter().map(|m| m.name.as_str()))?;
    }
    for group in groups {
        let mut levels = Vec::new();
        let name = match group {
            Group::Mixer => {
                levels.extend(
                    p.channels
                        .iter()
                        .map(|c| json!({"target":"channel","channel":c.bus.name})),
                );
                levels.extend(p.mixes.iter().map(|m| json!({"target":"mix","mix":m.name})));
                "Mixer"
            }
            Group::Mix(name) => {
                let Some(i) = p.mixes.iter().position(|m| m.name == *name) else {
                    continue;
                };
                levels.push(json!({"target":"mix","mix":name}));
                for c in &p.channels {
                    if matches!(c.sends.get(i), Some(Some(_))) {
                        levels.push(json!({"target":"route","channel":c.bus.name,"mix":name}));
                    }
                }
                name.as_str()
            }
            Group::Sounds => {
                validate_labels(pads.iter().copied())?;
                let mut keys = vec![command("stop", json!({}))];
                keys.extend(pads.iter().map(|name| command("pad", json!({"name":name}))));
                if !pads.is_empty() {
                    for chunk in keys.chunks(room) {
                        pages.push(Page {
                            name: "Soundboard".into(),
                            keys: chunk.to_vec(),
                            dials: vec![],
                        });
                    }
                }
                continue;
            }
        };
        let count = if model.dials > 0 { model.dials } else { room };
        for chunk in levels.chunks(count) {
            let controls = || {
                chunk
                    .iter()
                    .map(|settings| command("level", settings.clone()))
                    .collect()
            };
            pages.push(Page {
                name: name.to_owned(),
                keys: controls(),
                dials: if model.dials > 0 { controls() } else { vec![] },
            });
        }
    }
    if pages.is_empty() {
        return Err("Choose at least one available group to export.".into());
    }
    if pages.len() > MAX_PAGES {
        return Err(format!(
            "This selection needs {} pages. Select fewer groups to fit the 10-page limit.",
            pages.len()
        ));
    }
    Ok(pages)
}

fn profile_bytes(p: &Profile, pads: &[&str], model: Model, groups: &[Group]) -> Result<Vec<u8>> {
    let pages = build_pages(p, pads, model, groups)?;
    let ids: Vec<_> = pages.iter().map(|_| Uuid::new_v4()).collect();
    let page_names: Vec<_> = ids.iter().map(Uuid::to_string).collect();
    let default_id = Uuid::new_v4();
    let root = format!(
        "{}.sdProfile",
        Uuid::new_v4().to_string().to_ascii_uppercase()
    );
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |path: String, value: Value| -> Result<()> {
        zip.start_file(
            path,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .map_err(storage::error)?;
        zip.write_all(&serde_json::to_vec(&value).map_err(storage::error)?)
            .map_err(storage::error)
    };
    add(
        format!("{root}/manifest.json"),
        json!({
            "Device":{"Model":model.id,"UUID":""},"Name":"HYPEWave","Version":"2.0",
            "Pages":{"Current":page_names[0],"Default":default_id.to_string(),"Pages":page_names}
        }),
    )?;
    // Default is the blank page template. It is separate from the visible pages.
    let save_page = |page: Page, id: Uuid, prev: bool, next: bool| {
        let mut keys = Map::new();
        let pos = |i: usize| format!("{},{}", i % model.columns, i / model.columns);
        for (slot, action) in page.keys.into_iter().enumerate() {
            keys.insert(pos(slot), action);
        }
        if prev {
            keys.insert(
                pos(model.columns * model.rows - 2),
                command("previous", json!({})),
            );
        }
        if next {
            keys.insert(
                pos(model.columns * model.rows - 1),
                command("next", json!({})),
            );
        }
        let mut controllers = vec![json!({"Type":"Keypad","Actions":keys})];
        if model.dials > 0 {
            let mut actions = Map::new();
            for (slot, mut dial) in page.dials.into_iter().enumerate() {
                dial["Encoder"] = json!({});
                actions.insert(pos(slot), dial);
            }
            controllers.push(json!({"Type":"Encoder","Actions":actions}));
        }
        (
            format!("{root}/Profiles/{}/manifest.json", page_folder(id)),
            json!({"Controllers":controllers,"Name":page.name,"Icon":""}),
        )
    };
    let (path, data) = save_page(
        Page {
            name: String::new(),
            keys: vec![],
            dials: vec![],
        },
        default_id,
        false,
        false,
    );
    add(path, data)?;
    for (i, page) in pages.into_iter().enumerate() {
        let (path, data) = save_page(page, ids[i], i > 0, i + 1 < ids.len());
        add(path, data)?;
    }
    Ok(zip.finish().map_err(storage::error)?.into_inner())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use zip::ZipArchive;

    #[test]
    fn page_directory_matches_desktop_76_default_profiles() {
        // Known-answer pairs from the public default (non-user) profile files.
        for (uuid, folder) in [
            (
                "9c43c0a0-1617-44f3-8552-6f67b5c20506",
                "JH1S180M2T2F71AIDTJRBGG50OZ",
            ),
            (
                "2c78e885-76f5-4fa7-9051-3e1fdc7cf6d2",
                "5HSEH1BMVL7QF42H7OFTOW7MQ8Z",
            ),
            (
                "fca9bcac-ff0f-4ccd-8811-9af6dc361030",
                "WIKRPB7W1T6CR20HJBRDODGG60Z",
            ),
        ] {
            assert_eq!(page_folder(uuid.parse().unwrap()), folder);
        }
    }

    #[test]
    fn archive_references_installed_actions_and_fits_every_supported_model() {
        let mut plugin = ZipArchive::new(Cursor::new(INSTALLER)).unwrap();
        let manifest: Value = serde_json::from_reader(
            plugin
                .by_name(&format!("{PLUGIN}.sdPlugin/manifest.json"))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["UUID"], PLUGIN);
        let declared = manifest["Actions"].as_array().unwrap();
        let p = Profile::default();
        let groups = [
            Group::Mixer,
            Group::Mix(p.mixes[0].name.clone()),
            Group::Sounds,
        ];
        for model in MODELS {
            let data = profile_bytes(&p, &["One", "Two 💜"], model, &groups).unwrap();
            let mut archive = ZipArchive::new(Cursor::new(data)).unwrap();
            let root = archive
                .by_index(0)
                .unwrap()
                .name()
                .unwrap()
                .split('/')
                .next()
                .unwrap()
                .to_owned();
            assert!(root.ends_with(".sdProfile"));
            let header: Value =
                serde_json::from_reader(archive.by_name(&format!("{root}/manifest.json")).unwrap())
                    .unwrap();
            assert_eq!(header["Device"]["Model"], model.id);
            let ids = header["Pages"]["Pages"].as_array().unwrap();
            assert_eq!(ids[0], header["Pages"]["Current"]);
            assert_eq!(archive.len(), ids.len() + 2);
            let mut action_ids = HashSet::new();
            let mut pads = vec![];
            let mut stops = 0;
            let mut dials = 0;
            let mut sends = 0;
            for (index, id) in ids
                .iter()
                .chain(std::iter::once(&header["Pages"]["Default"]))
                .enumerate()
            {
                let dir = page_folder(id.as_str().unwrap().parse().unwrap());
                let page: Value = serde_json::from_reader(
                    archive
                        .by_name(&format!("{root}/Profiles/{dir}/manifest.json"))
                        .unwrap(),
                )
                .unwrap();
                let mut prev = false;
                let mut next = false;
                for controller in page["Controllers"].as_array().unwrap() {
                    let dial = controller["Type"] == "Encoder";
                    for (slot, action) in controller["Actions"].as_object().unwrap() {
                        assert!(index < ids.len(), "default template must be empty");
                        let (x, y) = slot.split_once(',').unwrap();
                        assert!(
                            x.parse::<usize>().unwrap()
                                < if dial { model.dials } else { model.columns }
                        );
                        assert!(y.parse::<usize>().unwrap() < if dial { 1 } else { model.rows });
                        assert!(action_ids.insert(action["ActionID"].as_str().unwrap().to_owned()));
                        let uuid = action["UUID"].as_str().unwrap();
                        if uuid == "com.elgato.streamdeck.page.previous" {
                            prev = true;
                            continue;
                        }
                        if uuid == "com.elgato.streamdeck.page.next" {
                            next = true;
                            continue;
                        }
                        assert!(declared.iter().any(|a| a["UUID"] == uuid));
                        if dial {
                            assert!(uuid.ends_with(".level"));
                            dials += 1;
                        } else if uuid.ends_with(".pad") {
                            pads.push(action["Settings"]["name"].as_str().unwrap().to_owned());
                        } else if uuid.ends_with(".stop") {
                            stops += 1;
                        } else if action["Settings"]["target"] == "route" {
                            sends += 1;
                            assert_eq!(action["Settings"]["mix"], p.mixes[0].name);
                        }
                    }
                }
                assert_eq!(prev, index > 0 && index < ids.len());
                assert_eq!(next, index + 1 < ids.len());
            }
            assert_eq!(
                sends,
                p.channels.iter().filter(|c| c.sends[0].is_some()).count()
            );
            assert_eq!(pads, ["One", "Two 💜"]);
            assert_eq!(stops, 1);
            assert_eq!(dials > 0, model.dials > 0);
        }
    }

    #[test]
    fn profile_export_rejects_empty_ambiguous_and_oversized_selections() {
        let p = Profile::default();
        assert!(profile_bytes(&p, &[], MODELS[0], &[]).is_err());
        assert!(profile_bytes(&p, &["hello", "HELLO"], MODELS[0], &[Group::Sounds]).is_err());
        let groups = vec![Group::Mixer; 11];
        assert!(profile_bytes(&p, &[], MODELS[0], &groups)
            .unwrap_err()
            .contains("10-page"));
    }
}
