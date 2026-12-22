//! Audio engine shared by the desktop app and device-independent tests.
pub mod apps;
pub mod archive;
pub mod audio;
mod automatic;
pub mod board;
#[cfg(windows)]
mod com;
pub mod dsp;
pub mod engine;
pub mod library;
pub mod peers;
pub mod plugins;
mod realtime;
mod resample;
pub mod virtuals;
pub mod wave;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub game: bool,
}
