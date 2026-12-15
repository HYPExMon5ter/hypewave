# Contributing to HYPEWave

Bug reports, ideas, documentation fixes and code are all welcome.

## Report a bug

Open a [GitHub issue](https://github.com/HYPExMon5ter/hypewave/issues) with your operating system, what you did, what you expected and what happened. **Settings → Help → Save health report** creates a file without device names, application names or recordings. Read it before attaching it.

Do not attach mixer backups. They can contain device names, app names and plugin settings. Report security problems by following [SECURITY.md](SECURITY.md).

## Suggest a feature

Describe what you are trying to do and where you get stuck today. For larger changes, open an issue before writing code so the approach can be agreed first.

## Change the code

1. Follow [Build and test](README.md#build-and-test) to set up your computer.
2. Read the [developer guide](docs/DEVELOPMENT.md) for the signal path and the part of the code you are changing.
3. Keep each pull request to one change. Add a test when you fix a bug or change behavior, and update the guides when people will notice the difference.
4. Run the checks before opening the pull request:

```sh
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml --all-targets
npm run test:gpui
```

Two rules protect the audio:

- Code on the mixer thread or in a device callback must not block, allocate memory, or read and write files.
- Third-party plugins run in a separate helper process, never in the main app.

Say which operating systems you tested. Reports from Windows 10, macOS and Linux desktops are especially useful.

Contributions are accepted under the [MIT license](LICENSE).
