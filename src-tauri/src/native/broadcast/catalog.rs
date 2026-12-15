//! Supported tasks are explicit. A Twitch replay, a different local mix and
//! isolated editing tracks require different audio assignments in each host.
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Host {
    #[default]
    Obs,
    Streamlabs,
    Meld,
    Xsplit,
    Prism,
    Vmix,
    Other,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Goal {
    #[default]
    Live,
    Record,
    Both,
    Replay,
    Different,
    Edit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Method {
    Direct,
    #[default]
    One,
    Two,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    Program,
    Clean,
    Music,
    Voice,
    Rest,
}

impl Host {
    pub const ALL: [Self; 7] = [
        Self::Obs,
        Self::Streamlabs,
        Self::Meld,
        Self::Xsplit,
        Self::Prism,
        Self::Vmix,
        Self::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Obs => "OBS Studio",
            Self::Streamlabs => "Streamlabs Desktop",
            Self::Meld => "Meld Studio",
            Self::Xsplit => "XSplit Broadcaster",
            Self::Prism => "PRISM Live Studio",
            Self::Vmix => "vMix",
            Self::Other => "Another app",
        }
    }
    pub fn platform(self) -> &'static str {
        match self {
            Self::Obs => "Windows, macOS & Linux",
            Self::Streamlabs | Self::Meld | Self::Prism => "Windows & macOS",
            Self::Xsplit | Self::Vmix => "Windows",
            Self::Other => "Any app with a mic input",
        }
    }
    pub fn available_here(self) -> bool {
        matches!(self, Self::Obs | Self::Other)
            || cfg!(windows)
            || cfg!(target_os = "macos") && !matches!(self, Self::Xsplit | Self::Vmix)
    }
    pub fn glyph(self) -> (&'static str, u32) {
        match self {
            Self::Obs => ("radio", 0xb997ff),
            Self::Streamlabs => ("audio-lines", 0x60ddbf),
            Self::Meld => ("panels-top-left", 0xffaa79),
            Self::Xsplit => ("monitor", 0x80beff),
            Self::Prism => ("tv-minimal-play", 0xf591c1),
            Self::Vmix => ("sliders-horizontal", 0xffcf76),
            Self::Other => ("mic", 0xbcb4cf),
        }
    }
    pub fn supports(self, goal: Goal) -> bool {
        match goal {
            Goal::Live | Goal::Record => true,
            Goal::Both => self != Self::Other,
            Goal::Replay => matches!(self, Self::Obs | Self::Streamlabs | Self::Meld),
            Goal::Different => matches!(self, Self::Obs | Self::Streamlabs | Self::Vmix),
            Goal::Edit => matches!(
                self,
                Self::Obs | Self::Streamlabs | Self::Meld | Self::Xsplit
            ),
        }
    }
    pub fn docs(self, goal: Goal) -> Option<&'static str> {
        Some(match (self,goal) {
            (Self::Obs, Goal::Replay) => "https://obsproject.com/kb/twitch-vod-track-guide",
            (Self::Obs, Goal::Live) => "https://obsproject.com/kb/audio-sources",
            (Self::Obs, _) => "https://obsproject.com/kb/advanced-recording-guide-and-multi-track-audio/",
            (Self::Streamlabs,Goal::Replay) => "https://support.streamlabs.com/hc/en-us/articles/27708339226779-How-to-use-Twitch-VOD-Track-in-Streamlabs-Desktop",
            (Self::Streamlabs,Goal::Live) => "https://support.streamlabs.com/hc/en-us/articles/52815306339867-Getting-Started-with-Streamlabs-Desktop",
            (Self::Streamlabs,_) => "https://support.streamlabs.com/hc/en-us/articles/4413174859291-How-to-use-multi-track-recording-in-Streamlabs-Desktop",
            (Self::Meld, Goal::Edit) => "https://meldstudio.co/docs/recording/multitrack-recording/",
            (Self::Meld, _) => "https://meldstudio.co/docs/audio/",
            (Self::Xsplit, Goal::Edit) => "https://support.xsplit.com/en/article/output-plugin-properties-1a6jvje/",
            (Self::Xsplit, _) => "https://support.xsplit.com/en/article/audio-device-1lff9z/",
            (Self::Prism, _) => "https://guide.prismlive.com/desktop/guides/getting-started-with-prism-desktop",
            (Self::Vmix, Goal::Different) => "https://www.vmix.com/help29/OutputAudioChannels.html",
            (Self::Vmix, _) => "https://www.vmix.com/help29/AudioInput.html",
            (Self::Other, _) => return None,
        })
    }
}

impl Goal {
    pub const ALL: [Self; 6] = [
        Self::Live,
        Self::Record,
        Self::Both,
        Self::Replay,
        Self::Different,
        Self::Edit,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Live => "Stream live",
            Self::Record => "Record a video",
            Self::Both => "Stream and record",
            Self::Replay => "Keep music out of Twitch replays",
            Self::Different => "Record a different mix",
            Self::Edit => "Edit voice and game separately",
        }
    }
    pub fn explain(self) -> &'static str {
        match self {
            Self::Live => "Send one mix to viewers. Keep your headphones independent.",
            Self::Record => "Save a single mix with your video, without going live.",
            Self::Both => "Save the same audio that your viewers hear.",
            Self::Replay => {
                "Let viewers hear music live and leave it out of the saved video (VOD)."
            }
            Self::Different => "Send one mix live and save another to your computer.",
            Self::Edit => "Save the microphone and other sounds on separate tracks for editing.",
        }
    }
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Live => "radio",
            Self::Record => "disc-3",
            Self::Both => "tv-minimal-play",
            Self::Replay => "music-2",
            Self::Different => "arrow-right-left",
            Self::Edit => "audio-lines",
        }
    }
    pub fn split(self) -> bool {
        matches!(self, Self::Replay | Self::Different | Self::Edit)
    }
}

impl Method {
    pub const ALL: [Self; 3] = [Self::One, Self::Two, Self::Direct];
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "No cable",
            Self::One => "One cable",
            Self::Two => "Two cables",
        }
    }
    pub fn valid(self, host: Host, goal: Goal) -> bool {
        host.supports(goal)
            && match self {
                Self::Two => goal.split() && host != Host::Xsplit,
                Self::One => {
                    goal != Goal::Different && !(host == Host::Xsplit && goal == Goal::Edit)
                }
                Self::Direct => true,
            }
    }
    pub fn roles(self, host: Host, goal: Goal) -> &'static [Role] {
        use Role::*;
        match (self, host, goal) {
            (Self::Direct, _, _) => &[],
            (Self::One, _, Goal::Replay) => &[Clean],
            (Self::One, _, Goal::Edit) => &[Rest],
            (Self::Two, Host::Meld, Goal::Replay) => &[Clean, Music],
            (Self::Two, _, Goal::Replay | Goal::Different) => &[Program, Clean],
            (Self::Two, _, Goal::Edit) => &[Voice, Rest],
            _ => &[Program],
        }
    }
}

impl Role {
    pub fn name(self, goal: Goal) -> &'static str {
        match self {
            Self::Program if goal == Goal::Record => "Recording Mix",
            Self::Program => "Live Mix",
            Self::Clean if goal == Goal::Replay => "VOD Mix",
            Self::Clean => "Recording Mix",
            Self::Music => "Music Only",
            Self::Voice => "Voice Only",
            Self::Rest => "Game & Sounds",
        }
    }
    pub fn caption(self, goal: Goal) -> &'static str {
        match self {
            Self::Program if goal == Goal::Record => "Recording",
            Self::Program if goal == Goal::Both => "Live + recording",
            Self::Program => "Live",
            Self::Clean if goal == Goal::Replay => "Without music",
            Self::Clean => "Recording",
            Self::Music => "Music only",
            Self::Voice => "Voice only",
            Self::Rest => "Without your mic",
        }
    }
    pub fn kind(self) -> &'static str {
        match self {
            Self::Program => "stream",
            Self::Clean => "video",
            Self::Music => "music",
            Self::Voice => "mic",
            Self::Rest => "game",
        }
    }
}
