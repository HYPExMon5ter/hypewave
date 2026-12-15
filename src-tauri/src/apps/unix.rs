use super::*;
use capture_system_or_process_audio::{
    discover_query, request, ByteOrder, CaptureManager, CaptureTarget, Channel, DiscoveryQuery,
    DitherMode, Format, Layout, MixerConfig, OnInputFailure, OutputConverterConfig, PartialReason,
    SampleType, Stop,
};
use std::time::Duration;

pub(super) type Target = CaptureTarget;

pub(super) fn sources() -> Result<Vec<Source>, String> {
    let catalog = discover_query(&DiscoveryQuery {
        include_processes: false,
        include_output_devices: false,
        include_input_devices: false,
        ..DiscoveryQuery::default()
    })
    .map_err(|e| format!("Could not list apps playing audio. {e}"))?;
    Ok(catalog
        .applications
        .into_iter()
        .filter_map(|target| {
            let name = target
                .name()
                .or_else(|| target.executable_path())
                .or_else(|| target.app_id())?;
            let mut device = descriptor(target.pid()?, target.process_start_time()?, name)?;
            device.game |= target
                .executable_path()
                .is_some_and(|path| game_folder(path));
            Some(Source { device, target })
        })
        .collect())
}

pub(super) fn run(
    target: Target,
    mut feed: Feed,
    stop: Arc<AtomicBool>,
    ready: Sender<Result<(), String>>,
) -> Result<(), String> {
    // Keep the backend's discovered scope and generation. Requests default to
    // OnRootExit::Stop and never allow rerouting a live application.
    let format = Format::new(
        SampleType::F32,
        ByteOrder::Little,
        RATE,
        2,
        Layout::Known(Arc::from([Channel::FrontLeft, Channel::FrontRight])),
    )
    .map_err(|e| format!("Invalid capture format. {e:?}"))?;
    let req = request(vec![target])
        .with_mixer_config(MixerConfig {
            on_input_failure: OnInputFailure::Fail,
            ..MixerConfig::default()
        })
        .with_output_converter(Some(OutputConverterConfig::new(
            format.clone(),
            DitherMode::None,
        )));
    let mut stream =
        CaptureManager::open(req).map_err(|e| format!("Could not capture app audio. {e}"))?;
    let result = (|| {
        if stream.output_format().map(AsRef::as_ref) != Some(&format) {
            return Err("The app did not provide the requested stereo format.".into());
        }
        if stop.load(Ordering::Acquire) || ready.send(Ok(())).is_err() {
            return Ok(());
        }
        const BLOCK: usize = 240;
        let mut buffer = [0; BLOCK * FRAME_BYTES];
        while !stop.load(Ordering::Acquire) {
            let data = stream
                .read_into(&mut buffer, BLOCK, Duration::from_millis(25))
                .map_err(|e| format!("Could not read app audio. {e:?}"))?;
            match data.reason {
                PartialReason::Eof | PartialReason::Cancelled => return Err(UNAVAILABLE.into()),
                PartialReason::Failure(cause) => {
                    return Err(format!("App audio stopped. {cause:?}"))
                }
                _ => {}
            }
            if data.frames == 0 {
                if data.reason == PartialReason::WouldBlock {
                    std::thread::sleep(Duration::from_millis(1));
                }
                continue;
            }
            if stream.output_format().map(AsRef::as_ref) != Some(&format) {
                return Err("The app audio format changed unexpectedly.".into());
            }
            feed.write(frames(&buffer[..data.frames * FRAME_BYTES]));
        }
        Ok(())
    })();
    stream.stop(Stop::Abort);
    stream.wait_cleanup(Duration::from_millis(300));
    result
}
