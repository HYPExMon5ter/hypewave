#Requires -Version 7.2
<#
Read installed .NET metadata only. No execution, decompilation, audio access or automation.
The output is a checklist of possible paths. A member alone never proves a visible feature.
#>
[CmdletBinding()]
param(
    [string]$InstallDirectory,
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '../artifacts/diagnostics/wavelink-audit')
)
$ErrorActionPreference = 'Stop'
if (-not $InstallDirectory) {
    $package = Get-AppxPackage -Name Elgato.WaveLink | Sort-Object Version -Descending | Select-Object -First 1
    if (-not $package) { throw 'Pass -InstallDirectory for the installed Wave Link Windows package.' }
    $InstallDirectory = $package.InstallLocation
}
$null = New-Item -ItemType Directory -Path $OutputDirectory -Force
function Get-FeatureArea([string]$Type) {
    switch -Regex ($Type) {
        'WaveCast|RemoteMixer|RemoteChannel|Peer' {return 'Wave Cast'}
        'Soundboard|SoundPad|SoundBank|SoundClip|MediaPlayer' {return 'Soundboard'}
        'SampleRecorder|SoundCheck' {return 'Sound Check'}
        'Ducking' {return 'Ducking'}
        'Plugin|AudioEffect|Vst|FxControls|VoiceFocus' {return 'Effects'}
        'Backup|Restore' {return 'Backups'}
        'Obs[A-Z]|Obs\.' {return 'OBS Studio'}
        'Update|Firmware' {return 'Updates'}
        'AudioFlow|AudioGraph' {return 'Audio Flow'}
        'Hardware|Device|InputControl|Microphone|StreamDeck|Headphone|Wave[13X]|Xlr' {return 'Devices'}
        'MixingTable|Mixer|InputChannel|OutputMix|Volume|Fader|Channel|Routing' {return 'Mixer'}
        'Tutorial|Onboarding|FirstLaunch|Setup' {return 'Setup and help'}
        'Preferences|Settings|Privacy|Theme|Language' {return 'Settings'}
        'Tray|Shell|Navigation|MainWindow|TitleBar' {return 'Navigation'}
        default {return 'Other'}
    }
}
$types = [System.Collections.Generic.List[object]]::new()
$artifacts = [System.Collections.Generic.List[object]]::new()
$candidates = foreach ($file in 'Elgato.WaveLink.dll','Elgato.WaveLink.AppLogic.dll','Elgato.BaseClasses.WinUI.dll') {
    $path = Join-Path $InstallDirectory $file
    $artifacts.Add([pscustomobject]@{Assembly=$file;Version=[Diagnostics.FileVersionInfo]::GetVersionInfo($path).FileVersion;SHA256=(Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash})
    $stream = [IO.File]::OpenRead($path)
    try {
        $pe = [System.Reflection.PortableExecutable.PEReader]::new($stream)
        $md = [System.Reflection.Metadata.PEReaderExtensions]::GetMetadataReader($pe)
        foreach ($handle in $md.TypeDefinitions) {
            $type = $md.GetTypeDefinition($handle)
            $ns = $md.GetString($type.Namespace)
            $name = $md.GetString($type.Name)
            $full = "$ns.$name"
            # Ignore interfaces, not classes whose names begin with Input or Item.
            if ($ns -notlike 'Elgato*' -or $name -cmatch '^(<|_|I[A-Z])' -or $full -match 'Marketplace|XamlTypeInfo') {continue}
            $area = Get-FeatureArea $full
            $types.Add([pscustomobject]@{Area=$area;Assembly=$file;Type=$full})
            $members = @{}
            foreach ($m in $type.GetMethods()) {
                $method=$md.GetString($md.GetMethodDefinition($m).Name)
                if ($method -match '^(<|set_|add_|remove_|\.|System\.|Connect$|InitializeComponent$)'){continue}
                if ($method -match 'Command$|Click|Tapped|Pointer|Drag|Drop|KeyDown|KeyUp|Pressed|Released|Flyout|ContextMenu|Changed$|^On[A-Z]|^(Open|Show|Hide|Launch|Copy|Paste|Delete|Remove|Move|Create|Add|Select|Save|Import|Export|Change|Toggle|Reset|Rename|Start|Stop|Enable|Disable|Set|Switch|Edit|Browse|Play|Pause|Restore|Scan|Check|Connect|Disconnect)'){
                    $members[($method -replace '^get_','')] = 'Handler or command'
                } elseif ($method -match '^get_' -and $ns -match '\.ViewModels(\.|$)') {
                    $members[$method.Substring(4)] = 'View state'
                }
            }
            foreach ($f in $type.GetFields()) {
                $field=$md.GetString($md.GetFieldDefinition($f).Name)
                if ($field -match '^[A-Za-z].*(Button|ComboBox|ListView|Flyout|Switch|CheckBox|Menu|Selector|TextBox|NumberBox|Toggle|Slider|Picker|DropDown|Tab|Hyperlink|Grid|Dialog|Expander|Link|Popup|Item|Tooltip)'){
                    $members[$field] = 'Named control'
                }
            }
            foreach ($member in $members.Keys) {
                if ($member -match 'Marketplace'){continue}
                [pscustomobject]@{Area=$area;Assembly=$file;Type=$full;Kind=$members[$member];Member=$member;Evidence='Static metadata only'}
            }
        }
    } finally {
        if ($pe) {$pe.Dispose()}
        $stream.Dispose()
    }
}
$artifacts | Export-Csv -LiteralPath (Join-Path $OutputDirectory 'assemblies.csv') -NoTypeInformation
$types | Sort-Object Area,Type | Export-Csv -LiteralPath (Join-Path $OutputDirectory 'types.csv') -NoTypeInformation
$candidates | Sort-Object Area,Type,Kind,Member | Export-Csv -LiteralPath (Join-Path $OutputDirectory 'control-inventory.csv') -NoTypeInformation
"Types $($types.Count), candidate members $($candidates.Count)"
$candidates | Group-Object Kind | Format-Table Name, Count
$candidates | Group-Object Area | Sort-Object Name | Format-Table Name,Count
