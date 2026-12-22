//! Additional stereo effect formats. Only the disposable worker instantiates
//! plugins. Only the local folder picker can add a trusted directory.
use super::{decode, editor, encode, Block, Overrides, WIRE};
use serde_json::Value;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::RwLock,
};

#[cfg(target_os = "macos")]
mod audio_unit;
mod vst2;

type Result<T> = std::result::Result<T, String>;

const FOLDER_KEY: &str = "HYPEWAVE_WORKER_VST2";
static EXTRA_FOLDER: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Set from the local installation's preferences, never a portable mixer.
pub fn set_vst2_directory(folder: Option<PathBuf>) {
    *EXTRA_FOLDER.write().unwrap() = folder.filter(|p| p.is_absolute() && p.parent().is_some());
}

pub(super) fn configure_child(cmd: &mut Command) {
    cmd.env_remove(FOLDER_KEY);
    if let Some(root) = EXTRA_FOLDER.read().unwrap().as_ref() {
        cmd.env(FOLDER_KEY, root);
    }
}

pub(super) fn configure_worker() {
    set_vst2_directory(std::env::var_os(FOLDER_KEY).map(PathBuf::from));
}

const EXTENSION: &str = if cfg!(windows) {
    "dll"
} else if cfg!(target_os = "macos") {
    "vst"
} else {
    "so"
};

fn is_vst2(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(EXTENSION))
}

fn is_au(_path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        _path.starts_with("Audio Units") && _path.extension().is_some_and(|ext| ext == "au")
    }
    #[cfg(not(target_os = "macos"))]
    false
}

pub fn parameter_editor_only(path: &str) -> bool {
    !cfg!(windows) && matches_format(path)
}

pub(super) fn matches_format(path: &str) -> bool {
    is_vst2(Path::new(path)) || is_au(Path::new(path))
}

fn roots() -> Vec<PathBuf> {
    let mut directories = Vec::new();
    #[cfg(windows)]
    {
        if let Some(programs) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
            directories.push(programs.join("VSTPlugins"));
            directories.push(programs.join("Steinberg").join("VSTPlugins"));
        }
        if let Some(common) = std::env::var_os("CommonProgramFiles").map(PathBuf::from) {
            directories.push(common.join("VST2"));
        }
        if let Some(data) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            directories.push(data.join("Programs").join("Common").join("VST2"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        directories.push(PathBuf::from("/Library/Audio/Plug-Ins/VST"));
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            directories.push(home.join("Library/Audio/Plug-Ins/VST"));
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        directories.extend([
            PathBuf::from("/usr/lib/vst"),
            PathBuf::from("/usr/local/lib/vst"),
        ]);
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            directories.push(home.join(".vst"));
        }
    }
    if let Some(folder) = EXTRA_FOLDER.read().unwrap().as_ref() {
        directories.push(folder.clone());
    }
    directories
}

fn scan_folders(directories: Vec<PathBuf>, found: &mut Vec<String>) {
    for root in directories {
        if !root.is_absolute() || !root.is_dir() || root.parent().is_none() {
            continue;
        }
        let Ok(allowed) = root.canonicalize() else {
            continue;
        };
        let files = walkdir::WalkDir::new(&root)
            .max_depth(8)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                !entry.path_is_symlink()
                    && !entry
                        .path()
                        .extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("vst3"))
            });
        for entry in files.take(10_000).flatten() {
            if !is_vst2(entry.path())
                || entry.depth() == 0
                || (if cfg!(target_os = "macos") {
                    !entry.file_type().is_dir()
                } else {
                    !entry.file_type().is_file()
                })
            {
                continue;
            }
            if entry
                .path()
                .canonicalize()
                .is_ok_and(|p| p.starts_with(&allowed) && is_vst2(&p))
            {
                if let Some(p) = entry.path().to_str() {
                    found.push(p.into());
                }
            }
        }
    }
}

pub(super) fn discover(found: &mut Vec<String>) {
    scan_folders(roots(), found);
    #[cfg(target_os = "macos")]
    audio_unit::discover(found);
    found.sort_unstable();
    found.dedup();
}

/// Whether discover() lists `path`, without walking every plugin folder.
pub(super) fn installed(path: &str) -> bool {
    #[cfg(target_os = "macos")]
    if is_au(Path::new(path)) {
        let mut names = Vec::new();
        audio_unit::discover(&mut names);
        return names.iter().any(|name| name == path);
    }
    roots().iter().any(|root| listed(root, Path::new(path)))
}

/// Whether scan_folders(root) lists `path`, decided from its own ancestors.
fn listed(root: &Path, path: &Path) -> bool {
    let not_bundle = |p: &Path| {
        !p.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("vst3"))
    };
    let real_dir =
        |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) && not_bundle(p);
    if !root.is_absolute() || root.parent().is_none() || !real_dir(root) || !is_vst2(path) {
        return false;
    }
    let Ok(below) = path.strip_prefix(root) else {
        return false;
    };
    // Same spelling as the walk produces, with only plain names below the root.
    let depth = below.components().count();
    let mut current = root.to_path_buf();
    for (i, part) in below.components().enumerate() {
        let std::path::Component::Normal(name) = part else {
            return false;
        };
        current.push(name);
        if i + 1 < depth && !real_dir(&current) {
            return false;
        }
    }
    if !(1..=8).contains(&depth) || current.as_os_str() != path.as_os_str() {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let kind = if cfg!(target_os = "macos") {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    kind && root.canonicalize().is_ok_and(|allowed| {
        path.canonicalize()
            .is_ok_and(|p| p.starts_with(&allowed) && is_vst2(&p))
    })
}

trait Processor {
    fn describe(&mut self, applied: &Overrides) -> Result<Vec<Value>>;
    fn start(&mut self, overrides: &Overrides) -> Result<()>;
    fn process(&mut self, block: &mut Block) -> Result<()>;
    fn edit(
        &mut self,
        _input: &mut (impl Read + Send),
        _output: &mut (impl Write + Send),
        _overrides: &Overrides,
    ) -> Result<super::EditorState> {
        Err("Edit this effect with Parameters.".into())
    }
}

pub(super) fn run(
    path: &Path,
    input: impl Read + Send,
    output: &mut (impl Write + Send),
    inspect: bool,
    parameters: &str,
    preset: &mut [u8],
) -> Result<()> {
    let overrides: Overrides = serde_json::from_str(parameters).map_err(|e| e.to_string())?;
    if overrides.len() > 128 || overrides.values().any(|v| !(0.0..=1.0).contains(v)) {
        return Err("Invalid effect parameters.".into());
    }
    #[cfg(target_os = "macos")]
    if is_au(path) {
        if !preset.is_empty() {
            return Err("This Audio Unit supports parameter settings only.".into());
        }
        return stream(
            audio_unit::Unit::open(path)?,
            input,
            output,
            inspect,
            overrides,
        );
    }
    stream(
        vst2::Effect::open(path, preset)?,
        input,
        output,
        inspect,
        overrides,
    )
}

fn stream(
    mut plugin: impl Processor,
    mut input: impl Read + Send,
    output: &mut (impl Write + Send),
    inspect: bool,
    mut overrides: Overrides,
) -> Result<()> {
    if inspect {
        let bytes = serde_json::to_vec(&plugin.describe(&overrides)?).map_err(|e| e.to_string())?;
        if bytes.len() > 524288 {
            return Err("Too many plugin parameters.".into());
        }
        return output
            .write_all(&bytes)
            .and_then(|_| output.flush())
            .map_err(|e| e.to_string());
    }
    plugin.start(&overrides)?;
    let mut reply = None;
    let mut block = [[0.0; 2]; super::FRAMES];
    let mut wire = [0u8; WIRE];
    // An editor session pumps native UI on this thread. Keep audio priority
    // for block processing only. Get it before audio depends on this effect,
    // because a busy CPU can keep a normal thread waiting for a second.
    let mut realtime = Some(crate::realtime::Realtime::enter());
    output
        .write_all(b"READY\n")
        .and_then(|_| output.flush())
        .map_err(|e| e.to_string())?;
    while input.read_exact(&mut wire).is_ok() {
        let open = editor::take_request(&mut wire);
        decode(&wire, &mut block).map_err(|e| e.to_string())?;
        plugin.process(&mut block)?;
        encode(&block, &mut wire);
        editor::respond(output, &mut wire, reply.take()).map_err(|e| e.to_string())?;
        if open.is_some() {
            drop(realtime.take());
            let result = plugin.edit(&mut input, output, &overrides);
            realtime = Some(crate::realtime::Realtime::enter());
            if let Ok(saved) = &result {
                overrides = saved.parameters.clone();
            }
            reply = Some(serde_json::to_vec(&result).map_err(|e| e.to_string())?);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_is_bounded_to_the_selected_format_and_rejects_links() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let file = |p: &Path| {
            let path = p.join(format!("Level.{EXTENSION}"));
            if cfg!(target_os = "macos") {
                std::fs::create_dir(&path).unwrap()
            } else {
                std::fs::write(&path, b"no code").unwrap()
            }
            path
        };
        let nested = root.path().join("nested");
        std::fs::create_dir(&nested).unwrap();
        let allowed = file(&nested);
        file(outside.path());
        let bundle = root.path().join("Do not inspect.vst3");
        std::fs::create_dir(&bundle).unwrap();
        file(&bundle);
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
        let mut found = vec![];
        scan_folders(vec![root.path().into()], &mut found);
        assert_eq!(found, [allowed.to_str().unwrap()]);
        // The direct check accepts exactly what the walk lists.
        let spelled = format!(
            "{}{}nested{0}.{0}Level.{EXTENSION}",
            root.path().display(),
            std::path::MAIN_SEPARATOR
        );
        for (candidate, expected) in [
            (allowed.clone(), true),
            (outside.path().join(format!("Level.{EXTENSION}")), false),
            (bundle.join(format!("Level.{EXTENSION}")), false),
            (
                root.path().join("link").join(format!("Level.{EXTENSION}")),
                false,
            ),
            (root.path().join(format!("Missing.{EXTENSION}")), false),
            (PathBuf::from(spelled), false),
            (nested.clone(), false),
        ] {
            assert_eq!(listed(root.path(), &candidate), expected, "{candidate:?}");
        }
        assert!(matches_format(&found[0]));
        assert!(!parameter_editor_only("Level.vst3"));
    }
}
