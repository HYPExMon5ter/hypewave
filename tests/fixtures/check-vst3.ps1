# Windows smoke check. Build the pinned VST3 SDK's gain example with an
# unmistakable 0.5 gain and a deterministic child exit on a sentinel sample.
# All files, including the fake user plugin directory, stay under target.
# -Editor opens a self-closing test view and a deliberately crashing fixture.
# -InstalledEditors also opens the five named local effects when installed.
# -EqParameters uses parameter controls for EQ and native views for the other four.
# -EqStress opens and reopens the same EQ instance. No output device is opened.
param(
    [switch]$Editor, [switch]$ElgatoCompressor, [switch]$InstalledEditors, [switch]$EqStress,
    [Alias("DefaultEditors")][switch]$EqParameters, [ValidateSet('console', 'windows', 'both')][string]$Subsystem = 'both'
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'This fixture uses the Windows VST3 directory layout.' }
if ($EqParameters -and ($InstalledEditors -or $EqStress)) { throw 'Run the EQ parameter and native editor checks separately.' }
$manifest = Join-Path $PSScriptRoot '../../src-tauri/Cargo.toml'
$messages = cargo build --manifest-path $manifest --no-default-features --lib --locked --message-format=json |
    ForEach-Object { ConvertFrom-Json $_ }
if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
$products = $messages | Where-Object { $_.reason -eq 'compiler-artifact' }
$searchPaths = @($messages | Where-Object { $_.reason -eq 'build-script-executed' } |
    ForEach-Object { $_.linked_paths } | Sort-Object -Unique | ForEach-Object { "-L$_" })
function Get-MixerFixtureLibrary($name) {
    $file = @($products | Where-Object { $_.target.name -eq $name } |
        ForEach-Object { $_.filenames } | Where-Object { $_ -like '*.rlib' })
    if ($file.Count -ne 1) { throw "Cannot find $name" }
    $file[0]
}
$bindings = Get-MixerFixtureLibrary 'vst3'
$engine = Get-MixerFixtureLibrary 'hypewave'
$json = Get-MixerFixtureLibrary 'serde_json'
$windows = Get-MixerFixtureLibrary 'windows'
$sdk = ($products | Where-Object { $_.target.name -eq 'vst3' }).manifest_path
$source = Get-Content -Raw -LiteralPath (Join-Path (Split-Path $sdk) 'examples/gain.rs')
$source = $source.Replace('1.0f64.to_bits()', '0.5f64.to_bits()').Replace('Cell::new(1.0)', 'Cell::new(0.5)')
$faults = @'
if input_l[i] == 0.875 { std::process::exit(23); }
if input_l[i] == 0.625 { std::thread::sleep(std::time::Duration::from_secs(6)); }
if input_l[i] == -0.875 { output_l[i] = f32::NAN; continue; }
output_l[i] = gain
'@
if (-not $source.Contains('output_l[i] = gain')) { throw 'SDK processing loop changed' }
$source = $source.Replace('output_l[i] = gain', $faults)
# Give only the processor a component-state reader. The SDK example normally
# ignores every preset, which could produce a false positive on restore.
$stateReader = @'
unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        let Some(state) = ComRef::from_raw(state) else { return kInvalidArgument; };
        let mut bytes = [0u8; 8];
        let mut count = 0;
        let result = state.read(bytes.as_mut_ptr().cast(), 8, &mut count);
        if result != kResultOk || count != 8 { return kResultFalse; }
        self.gain.store(u64::from_le_bytes(bytes), Ordering::Relaxed);
        kResultOk
    }
'@
$stateMethod = [regex]'unsafe fn setState\(&self, _state: \*mut IBStream\) -> tresult \{\s*kResultOk\s*\}'
if (-not $stateMethod.IsMatch($source)) { throw 'The gain fixture state reader has changed' }
$source = $stateMethod.Replace($source, $stateReader, 1)
# Cargo may place each crate in its own build directory. Use the paths
# reported by this build, including all transitive Rust dependencies.
$root = Join-Path (Split-Path $engine) 'vst3-smoke'
$folder = Join-Path $root 'Programs/Common/VST3'
New-Item -ItemType Directory -Path $folder -Force | Out-Null
$effect = Join-Path $folder 'HalfGain.vst3'
$fixture = Join-Path $root 'gain.rs'
Set-Content -LiteralPath $fixture -Value $source -Encoding utf8
$argsFile = Join-Path $root 'dependency-paths.rsp'
$products | ForEach-Object { $_.filenames } | Where-Object { $_ -match '\.(rlib|dll)$' } |
    ForEach-Object { Split-Path -LiteralPath $_ } | Sort-Object -Unique |
    ForEach-Object { "-Ldependency=$_" } | Set-Content -LiteralPath $argsFile -Encoding utf8NoBOM
rustc --edition=2021 "@$argsFile" --extern "vst3=$bindings" --crate-type cdylib $fixture -o $effect
if ($LASTEXITCODE -ne 0) { throw 'Fixture compilation failed' }
# The optional GUI fixture is the same example plus a view which emits an
# actual beginEdit/performEdit/endEdit gesture and writes its component state.
if ($Editor) {
    $ui = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'vst3_view.rs')
    $editorSource = $source -replace '(?s)unsafe fn setComponentHandler\(.*?unsafe fn createView\(.*?\n    \}', @'
unsafe fn setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        TEST_HANDLER.with(|slot| *slot.borrow_mut() = ComRef::from_raw(handler).map(|h| h.to_com_ptr()));
        // Some plugins emit factory defaults during initialization.
        // The host must drain these before applying an override or preset.
        if !handler.is_null() { TestView::send_gain(1.0); }
        kResultOk
    }
    unsafe fn createView(&self, _name: *const c_char) -> *mut IPlugView {
        // Each fixture worker opens one editor. A hidden eager probe is a regression.
        static REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if REQUESTED.swap(true, Ordering::Relaxed) { return std::ptr::null_mut(); }
        ComWrapper::new(TestView).to_com_ptr::<IPlugView>().unwrap().into_raw()
    }
'@
    $stateWriter = @'
unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let Some(state) = ComRef::from_raw(state) else { return kInvalidArgument; };
        let mut bytes = self.gain.load(Ordering::Relaxed).to_le_bytes();
        let mut count = 0;
        state.write(bytes.as_mut_ptr().cast(), 8, &mut count)
    }
'@
    $writer = [regex]'unsafe fn getState\(&self, _state: \*mut IBStream\) -> tresult \{\s*kResultOk\s*\}'
    if (-not $writer.IsMatch($editorSource) -or !$editorSource.Contains('TEST_HANDLER')) {
        throw 'The gain fixture view or state methods changed'
    }
    $editorSource = $writer.Replace($editorSource, $stateWriter, 1).Replace('use std::{ptr, slice};', 'use std::slice;')
    # Mirror the processor's saved gain into the separate edit controller.
    $controller = $stateReader.Replace('fn setState(', 'fn setComponentState(').Replace('self.gain.store(u64::from_le_bytes(bytes), Ordering::Relaxed);', 'self.gain.set(f64::from_le_bytes(bytes));')
    $editorSource = $editorSource -replace 'unsafe fn setComponentState\(&self, _state: \*mut IBStream\) -> tresult \{\s*kNotImplemented\s*\}', $controller
    $editorFixture = Join-Path $root 'editor_gain.rs'
    Set-Content -LiteralPath $editorFixture -Value "$editorSource`n$ui" -Encoding utf8
    rustc --edition=2021 "@$argsFile" --extern "vst3=$bindings" --crate-type cdylib $editorFixture -o (Join-Path $folder 'EditorGain.vst3')
    if ($LASTEXITCODE -ne 0) { throw 'Editor fixture compilation failed' }
    Copy-Item -LiteralPath (Join-Path $folder 'EditorGain.vst3') -Destination (Join-Path $folder 'CrashGain.vst3') -Force
}
# The packaged Windows executable is a GUI subsystem process, so check
# inherited binary stdin/stdout pipes with and without a console.
foreach ($mode in 'console', 'windows') {
    if ($Subsystem -ne 'both' -and $Subsystem -ne $mode) { continue }
    $probe = Join-Path $root "probe-$mode.exe"
    $assertions = if ($mode -eq 'console') { 'yes' } else { 'no' }
    rustc --edition=2021 -C "debug-assertions=$assertions" "@$argsFile" @searchPaths --extern "hypewave=$engine" --extern "serde_json=$json" --extern "windows=$windows" (Join-Path $PSScriptRoot 'vst3_probe.rs') -o $probe
    if ($LASTEXITCODE -ne 0) { throw 'Probe compilation failed' }
    $report = Join-Path $root "$mode.stdout"
    $errors = Join-Path $root "$mode.stderr"
    $probeArgs = @(('"{0}"' -f $root))
    if ($Editor) { $probeArgs += '--editor' }
    if ($ElgatoCompressor) { $probeArgs += '--elgato-compressor' }
    if ($InstalledEditors) { $probeArgs += '--installed-editors' }
    if ($EqParameters) { $probeArgs += '--default-editors' }
    if ($EqStress) { $probeArgs += '--eq-stress' }
    $result = Start-Process -FilePath $probe -ArgumentList $probeArgs -WindowStyle Hidden -PassThru -Wait -RedirectStandardOutput $report -RedirectStandardError $errors
    Get-Content -LiteralPath $report, $errors
    if ($result.ExitCode -ne 0) { throw "VST3 smoke check failed on $mode" }
    Write-Output "Passed on $mode subsystem"
}
