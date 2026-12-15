#Requires -Version 7.2
<#
Match reference fields to the controls built by the isolated GPUI fixture.
A match proves construction of a related control, never behavioral parity.
No application is launched. Regenerate both inputs after changing either UI.
#>
[CmdletBinding()]
param(
    [string]$AuditDirectory = (Join-Path $PSScriptRoot '../artifacts/diagnostics/wavelink-audit'),
    [string]$RenderedControls = (Join-Path $PSScriptRoot '../artifacts/diagnostics/parity-images/rendered-controls.json'),
    [string]$GestureLog
)
$ErrorActionPreference = 'Stop'
$views = Get-Content -LiteralPath $RenderedControls -Raw | ConvertFrom-Json -AsHashtable
$gestures = if ($GestureLog) {Get-Content -LiteralPath $GestureLog}
$reference = Import-Csv -LiteralPath (Join-Path $AuditDirectory 'control-inventory.csv') |
    Where-Object Kind -eq 'Named control'
if (!$views.Count -or !$reference.Count) {throw 'Missing reference or rendered controls.'}

# Most static names are internal flags, layout nodes or constants. Group
# exact fields first, then record a related workflow or an explicit gap.
function Get-ControlMatch([string]$type, [string]$member) {
    switch -Regex ("$type/$member") {
        '^(ElgatoIcons|WaveDeviceDefinitions|WaveDeviceIdDefinitions|ReleaseChannel|PropertyKeys|SystemHotkeyAdvisor|ObsSerializerContext|DtoSerializerContext|AudioEndpointMatchTier|EventDataType|EventId|MatchMethod)/' {return 'Metadata|Constant, identifier or data field'}
        '/(VK_|SM_|PropName_|StableRead|MaxMixingTable|MinMixingTable)|^StaticPages/|^DriverAndPermissionsService/' {return 'Metadata|Constant, identifier or data field'}
        '^MixingTableMixElement/(AddToMixButton(Host|Icon)|CommonStates_|Hide|Show|Is)|/ChannelButton(Default|Normal|PointerOver|States)|/DuckingTable_Title' {return 'Metadata|Presentational state of an existing control'}
        '^DriverAndPermissions|^WizardAudioSample|^SelfMonitoringControl/' {return 'Gap|Microphone access, hardware or setup controls'}
        '^ColorSelectionControl/|^EmojiPickerViewModel/' {return 'Gap|Full color or emoji picker'}
        '^SidebarBanner|^ReleaseBadgeStyle|^HelpSettingsViewModel/' {return 'Gap|Vendor links or announcements'}
        '^SoundboardToastKind/' {return 'Gap|Sound file relinking notifications'}
        '^EditableTextBlock/EditTextBox' {return 'rename|Save'}
        '^MixingTableInputChannelDialog/Close' {return 'channel|Close'}
        '^MixingTableInputChannelDialog/Ducking' {return 'route-options|Ducking'}
        '^MixingTableInputChannelDialog/(ChannelSelector|InputChannelDialog|SegmentedItems)|^MixingTableInputChannelView/ChannelItem' {return 'mixer|Edit channel 0'}
        '^MixingTableOutputMixDialog/Close' {return 'mix|Close'}
        '^MixingTableOutputMixDialog/(OutputMixDialog|PageSelector|SegmentedItems)|^MixingTableOutputMixView/EditIconButton' {return 'mixer|Edit mix 0'}
        '^NavigationPageMixingTable/MixingTablePage' {return 'mixer|Mixer'}
        '^CopyControl/|^ToggleSwitchPropertyControl/' {return 'Review|Shared control needs a specific host context'}
        '^GeneralSettingsView/Settings_General_AutoStartupToggle$' {return 'settings|Start with Windows'}
        '^GeneralSettingsView/Settings_General_ColorThemeComboBox$' {return 'settings|Graphite'}
        '^GeneralSettingsView/Settings_General_KeepAppMinimizedToggle$' {return 'settings|Start minimized'}
        '^HelpSettingsView/.*HealthReportButton' {return 'settings-help|Save health report'}
        '^AudioEffectsSettingsView/Settings_AudioEffects_AutoScaleToggle' {return 'settings-effects|Auto-scale VST3 windows'}
        '^AudioEffectsSettingsView/Settings_AudioEffects_NotifyToggle' {return 'settings-effects|Notify me about new plugins'}
        '^AudioEffectsSettingsView/OpenVST2DirectoryPickerCommand' {return 'settings-effects|Choose VST2 folder'}
        '^NavigationPageElgatoDevice/ElgatoDevicePage_Tab_InputMonitoring$' {return 'hardware|Input & monitoring'}
        '^NavigationPageElgatoDevice/ElgatoDevicePage_Tab_Effects$' {return 'hardware|Effects'}
        '^NavigationPageElgatoDevice/(ElgatoDevicePage_Tab_Settings|GeneralSectionControl_SettingsTab)$' {return 'Gesture|hardware settings tab'}
        '^NavigationPageElgatoDevice/ElgatoDevicePage_TabViewHeader$|^ElgatoDevice.*/.*Property$' {return 'Metadata|Device tab header or property'}
        '^ElgatoDeviceAudioEffects/AddAudioEffectButton' {return 'hardware-effects|Manage effects'}
        '^ElgatoDeviceAudioEffects/CompressorItem$' {return 'effects|Compressor'}
        '^ExportToStreamDeckViewModel/OpenGetPluginLinkCommand$' {return 'settings-deck|Save Stream Deck plugin'}
        '^SoundboardStreamDeckAnnouncementDialog/StreamDeckButton$' {return 'settings-deck|Export Stream Deck profile'}
        '^WaveCastSettingsView/BufferSlider$' {return 'network-receive|Fast'}
        '^WaveCastChannelPickerFlyout/AddEmptyChannelButton$' {return 'network-receive|New channel'}
        '^WaveCastConnectedPeerRowView/DisconnectButton$' {return 'network-active|Disconnect receiver'}
        '^WaveCastOutputItem/DeleteWaveCastOutputButton$' {return 'network-active|Disconnect sender'}
        '^MixingTableOutputMixView/WaveCastOutputButton$' {return 'settings-network|Send a mix'}
        '^WaveCast(AppVariant|ConnectionStatus|MessageId|Engine)/|^WaveCastConnectedPeerRowView/|^MixingTableOutputMixView/.*WaveCast.*(Normal|Over|States|Button)$' {return 'Metadata|Network identifier or visual state'}
        '^InputGroupType/|^InputChannelIcon/|^ItemCarousel/ItemCarousel_ItemsRepeater' {return 'Metadata|Icon or item layout'}
        '^ItemCarousel/' {return 'Review|Verify the parent carousel before mapping navigation'}
        'WaveCast|^RemoteMainOutput' {return 'Gap|Wave Cast protocol, remote control, licensing or discovery'}
        'StreamDeck' {return 'Gap|Vendor download and exploration links'}
        'Firmware|DriverUpdate|DriverMissing|GeneralSettingsView/|SoftwareUpdate|ReleaseChannelBadge|UpdateViewModel|PendingUpdate|Notification(Bell|Feed|Center)' {return 'Gap|Application preferences, updates or notifications'}
        'WizardPage(Auto)?Gain|XLRPro|ElgatoDevice|WindowsAudioEnhancement|PreferredInputOutputDevice|LightingSegmented' {return 'Gap|Hardware and system audio controls'}
        'ChannelBoost|FourBandEqualizer|ExpanderItem|VST2|AudioEffects_AutoScale|AudioEffects_Notify' {return 'Gap|Effect or plugin preference'}
        'Artwork|ShowUploadButton|SearchTextBox|PromoContent|AskCommunity|HealthReport' {return 'Gap|No equivalent control'}
        'Property$|Grid$|_Normal$|_PointerOver$|^ControlStyle|^Segmented|^ActionItems/|^Dialog|^ContentDialog|^Blocklist' {return 'Metadata|Layout, property or visual state'}
        '/MainNavigationView_TogglePaneButton' {return 'mixer|Toggle sidebar'}
        '/ListeningToMixSelectorControl|^ListeningToMixSelector/Mix' {return 'listen|Listen to Personal Mix'}
        '^ListeningToMixSelector/None' {return 'listen|Stop monitoring'}
        '/OpenCompactMixesButton' {return 'mixer|Compact view'}
        '^HorizontalCompact.*/MasterMute' {return 'compact-horizontal|Mute Master(0)'}
        '^HorizontalCompact' {return 'compact-horizontal|Vertical list'}
        '^CompactMixesPage' {return 'compact|Horizontal strips'}
        '/MixingTable_AddMixButton' {return 'mixer|Create mix'}
        '/MixingTable_AddInputChannelButton|^AddInputChannelButton/.*EmptyChannel' {return 'mixer|Create channel'}
        '^AddInputChannelButton/' {return 'mixer|Add source'}
        '^ChannelItemControl/EffectsButton' {return 'mixer|Effects 0'}
        '^ChannelItemControl/MuteButton' {return 'mixer|Mute Channel(0)'}
        '^ChannelItemControl/LevelSlider|^HorizontalLevelSlider/' {return 'mixer|Fader Level(Channel(0))'}
        '^VerticalLevelSlider/' {return 'compact-horizontal|Fader Level(Master(0))'}
        '^ChannelItemControl/ChannelButton$' {return 'mixer|Edit channel 0'}
        '/(DeleteRoutingButton|MixElementDeleteButton)$' {return 'mixer|Disconnect 1-0'}
        '/(AddToMixButton|QuickAddToMixButton|QuickAddToMixComboBox)$' {return 'mixer|Connect 0-0'}
        '/(MixElementContextButton|FxSwitchContextMenuFlyout)' {return 'route-options|Reset volume to 0 dB'}
        'DuckingItem$|/duckingSelectorItem' {return 'route-options|Ducking'}
        '/DuckingTable_KeyInputSwitch' {return 'ducking|trigger-0'}
        '^DuckingTable/SelectAll' {return 'ducking|Select all'}
        '/Settings_Ducking_Sensitivity' {return 'settings-ducking|duck-setting-0-0'}
        '/Settings_Ducking_Amount' {return 'settings-ducking|duck-setting-1-0'}
        '/Settings_Ducking_Speed' {return 'settings-ducking|duck-setting-2-0'}
        'MixingTableInputChannelDialog/appsSelector' {return 'source|Source app:2'}
        'MixingTableInputChannelDialog/audioEffectSelector' {return 'channel|Audio effects'}
        'MixingTableInputChannelDialog/Remove' {return 'channel|Remove channel'}
        'MixingTableInputChannelDialog/.*Icon|ChannelItemControl/EditIcon' {return 'channel|Icon mic'}
        'MixingTableOutputMixDialog/Remove' {return 'mix|Remove mix'}
        'MixingTableOutputMixDialog/.*Icon' {return 'mix|Icon stream'}
        'MixingTableOutputMixDialog/MuteChannel' {return 'mixer|Mute Send(1, 0)'}
        'MixingTableOutputMixDialog/AddOutput|OutputDeviceItem/Delete' {return 'mix|Output headphones'}
        '/MuteOutputDeviceButton' {return 'mix|Mute output Headphones*'}
        'PriorityDialog|ManagePriority' {return 'smart-switch|Add * to Smart Switch'}
        '^MainOutputDeviceView/' {return 'monitor|Select output headphones'}
        'NavigationPageAudioFlow/Clear' {return 'flow-trace|Clear selection'}
        'NavigationPageAudioFlow/Issues' {return 'flow|Issues *'}
        'NavigationPageAudioFlow/.*ItemsControl' {return 'flow|Trace *'}
        'AudioEffectsList/AddAudio' {return 'effects|Add effect'}
        'AudioEffectsList/AudioEffectListView$' {return 'effects|Effect options 0'}
        'AudioEffectControl/Copy' {return 'effect-options|Copy'}
        'AudioEffectControl/Paste' {return 'Gesture|paste effect with unique name'}
        'AudioEffectControl/Remove' {return 'effect-options|Remove'}
        'AudioEffectControl/Rename' {return 'effect-options|Rename effect'}
        'AudioEffectControl/Editable' {return 'effects|Plugin editor 0'}
        'AudioEffectControl/EffectToggle' {return 'effects|Enable effect 0'}
        '/CompressorItem' {return 'effects|Compressor'}
        'BlockedPluginItemControl/' {return 'settings-effects|Blocked'}
        'PluginScan|/ManagePluginsTabHeader' {return 'settings-effects|Check for plugins'}
        'Soundboard/OutputChannelFlyout' {return 'board|Choose soundboard output'}
        'Soundboard/IntroChannelFlyout' {return 'board|Edit channel routing'}
        'ObsSettingsView/BackupFilter' {return 'settings-obs|Automatic'}
        'HelpSettings.*ViewLogs' {return 'settings-help|View session log'}
        'HelpSettings.*ViewLicenses' {return 'settings-help|Third-party notices'}
        'HelpSettings.*ResourcesButton' {return 'settings-help|Open guides'}
        'WizardHostPage|OnboardingButton|/MixesOnboardingButton' {return 'settings-help|Walk through setup'}
        default {return 'Review|No direct match assigned'}
    }
}

# Each entry is a GPUI input assertion on a simulated workspace. Avoid
# inferring behavior from a matching label, particularly for device writes.
$actions = @{
    'Settings_General_AutoStartupToggle' = 'simulate launch on login'
    'Settings_General_ColorThemeComboBox' = 'switch to graphite'
    'Settings_General_KeepAppMinimizedToggle' = 'enable start minimized'
    'Settings_AudioEffects_AutoScaleToggle' = 'request fixed VST3 scale'
    'Settings_AudioEffects_NotifyToggle' = 'enable plugin scan notices'
    'ElgatoDevicePage_Tab_Effects' = 'hardware effects tab'
    'ElgatoDevicePage_Tab_InputMonitoring' = 'return to hardware levels'
    'ElgatoDevicePage_Tab_Settings' = 'hardware settings tab'
    'GeneralSectionControl_SettingsTab' = 'hardware settings tab'
    'DisconnectButton' = 'disconnect network receiver'
    'DeleteWaveCastOutputButton' = 'disconnect network sender'
    'MainOutputDeviceSelectionButton' = 'open monitor menu'
    'MixingTable_AddInputChannelButton' = 'add channel while mixing'
    'EffectsButton' = 'open effect chain'
    'DeleteRoutingButton' = 'disconnect route'
    'CopyAudioEffectButton' = 'copy effect'
    'AddToMixButton' = 'connect microphone to personal mix'
}
$report = foreach ($item in $reference) {
    $type = ($item.Type -split '\.')[-1]
    $view,$label = (Get-ControlMatch $type $item.Member) -split '\|',2
    $status = $view
    if ($view -in 'Gap','Metadata','Review','Gesture') {
        if ($view -eq 'Gesture') {
            if (!$GestureLog) { $status = 'Gesture not checked' }
            elseif ($gestures -contains "Passed $label") { $status = 'Related gesture passed' }
            else { $status = 'Missing from fixture' }
        }
        $view = ''
    } else {
        $hit = $views[$view] | Where-Object {$_ -like $label} | Select-Object -First 1
        if ($hit) {
            $label = $hit
            $status = 'Related rendered control'
        } else {
            $status = 'Missing from fixture'
        }
    }
    $action = if ($status -eq 'Related gesture passed') { $label }
        elseif ($status -eq 'Related rendered control') { $actions[$item.Member] }
    $passed = if ($action -and $gestures -contains "Passed $action") { $action }
    [pscustomobject]@{
        Area=$item.Area;Type=$item.Type;Member=$item.Member
        Status=$status;FixtureView=$view;ControlOrReason=$label;PassedRelatedGesture=$passed
    }
}
$report | Export-Csv -LiteralPath (Join-Path $AuditDirectory 'control-review.csv') -NoTypeInformation
$report | Group-Object Status | Sort-Object Name | Format-Table Name,Count
if ($report.Status -contains 'Missing from fixture') { throw 'A mapped GPUI control did not render. See control-review.csv.' }
