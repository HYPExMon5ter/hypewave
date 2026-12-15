#Requires -Version 7.2
# Render the checked-in guides and screenshots. No HTTP requests or external assets.
[CmdletBinding()]
param(
    [string]$Output = (Join-Path $PSScriptRoot '../artifacts/HYPEWave-Guide.html'),
    [ValidateSet('../','source/')][string]$SourcePrefix = '../'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$pages = [ordered]@{
    'README.md' = @('start','Getting started')
    'docs/STREAMING.md' = @('streaming','Stream & record')
    'docs/UPDATES.md' = @('updates','Desktop updates')
    'docs/PARITY.md' = @('parity','Wave Link feature audit')
    'docs/HARDWARE.md' = @('hardware','Microphone controls')
    'docs/FORMATS.md' = @('formats','VST2 & Audio Units')
    'docs/STREAM-DECK.md' = @('deck','Stream Deck')
    'docs/PEERS.md' = @('network','Network audio')
    'docs/RELIABILITY.md' = @('reliability','Checks & test plan')
    'docs/automation.md' = @('control','Agent control')
    'docs/COMPARISON.md' = @('comparison','Compare & measure')
    'docs/analytics.md' = @('privacy','Usage & privacy')
    'docs/DEVELOPMENT.md' = @('engineering','Engineering')
}
function Get-GuideImage([string]$RelativePath, [string]$Mime) {
    $bytes = [IO.File]::ReadAllBytes((Join-Path $root $RelativePath))
    'data:' + $Mime + ';base64,' + [Convert]::ToBase64String($bytes)
}
$icon = Get-GuideImage 'assets/hypewave.svg' 'image/svg+xml'
$mixer = Get-GuideImage 'docs/mixer.png' 'image/png'
$nav = foreach ($page in $pages.Values) {
    '<a href="#' + $page[0] + '">' + [Net.WebUtility]::HtmlEncode($page[1]) + '</a>'
}
$sections = foreach ($entry in $pages.GetEnumerator()) {
    $dir = if ($entry.Key.StartsWith('docs/')) { 'docs/' } else { '' }
    $html = (ConvertFrom-Markdown -Path (Join-Path $root $entry.Key)).Html
    $html = $html.Replace('<img src="assets/hypewave.svg" width="56" height="56" alt="">', '')
    $html = $html.Replace('src="docs/mixer.png"', 'src="' + $mixer + '"')
    if ($entry.Key -in 'docs/PARITY.md','docs/HARDWARE.md','docs/PEERS.md','docs/STREAM-DECK.md','docs/UPDATES.md','docs/STREAMING.md') {
        foreach ($image in 'effects.png','eq-controls.png','pad-editor.png','flow.png','hardware.png','settings-deck.png','network-receive.png','settings-updates.png','stream-apps.png','stream-audio.png','stream-music.png','stream-obs-add.png','stream-meld.png') {
            if ($html.Contains('src="' + $image + '"')) { $html = $html.Replace('src="' + $image + '"','src="' + (Get-GuideImage "docs/$image" 'image/png') + '"') }
        }
    }
    $html = [regex]::Replace($html,'href="(?!https://|#)([^"]+)"',{
        param($match)
        $parts = $match.Groups[1].Value -split '#', 2
        $relative = ($dir + $parts[0]).Replace('docs/../','')
        if ($pages.Contains($relative)) {
            $id = if ($parts.Count -eq 2) { $parts[1] } else { $pages[$relative][0] }
            return 'href="#' + $id + '"'
        }
        return 'href="' + $SourcePrefix + $relative + '"'
    })
    $html = $html.Replace('<table>', '<div class="table"><table>').Replace('</table>', '</table></div>')
    '<section id="' + $entry.Value[0] + '">' + $html + '<p class="back"><a href="#top">Back to contents ↑</a></p></section>'
}
$style = @'
:root{color-scheme:dark;--base:#161420;--panel:#242131;--ink:#f5f2ff;--soft:#c2bccf;--line:#39354a;--accent:#c1a5ff;--dim:#201d2b;--code:#e5d9ff}
*{box-sizing:border-box}html{scroll-padding-top:24px}body{margin:0;color:var(--ink);background:var(--base);font:16px/1.66 system-ui,sans-serif}
.wrap{margin:auto;max-width:1220px;padding:48px 32px;display:grid;grid-template-columns:212px minmax(0,1fr);gap:clamp(24px,5vw,72px)}
aside{align-self:start;position:sticky;top:28px;max-height:calc(100vh - 56px);overflow:auto}header{display:flex;align-items:center;gap:12px;font-size:20px;font-weight:750;letter-spacing:-.04em}
header img{width:38px;height:38px}nav{display:grid;gap:4px;margin:26px 0}nav a{padding:9px 12px;color:var(--soft);text-decoration:none;border-radius:9px;font-size:14px;font-weight:600}
nav a:hover,nav a:focus-visible{background:var(--panel);color:var(--accent)}.meta,.back{font-size:13px;color:var(--soft)}
a{color:var(--accent);text-underline-offset:.16em}a:focus-visible{outline:2px solid var(--accent);outline-offset:3px}
main{min-width:0}section{padding:0 0 36px}section+section{padding-top:54px;border-top:1px solid var(--line)}
h1,h2,h3{line-height:1.2;text-wrap:balance}h1{font-size:clamp(32px,4vw,46px);margin:0 0 20px;letter-spacing:-.045em}h2{margin:44px 0 16px;font-size:27px;letter-spacing:-.03em}
h3{margin:30px 0 12px;font-size:19px}p,li{color:var(--soft);overflow-wrap:anywhere}p{margin:12px 0}strong{color:var(--ink)}li{padding-left:5px;margin:9px 0}li::marker{color:var(--accent);font-weight:650}
h1+p{font-size:18px}main img{display:block;margin:24px 0 6px;max-width:100%;border-radius:14px;border:1px solid var(--line)}img+em,em{font-size:14px}
blockquote{margin:18px 0;border-left:3px solid var(--accent);padding:4px 20px;border-radius:0 10px 10px 0;background:var(--dim)}
code{background:var(--panel);color:var(--code);border-radius:5px;padding:.1em .3em;font-size:.88em}pre{white-space:pre;overflow:auto;padding:16px 20px;border-radius:12px;background:var(--panel);line-height:1.55}pre code{padding:0}
.table{overflow-x:auto;border:1px solid var(--line);border-radius:12px;margin:18px 0}table{width:100%;border-collapse:collapse;font-size:14px;text-align:left;line-height:1.55}
th,td{padding:12px 14px;vertical-align:top;min-width:106px}th{color:var(--ink);background:var(--panel)}td{color:var(--soft);border-top:1px solid var(--line)}tbody tr:nth-child(even){background:var(--dim)}td:first-child{color:var(--ink);font-weight:600}
@media(max-width:800px){.wrap{display:block;padding:22px 18px}aside{position:static;max-height:none;margin-bottom:32px}nav{display:flex;flex-wrap:wrap;gap:6px;margin:16px 0}nav a{background:var(--panel);padding:6px 10px}.meta{display:none}body{font-size:15px}}
@media(prefers-color-scheme:light),print{:root{color-scheme:light;--base:#fff;--panel:#f1eef8;--ink:#201c2b;--soft:#464054;--line:#ddd7eb;--accent:#6239a3;--dim:#f8f7fc;--code:#482580}}
@media print{aside,.back{display:none}.wrap{display:block;padding:0}section+section{break-before:page}pre{white-space:pre-wrap;overflow-wrap:anywhere}tr,pre{break-inside:avoid}td,th{min-width:0;padding:6px}table{font-size:10px}.table{overflow:visible}body{font-size:11pt}}
'@
$document = @"
<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer"><title>HYPEWave · User and developer guide</title><style>$style</style></head>
<body id="top"><div class="wrap"><aside>
<header><img alt="" src="$icon">HYPEWave</header>
<nav aria-label="Contents">$($nav -join '')</nav>
<p class="meta">User and developer guide<br>Version 0.1.0 · Offline edition</p>
</aside><main>$($sections -join '')</main></div></body></html>
"@
# Joining Markdown files puts every heading in a single document.
$anchors = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($item in [regex]::Matches($document,'\sid="([^"]+)"')) {
    $id = $item.Groups[1].Value
    if (-not $anchors.Add($id)) { throw "Duplicate link target #$id in offline guide" }
}
foreach ($item in [regex]::Matches($document,'\shref="#([^"]+)"')) {
    $id = $item.Groups[1].Value
    if (-not $anchors.Contains($id)) { throw "Missing link target #$id in offline guide" }
}
$destination = [IO.Path]::GetFullPath($Output)
$null = [IO.Directory]::CreateDirectory((Split-Path $destination))
[IO.File]::WriteAllText($destination, $document, [Text.UTF8Encoding]::new($false))
Write-Output $destination
