//! A bounded local log of audio events. No samples, credentials, paths to
//! backups, plugin snapshots or agent requests are attached.
use super::*;
use std::{collections::VecDeque, fmt::Write};

pub struct Log {
    started: Instant,
    previous: Vec<String>,
    counters: (u64, u64, u64),
    events: VecDeque<String>,
}
impl Default for Log {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            previous: Vec::new(),
            counters: (0, 0, 0),
            events: VecDeque::new(),
        }
    }
}
impl Log {
    fn push(&mut self, message: &str) {
        if self.events.len() == 100 {
            self.events.pop_front();
        }
        let t = self.started.elapsed().as_secs();
        self.events.push_back(format!(
            "{:02}:{:02}:{:02}   {}",
            t / 3600,
            (t / 60) % 60,
            t % 60,
            message
        ));
    }
    pub fn poll(&mut self, status: &hypewave::engine::Status) {
        let counters = (status.dropped, status.underruns, status.glitches);
        if self.counters != counters {
            self.counters = counters;
            self.push(&format!(
                "{} dropped frames, {} underruns, {} device glitches",
                counters.0, counters.1, counters.2
            ));
        }
        let faults = || {
            status
                .fault
                .iter()
                .chain(status.plugin_faults.iter().flatten())
                .chain(status.device_faults.iter())
                .chain(status.app_faults.iter())
        };
        if self.previous.iter().eq(faults()) {
            return;
        }
        if faults().next().is_none() {
            self.push("Audio warnings cleared.")
        }
        for warning in faults() {
            if !self.previous.contains(warning) {
                self.push(warning)
            }
        }
        self.previous.clear();
        self.previous.extend(faults().take(100).cloned());
    }
    fn report(&self) -> String {
        let mut output = format!(
            "HYPEWave {} · {} {}\n48 kHz stereo · 240 frames per block\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        for line in &self.events {
            let _ = writeln!(output, "{line}");
        }
        output
    }
}
impl Mixer {
    pub fn session_log(&self, cx: &Cx) -> Div {
        let mut list=col().gap(px(8.)).child(note("The last 100 audio events are kept in memory until you quit. Time is measured from launch. Review device and plugin names before sharing."))
            .child(row().gap(px(6.)).child(action(cx,"Save log","save",false,|v,_,cx|{
                if v.s.simulated{return}
                let text=v.log.report();
                v.work("Saving log…",cx,move|_|{
                    let Some(path)=rfd::FileDialog::new().set_file_name("HYPEWave-session.txt").save_file() else{return Ok(false)};
                    std::fs::write(path,text).map_err(storage::error)?;Ok(true)
                },|v,ok,_|if ok {v.info="Session log saved.".into()})
            })).child(action(cx,"Clear log","",false,|v,_,_|v.log.events.clear())));
        if self.log.events.is_empty() {
            list = list.child(note("No audio warnings this session."));
        }
        list.children(
            self.log
                .events
                .iter()
                .rev()
                .map(|line| card().child(note(line.clone()))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn warnings_are_deduplicated_and_history_is_bounded() {
        let mut log = Log::default();
        let mut status = hypewave::engine::Status {
            plugin_faults: vec![Some("EQ failed".into())],
            ..Default::default()
        };
        log.poll(&status);
        log.poll(&status);
        assert_eq!(log.events.len(), 1);
        status.plugin_faults.clear();
        log.poll(&status);
        assert_eq!(log.events.len(), 2);
        for n in 1..220 {
            status.underruns = n;
            log.poll(&status);
        }
        assert_eq!(log.events.len(), 100);
        assert!(log.report().contains("219 underruns"));
    }
}
