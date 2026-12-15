fn main() {
    #[cfg(feature = "webview")]
    tauri_build::build();
    #[cfg(all(feature = "desktop", not(feature = "webview")))]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("hypewave.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
