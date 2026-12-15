//! One routing table drives the visible guide, clipboard and OBS track preview.
use super::catalog::{Goal::*, Host::*, Method::*, Role::*};
use super::*;

#[derive(Debug, Clone)]
pub(super) struct Feed {
    pub source: String,
    pub device: Option<Device>,
    pub destination: String,
    pub tracks: u8,
}

pub(super) struct Step {
    pub title: &'static str,
    pub text: String,
}

impl Step {
    fn new(title: &'static str, text: impl Into<String>) -> Self {
        Self {
            title,
            text: text.into(),
        }
    }
}

fn assignment(host: Host, goal: Goal, method: Method, role: Role) -> (&'static str, u8) {
    if host == Vmix {
        if role == Clean && method == Direct {
            return ("M + A · both", 0);
        }
        return if role == Clean {
            ("A only · local file", 0)
        } else {
            ("M · Master", 0)
        };
    }
    if host == Meld {
        return match role {
            Music => ("Live only · VOD-EXCL", 0),
            Clean => ("Live + replay", 0),
            Voice => ("Master + voice track", 0),
            Rest => ("Master + game track", 0),
            Program => ("Master", 0),
        };
    }
    if host == Xsplit && goal == Edit {
        return if role == Voice {
            ("Microphone", 0)
        } else {
            ("System Sound", 0)
        };
    }
    if !matches!(host, Obs | Streamlabs) {
        return ("Main audio", 0);
    }
    match role {
        Program if goal == Record => ("1 · recording", 1),
        Program if goal == Both => ("1 · live + recording", 1),
        Program => ("1 · live", 1),
        Clean if method == Two && goal == Replay => ("2 · replay", 2),
        Clean if method == Two => ("2 · recording", 2),
        Clean if goal == Replay => ("1 + 2 · live + replay", 3),
        Clean => ("1 + 2 · both", 3),
        Music => ("1 · live only", 1),
        Voice => ("1 + 2 · full + voice", 3),
        Rest => ("1 + 3 · full + game", 5),
    }
}

impl Plan {
    pub fn explain_method(&self) -> &'static str {
        match (self.method,self.goal,self.host) {
            (Direct,Edit,Xsplit)=>"Record your microphone and computer sound as separate tracks inside XSplit.",
            (Direct,_,_)=>"Add sources in the other app. This bypasses HYPEWave’s processing and needs no virtual devices.",
            (One,Replay,_)=>"Send a mix without music. Capture the music app separately for live viewers.",
            (One,Edit,_)=>"Send game and other sounds without your voice. Add the microphone separately in the recording app.",
            (Two,Replay,Meld)=>"Send music alone on one cable. Everything you want in the replay goes on the other.",
            (Two,Replay,_)=>"Send a complete live mix and a second mix without music. Keep the two on different tracks.",
            (Two,Different,_)=>"Give viewers one mix and save another. You choose the channels for each.",
            (Two,Edit,_)=>"Send your processed microphone separately from the game and other sounds.",
            _=>"One virtual cable carries a HYPEWave mix to the app, just like a microphone.",
        }
    }

    pub fn feeds(&self, p: &Profile) -> Vec<Feed> {
        let mut feeds = Vec::new();
        let mut push = |role: Role, source: String, device: Option<Device>| {
            let (destination, tracks) = assignment(self.host, self.goal, self.method, role);
            feeds.push(Feed {
                source,
                device,
                destination: destination.into(),
                tracks,
            })
        };
        for ch in &self.choices {
            push(
                ch.role,
                ch.name(p, self.goal),
                ch.pair.as_ref().map(|pair| pair.input.clone()),
            );
        }
        match (self.method, self.goal) {
            (Direct, Replay | Different) => {
                push(Clean, "Microphone and game".into(), None);
                push(Music, "Music app".into(), None);
            }
            (Direct, Edit) => {
                push(Voice, "Microphone".into(), None);
                push(
                    Rest,
                    if self.host == Xsplit {
                        "Computer sound"
                    } else {
                        "Game and other apps"
                    }
                    .into(),
                    None,
                );
            }
            (Direct, _) => push(Program, "Microphone and apps".into(), None),
            (One, Replay) => push(Music, "Music app".into(), None),
            (One, Edit) => push(Voice, "Microphone".into(), None),
            _ => {}
        }
        feeds
    }

    pub fn obs_targets(&self, p: &Profile) -> Vec<crate::obs::Assignment> {
        if self.host != Obs {
            return Vec::new();
        }
        let managed = match self.goal {
            Edit => 7,
            Replay | Different => 3,
            _ => 1,
        };
        self.feeds(p)
            .into_iter()
            .filter_map(|feed| {
                Some(crate::obs::Assignment {
                    mix: feed.source,
                    device: feed.device?,
                    tracks: feed.tracks,
                    managed,
                })
            })
            .collect()
    }

    pub fn steps(&self) -> Vec<Step> {
        let mut steps = vec![];
        let direct = self.method == Direct;
        let add=match self.host {
            Obs if cfg!(target_os="linux")=>"In Sources, choose + → Audio Input Capture (PulseAudio). Select the recording device shown above. Add each cable only once.",
            Obs=>"In Sources, choose + → Audio Input Capture → Create new. Name the source after the mix. Choose its recording device above. Repeat for any second cable.",
            Streamlabs=>"Choose Sources → + → Audio Input Capture → Add Source. Pick the recording device above. Give each cable its own source.",
            Meld=>"Click + beside Audio Mixer. At the bottom of the track, open the source menu → Input Devices. Choose the recording end above. Add one track per cable.",
            Xsplit=>"Choose Add Source → Audio Device and select the recording end above. Right-click the source and choose Stream Only for playback to avoid sending it back to System Sound.",
            Prism=>"In your scene, choose Sources → + → Audio Input Capture. Select the recording end above and watch its meter in Audio Mixer.",
            Vmix=>"Choose Add Input → Audio Input. Set Audio Device to the recording end above and choose the stereo pair. Repeat for a second cable.",
            Other=>"In the app’s sound or microphone settings, select the recording end above as its microphone. Keep playback on your headphones.",
        };
        if direct {
            let input=match (self.host,self.goal) {
                (Obs,_) if cfg!(target_os="linux")=>"In Sources add your microphone using Audio Input Capture (PulseAudio). Use separate app feeds where available. A single desktop capture cannot separate music.",
                (Obs,_) if cfg!(target_os="macos")=>"Add the mic with Audio Input Capture. On macOS 13 or later, use macOS Audio Capture in OBS 30 or later to capture each desired app separately.",
                (Obs,_)=>"In Sources, add the mic with Audio Input Capture. On a supported Windows build use Application Audio Capture for each app. Select the game and music separately.",
                (Streamlabs,_)=>"Use Sources → + → Audio Input Capture for the mic. Use Application Audio Capture for each app where available. If apps cannot be isolated, use separate cables.",
                (Meld,_)=>"Click + beside Audio Mixer. In the menu below each track select Input Devices for the mic or Application Audio for each individual app.",
                (Xsplit,Edit)=>"In Tools → Settings → Audio, choose your mic and the playback device carrying the game as System Sound. Close unrelated apps that could make sounds.",
                (Xsplit,_)=>"In Tools → Settings → Audio, choose your microphone and System Sound device. Keep private calls and notifications off the captured output.",
                (Prism,_)=>"In Sources, choose + → Audio Input Capture for the mic. Add the desired computer audio once with Audio Output Capture, or use the existing desktop input.",
                (Vmix,_)=>"Choose Add Input → Audio Input. Add the microphone and use Application Audio for each app. Keep music on its own input.",
                (Other,_)=>"Select your microphone in the app. Add game audio only if the app offers computer or app capture. Use a cable to send a complete HYPEWave mix.",
            };
            steps.push(Step::new("Add the sources in the app", input));
        } else {
            steps.push(Step::new(
                if self.host == Obs {
                    "Check each cable or add it once"
                } else {
                    "Add the cable as a microphone"
                },
                if self.host == Obs {
                    format!("If the cable is already in your scene, skip this step. {add}")
                } else {
                    add.to_owned()
                },
            ));
            if self.method == One && self.goal == Replay {
                steps.push(Step::new("Add just the music app",match self.host {
                    Meld=>"Create another Audio Mixer track. Choose Application Audio and the music player. Keep it out of the cable mix.",
                    Obs if cfg!(target_os="macos")=>"Use macOS Audio Capture to capture the music player on supported versions. Otherwise send it on its own cable.",
                    Obs if cfg!(target_os="linux")=>"Use an individually isolated music source. If you only have desktop capture, go back and use two cables.",
                    _=>"Add Application Audio Capture for the music player only. If this source is unavailable, go back and use two cables.",
                }));
            } else if self.method == One && self.goal == Edit {
                steps.push(Step::new("Add your microphone separately",if self.host==Meld {
                    "Add a second Audio Mixer track. Choose Input Devices and select your physical microphone. This bypasses HYPEWave’s mic effects."
                } else {
                    "Add your microphone as a second Audio Input Capture. This bypasses HYPEWave’s mic effects. Choose two cables for a processed mic."
                }));
            }
        }
        steps.push(Step::new("Avoid double audio",match self.host {
            Meld=>"Check System Audio, display capture and linked tracks in every scene. Mute copies of the same sound. Leave CUE off if you already hear the mix.",
            Xsplit if direct=>"Check that no added Audio Device duplicates your microphone. Listen for a doubled voice in a test file.",
            Xsplit=>"Mute duplicate Microphone and System Sound captures. Keep the cable audible in the scene and check the recording meter.",
            Vmix=>"Turn off duplicate System Audio or camera microphones. Include each sound once on the intended bus.",
            Other=>"Avoid capturing your mic twice. Turn off playback monitoring for this input if you hear an echo.",
            _=>"Check the mixer for a second mic, desktop audio or game capture playing the same sound. Mute only the copies. Keep monitoring off if you already hear HYPEWave.",
        }));
        match self.host {
            Obs|Streamlabs=>self.numbered_steps(&mut steps),
            Meld=>match self.goal {
                Replay=>steps.push(Step::new("Exclude only the music from Twitch replays","In Audio Mixer, click EDIT on the music track. Turn on Exclude from VOD Track. Check for VOD-EXCL on music only. Keep voice and game included.")),
                Edit=>steps.push(Step::new("Enable separate recording tracks","Stop recording first. Go to Settings → General → Recording and enable two custom tracks. In Audio Mixer → EDIT assign only the mic to one and other sounds to the second. The master mix stays in the file.")),
                _=>steps.push(Step::new("Use the master mix","In Settings → General → Recording, check your destination folder. Keep the desired tracks audible in Audio Mixer across scene changes.")),
            },
            Xsplit=>steps.push(Step::new("Check the local recording",if self.goal==Edit {
                "Open Record and choose the gear for Active Scene. Enable Create multitrack recording of microphone and system audio. Check the mic and system tracks in your editor."
            }else{"Under Record, check the gear beside Active Scene and select the scene to record a short test. Play the file back to confirm the audio."})),
            Prism=>steps.push(Step::new("Make a private test","Use Start Recording in Controls and stop after ten seconds. You can use this separately from streaming. Check the saved video before you go live.")),
            Vmix if self.goal==Different=>steps.push(Step::new("Keep live and recording separate",if direct {
                "Enable A in Settings → Audio Outputs. Send voice and game to M and A, music only to M. Choose Master for Channels in Streaming Quality Settings and A for Audio in Recording Setup."
            } else {
                "In Settings → Audio Outputs set A to Enabled. Route live to M only and the recording input to A only. Choose Master for Channels in Streaming Quality Settings and A for Audio in Recording Setup."
            })),
            Vmix=>steps.push(Step::new("Choose the Master mix","Send the input to M in the Audio Mixer. For a stream choose Master in Streaming Quality Settings. For a file choose Master next to Audio in Recording Setup.")),
            Other=>steps.push(Step::new("Check the input level","Speak and play a game sound. The selected microphone meter should respond. Make a short local test before sharing anything.")),
        }
        steps
    }

    fn numbered_steps(&self, steps: &mut Vec<Step>) {
        let obs = self.host == Obs;
        if self.goal == Replay {
            steps.push(Step::new("Choose the Twitch replay track",if obs {
                "Select Twitch in Settings → Stream. Open Output and enable Twitch VOD Track. In Simple mode enable Custom Encoder Settings first. Set live to 1 and VOD to 2."
            }else{
                "Select Twitch as a destination. Go to Settings → Output. In Simple mode enable Advanced encoder settings. Turn on Twitch VOD and choose track 2. Keep live on 1."
            }));
        }
        if self.goal != Live {
            let tracks=match self.goal {
                Edit=>"Enable recording tracks 1, 2 and 3. Track 1 is the full mix. Use 2 and 3 for editing.",
                Replay=>"For a local test enable recording tracks 1 and 2. This lets you listen to both mixes before streaming.",
                Different=>"Set Streaming to track 1. In Recording select only track 2 for the saved file.",
                Both=>"Choose track 1 for both Streaming and Recording.",
                _=>"Enable recording track 1.",
            };
            steps.push(Step::new(
                "Choose what the file saves",
                format!("In Settings → Output choose Advanced, then Recording. Use MKV. {tracks}"),
            ));
        }
        let menu = if obs {
            "Audio Mixer → gear → Advanced Audio Properties"
        } else {
            "the gear above Mixer → Advanced Audio Options → Stream Track"
        };
        let detail = if self.goal.split() {
            "Match the numbers above. Turn off unneeded boxes in those columns so the two feeds never play twice."
        } else {
            "Make sure each required source is on track 1. Use track 1 for the main output."
        };
        steps.push(Step::new(
            "Match the track boxes",
            format!("Open {menu}. {detail}"),
        ));
    }

    pub fn test_notes(&self) -> &'static str {
        match (self.host,self.goal) {
            (Meld,Replay)=>"Enable the VOD track for a local test in Settings → General → Recording. Compare the Master and VOD tracks. Music belongs on Master only. Check VOD-EXCL before streaming.",
            (_,Replay)=>"Record ten seconds locally. Speak, play a game sound, then music you can broadcast. Listen to tracks 1 and 2 separately. Voice and game belong on both, music only on 1.",
            (Vmix,Different)=>"Check M and A separately. Play the local file and compare it with Master. The file should contain only A.",
            (_,Different)=>"Check that the file contains only the recording mix. Temporarily record both tracks for comparison if needed. Put recording back on 2 before going live.",
            (Xsplit,Edit)=>"Record a short clip and open it in an editor. Solo Microphone and System Sound one at a time. Each should contain only its own sound.",
            (_,Edit)=>"Open a short recording in an editor. Solo the voice and game tracks separately. Mute the full mix when editing so audio does not play twice.",
            (_,Record)=>"Record ten seconds locally. Speak and play a game sound. Stop, then play the file. Check that both are clear and your voice is heard once.",
            _=>"Record a short local test before going live. Check your voice, game and other sounds. Switch scenes and make sure nothing drops out or plays twice.",
        }
    }

    pub fn checklist(&self, p: &Profile) -> String {
        let mut lines = vec![
            format!(
                "HYPEWave · {} · {}",
                self.host.name(),
                self.goal.label().to_lowercase()
            ),
            self.explain_method().to_string(),
        ];
        for feed in self.feeds(p) {
            let device = feed
                .device
                .map(|d| format!(" → {}", d.name))
                .unwrap_or_default();
            lines.push(format!("{}{device} → {}", feed.source, feed.destination));
        }
        for (i, step) in self.steps().into_iter().enumerate() {
            lines.push(format!("{}. {} — {}", i + 1, step.title, step.text));
        }
        lines.push(self.test_notes().to_owned());
        lines.join("\n\n")
    }
}
