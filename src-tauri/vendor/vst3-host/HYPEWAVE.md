# HYPEWave host changes

This directory contains the library source, normalized Cargo manifest, README and MIT license of [vst3-host 0.12.0](https://crates.io/crates/vst3-host/0.12.0). The upstream [source revision](https://github.com/HelgeSverre/rust-vst3-host/tree/1f47ed1dcbaf38556b4d57719b99b0cf39704ec2) is recorded in the published crate. HYPEWave uses a path dependency so an offline build uses the same editor lifecycle as the tested desktop binary.

* The optional `defer-editor-probe` feature in `Cargo.toml` and `src/internal/plugin_impl.rs` avoids constructing and releasing a disposable VST3 view at load. A controller indicates a possible editor. The actual open determines availability. The parameter fallback handles effects without a view.
* The installed ElgatoCompressor module needs the upstream initialization order. Otherwise its first view resets the loaded threshold. HYPEWave keeps the early initialization for this module and drains startup events before applying overrides.
* `src/window.rs` exposes a Windows auto-scale switch. Its default is the upstream monitor behavior. Fixed mode requests 100% and consumes later DPI events without changing plugin content scale.
* `PluginImpl::load_configured` in `src/internal/plugin_impl.rs` replaces `load` and `load_class`. `src/host.rs` passes it the host's sample rate and block size, so a plugin is set up once at load instead of again when processing starts.
* `src/internal/denormal.rs` and `src/lib.rs` export `DenormalGuard`. HYPEWave holds it on every thread that renders audio.

Before updating, compare these files with the new published crate, retain the upstream license and check Cargo.lock. Run the generated gain and missing-editor probes, then the installed chain and repeated EQ probes in [the test guide](../../../docs/PARITY.md#repeatable-checks). The generated fixture rejects a second view request during a single open. The stress fixture alternates fixed and automatic scale on a live processor.
