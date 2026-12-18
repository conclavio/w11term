param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$destination = Join-Path $State 'reviewed capture.pcap'
$repeated = Join-Path $State 'reused settings.pcap'
$olderCapture = Join-Path $State 'older capture.pcapng'
$clockChangeCapture = Join-Path $State 'clock change.pcap'
$partialCapture = Join-Path $State 'incomplete capture.pcapng'
$conversationCapture = Join-Path $State 'IP conversations.pcap'
$slowerCapture = Join-Path $State 'IP conversations spaced out.pcap'
$protocolCapture = Join-Path $State 'IP protocols.pcap'
$manyPortsCapture = Join-Path $State 'Fifteen UDP conversations.pcap'
$manyIpCapture = Join-Path $State 'Fifteen IP conversations.pcap'
$emptyCapture = Join-Path $State 'Empty capture.pcap'
$invalidCapture = Join-Path $State 'not a capture.pcap'
$viewer = Join-Path $State 'Fixture Wireshark.exe'
$startMarker = [IO.File]::ReadAllText((Join-Path $State 'pcap-start-marker'))
$saveLabel = 'Capture and save' + [char]0x2026
$autoReport = 'Save JSON report alongside capture'
$reuseLabel = 'Reuse capture settings'
$verifyReportLabel = 'Verify capture report' + [char]0x2026
$repeatCompareLabel = 'Compare with original capture'
$openCaptureLabel = 'Open capture file' + [char]0x2026
$compareCaptureLabel = 'Compare captures' + [char]0x2026
$chooseViewerLabel = 'Choose Wireshark executable' + [char]0x2026
$edit = [System.Windows.Automation.ControlType]::Edit
$check = [System.Windows.Automation.ControlType]::CheckBox
$value = [System.Windows.Automation.ValuePattern]::Pattern
$toggle = [System.Windows.Automation.TogglePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$bothDirections = [char]0x2194
[IO.File]::WriteAllBytes($olderCapture, [byte[]]@(
    # Little-endian section, two named interfaces, two timed packets and an untimed packet.
    10,13,13,10, 28,0,0,0, 77,60,43,26, 1,0,0,0, 255,255,255,255,255,255,255,255, 28,0,0,0,
    1,0,0,0, 32,0,0,0, 1,0,0,0, 255,0,0,0, 2,0,5,0, 119,105,114,101,100,0,0,0, 32,0,0,0,
    1,0,0,0, 32,0,0,0, 20,1,0,0, 0,0,0,0, 2,0,8,0, 119,105,114,101,108,101,115,115, 32,0,0,0,
    6,0,0,0, 36,0,0,0, 0,0,0,0, 0,0,0,0, 64,66,15,0, 4,0,0,0, 8,0,0,0, 0,0,0,0, 36,0,0,0,
    6,0,0,0, 36,0,0,0, 1,0,0,0, 0,0,0,0, 96,227,22,0, 4,0,0,0, 4,0,0,0, 0,0,0,0, 36,0,0,0,
    3,0,0,0, 20,0,0,0, 4,0,0,0, 0,0,0,0, 20,0,0,0,
    # ISB snapshots for wired and wireless. Wireless reports zero interface drops and five OS drops.
    5,0,0,0, 48,0,0,0, 0,0,0,0, 0,0,0,0, 128,132,30,0,
    4,0,8,0, 12,0,0,0,0,0,0,0, 5,0,8,0, 1,0,0,0,0,0,0,0, 48,0,0,0,
    5,0,0,0, 60,0,0,0, 1,0,0,0, 0,0,0,0, 160,37,38,0,
    4,0,8,0, 100,0,0,0,0,0,0,0, 5,0,8,0, 0,0,0,0,0,0,0,0,
    7,0,8,0, 5,0,0,0,0,0,0,0, 60,0,0,0
))
[IO.File]::WriteAllBytes($partialCapture, [byte[]]([IO.File]::ReadAllBytes($olderCapture) + @(6,0,0,0,36,0,0,0,0,0,0,0)))
$eth4 = [byte[]](@(0) * 12 + @(8,0))
$eth6 = [byte[]](@(0) * 12 + @(134,221))
$ipv4 = [byte[]]@(69,0,0,20, 0,0,0,0, 64,253,0,0, 192,0,2,1, 192,0,2,2)
$reverse = [byte[]]($ipv4 + @(0,0,0,0))
$reverse[3] = 24
$reverse[15] = 2
$reverse[19] = 1
$ipv6 = [byte[]]( @(96,0,0,0,0,0,59,64) +
    [Net.IPAddress]::Parse('2001:db8::1').GetAddressBytes() +
    [Net.IPAddress]::Parse('2001:db8::2').GetAddressBytes() )
$ipv4Tunnel = [byte[]]$ipv4.Clone()
$ipv4Tunnel[3] = 60
$ipv4Tunnel[9] = 41
$ipv6Tunnel = [byte[]]$ipv6.Clone()
$ipv6Tunnel[5] = 20
$ipv6Tunnel[6] = 4
$sameVersionTunnel = [byte[]]$ipv4.Clone()
$sameVersionTunnel[3] = 40
$sameVersionTunnel[9] = 4
$sameVersionTunnel[15] = 3
$sameVersionTunnel[19] = 4
function Write-CaptureFixture([string]$Path, [uint32]$LinkType, [byte[][]]$Frames,
                              [uint32]$Spacing = 1, [uint32]$Start = 0) {
    $writer = [IO.BinaryWriter]::new([IO.File]::Create($Path))
    try {
        $writer.Write([byte[]]@(212,195,178,161, 2,0,4,0, 0,0,0,0, 0,0,0,0, 128,0,0,0))
        $writer.Write($LinkType)
        $number = 0
        foreach ($frame in $Frames) {
            $number++
            $writer.Write([uint32]($Start + $number * $Spacing))
            $writer.Write([uint32]0)
            $writer.Write([uint32]$frame.Length)
            $writer.Write([uint32]$frame.Length)
            $writer.Write($frame)
        }
    } finally {
        $writer.Dispose()
    }
}

function Format-PacketTime([long]$UnixTicks) {
    $format = 'yyyy-MM-dd HH:mm:ss'
    if ($UnixTicks % 10000 -ne 0) { $format += '.ffffff' }
    elseif ($UnixTicks % 10000000 -ne 0) { $format += '.fff' }
    [DateTimeOffset]::FromUnixTimeSeconds(0).AddTicks($UnixTicks).ToLocalTime().ToString(
        "$format zzz", [cultureinfo]::InvariantCulture)
}

$conversationFrames = @(
    ,([byte[]]($eth4 + $ipv4))
    ,([byte[]]($eth4 + $reverse))
    ,([byte[]](@(0) * 12 + @(8,6)))
    ,([byte[]]($eth6 + $ipv6))
    ,([byte[]]($eth4 + $ipv4Tunnel + $ipv6))
    ,([byte[]]($eth6 + $ipv6Tunnel + $ipv4))
    ,([byte[]]($eth4 + $sameVersionTunnel + $ipv4))
)
Write-CaptureFixture $conversationCapture 1 $conversationFrames
Write-CaptureFixture $slowerCapture 1 $conversationFrames 2
# Just before and after clocks fall back in Pacific time. Use the runner's
# Windows time zone for the expected labels.
$beforeClockChange = [DateTimeOffset]::Parse('2026-11-01T08:59:59Z').ToUnixTimeSeconds()
Write-CaptureFixture $clockChangeCapture 1 $conversationFrames[0..1] 2 ($beforeClockChange - 2)
$protocolFrames = [System.Collections.Generic.List[byte[]]]::new()
$servicePorts = [byte[]]@(0xc0, 0x00, 0x01, 0xbb)
foreach ($flags in @(0x02, 0x12, 0x04, 0x11, 0x02)) {
    $tcp = [byte[]]($ipv4 + [byte[]]::new(20))
    $tcp[3] = 40
    $tcp[9] = 6
    [Array]::Copy($servicePorts, 0, $tcp, 20, 4)
    $tcp[32] = 0x50
    $tcp[33] = $flags
    $protocolFrames.Add($tcp)
}
$protocolFrames[1][15] = 2
$protocolFrames[1][19] = 1
[Array]::Copy([byte[]]@(0x01, 0xbb, 0xc0, 0x00), 0, $protocolFrames[1], 20, 4)
$protocolFrames[4][7] = 1 # Later IPv4 fragment with bytes that look like a SYN.
$udp = [byte[]]($ipv4 + [byte[]]::new(8))
$udp[3] = 28
$udp[9] = 17
[Array]::Copy($servicePorts, 0, $udp, 20, 4)
$udp[25] = 8
$protocolFrames.Add($udp)
$icmpv6 = [byte[]]($ipv6 + [byte[]]::new(8))
$icmpv6[5] = 8
$icmpv6[6] = 58
$icmpv6[40] = 128
$protocolFrames.Add($icmpv6)
$missingExtension = [byte[]]$ipv6.Clone()
$missingExtension[5] = 8
$missingExtension[6] = 60
$protocolFrames.Add($missingExtension)
$protocolFrames.Add([byte[]]@(0))
Write-CaptureFixture $protocolCapture 101 ($protocolFrames.ToArray())
$manyPortsFrames = [System.Collections.Generic.List[byte[]]]::new()
foreach ($port in 50001..50015) {
    $frame = [byte[]]$udp.Clone()
    $frame[20] = [byte]($port -shr 8)
    $frame[21] = [byte]($port -band 255)
    $manyPortsFrames.Add($frame)
}
Write-CaptureFixture $manyPortsCapture 101 ($manyPortsFrames.ToArray())
$manyIpFrames = [System.Collections.Generic.List[byte[]]]::new()
foreach ($peer in 2..16) {
    $frame = [byte[]]$ipv4.Clone()
    $frame[19] = [byte]$peer
    $manyIpFrames.Add($frame)
}
Write-CaptureFixture $manyIpCapture 101 ($manyIpFrames.ToArray())
Write-CaptureFixture $emptyCapture 101 ([byte[][]]@())
[IO.File]::WriteAllText($invalidCapture, 'plain text')
Add-Type -OutputType WindowsApplication -OutputAssembly $viewer -TypeDefinition @'
using System.IO;
public static class Viewer {
    public static void Main(string[] args) {
        if (args.Length == 2 && args[0] == "-r" && File.Exists(args[1])) {
            File.WriteAllText(args[1] + ".opened", args[0]);
        }
        if (args.Length == 4 && args[0] == "-r" && args[2] == "-Y" && File.Exists(args[1])) {
            File.WriteAllText(args[1] + ".filter", args[3]);
        }
    }
}
'@

function Test-ViewerMarker([string]$Path, [string]$Expected) {
    try {
        # Polling must allow the viewer to open or replace its own marker.
        $stream = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete)
        $reader = [IO.StreamReader]::new($stream)
        try { $reader.ReadToEnd() -ceq $Expected } finally { $reader.Dispose() }
    } catch [IO.IOException] {
        $code = $_.Exception.GetBaseException().HResult -band 0xffff
        if ($code -notin 2, 32, 33) { throw }
        # The viewer may not have created the marker yet.
        $false
    }
}

function Click([string]$Name, [System.Windows.Automation.ControlType]$Type = $button) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $Type
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Set-Field([string]$Name, [string]$Text) {
    $field = Wait-Until "editable '$Name' field" {
        $item = Find-Element $Name $edit
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    try { $field.SetFocus() } catch { throw "Could not focus '$Name': $_" }
    $field = Wait-Until "focused '$Name' field" {
        $item = Find-Element $Name $edit
        if ($item -and $item.Current.HasKeyboardFocus) { $item }
    }
    $field.GetCurrentPattern($value).SetValue($Text)
    $null = Wait-Until "'$Name' accepted the value" {
        (Find-Element $Name $edit).GetCurrentPattern($value).Current.Value -ceq $Text
    }
}

function Read-CaptureField([string]$Name) {
    $field = Find-Element $Name $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}

function Wait-ReusedSettings {
    $expected = @{
        'Linux network interface' = 'lo'
        'Capture filter (optional)' = 'udp and dst port 4321'
        'Duration in seconds' = '15'
        'Snap length in bytes' = '192'
        'Maximum capture size in MiB' = '1'
        'Packet limit (optional)' = '3'
        'Rolling capture files (optional)' = '2'
        'Remote scratch directory (optional)' = '/dev/shm'
    }
    $null = Wait-Until 'recorded packet settings populate the focused form and require review' {
        foreach ($name in $expected.Keys) {
            if ((Read-CaptureField $name) -cne $expected[$name]) { return }
        }
        $interface = Find-Element 'Linux network interface' $edit
        $ram = Find-Element 'Use RAM-backed scratch storage' $check
        $interface -and $interface.Current.HasKeyboardFocus -and
            $ram -and $ram.GetCurrentPattern($toggle).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On -and
            !(Find-Element $saveLabel $button)
    }
}

function Select-Capture([string]$Path, [string]$Trigger = $openCaptureLabel, [string]$Title = 'Open packet capture') {
    Click $Trigger
    $dialog = Wait-Until 'owned source capture picker' { Find-OwnedDialog $Title }
    $null = Wait-Until 'enter the source capture path' { [FixtureDialog]::SetFilename($dialog, $Path, '') }
    $null = Wait-Until 'select the source capture' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'source capture picker closed' { !(Find-OwnedDialog $Title) }
}

function Select-CaptureReport([string]$Path, [string]$Suggested) {
    Click $verifyReportLabel
    $dialog = Wait-Until 'owned packet capture verification picker' { Find-OwnedDialog 'Open packet capture report' }
    $null = Wait-Until 'select the packet report path' {
        [FixtureDialog]::SetFilename($dialog, $Path, $Suggested) -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $Path)
    }
    $null = Wait-Until 'verify the selected report' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Read-LinkedCaptureReport([string]$CapturePath, [string]$ReportPath, [string]$Fingerprint) {
    $null = Wait-Until "recent capture is associated with $ReportPath" {
        $catalog = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
        $history = Read-AtomicFixtureJson $catalog
        if (!$history) { return }
        $entry = $history.entries | Where-Object {
            $_.kind -eq 'packet-capture' -and $_.paths.Count -eq 1 -and
                [FixtureDialog]::SameFile($_.paths[0], $CapturePath)
        }
        $entry.capture_report -and [FixtureDialog]::SameFile($entry.capture_report, $ReportPath)
    }
    $report = [IO.File]::ReadAllText($ReportPath) | ConvertFrom-Json
    $sha256 = [Security.Cryptography.SHA256]::Create()
    try {
        $digest = [BitConverter]::ToString($sha256.ComputeHash([IO.File]::ReadAllBytes($CapturePath))).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha256.Dispose()
    }
    if ($report.schema_version -ne 1 -or $report.file_name -cne [IO.Path]::GetFileName($CapturePath) -or
        $report.sha256 -cne $digest -or
        $report.bytes -ne 64 -or $report.packets -ne 2 -or $report.stop_reason -cne 'stopped' -or
        $report.dropped_by_kernel -ne 0 -or $report.rotation.overwritten_files -ne 1 -or
        $report.reviewed.host_key_fingerprint -cne $Fingerprint -or
        $report.reviewed.options.filter -cne 'udp and dst port 4321' -or $report.reviewed.options.seconds -ne 15 -or
        $report.reviewed.options.rotate_files -ne 2 -or $report.reviewed.scratch_filesystem -cne 'tmpfs') {
        throw "The report $ReportPath does not describe the verified packet capture and its reviewed settings"
    }
    $report
}

function Test-CaptureFile([string]$Path) {
    $filename = [IO.Path]::GetFileName($Path)
    foreach ($label in Get-NativeTextLabels) {
        if ($label.EndsWith($filename, [StringComparison]::OrdinalIgnoreCase) -and
            [FixtureDialog]::SameFile($Path, $label)) {
            return $true
        }
    }
}

function Select-Viewer([switch]$FromComparison, [string]$Path = $viewer) {
    $type = if ($FromComparison) { [System.Windows.Automation.ControlType]::Hyperlink } else { $button }
    Click $chooseViewerLabel $type
    $dialog = Wait-Until 'owned executable picker' { Find-OwnedDialog 'Choose Wireshark executable' }
    $null = Wait-Until 'enter the fixture viewer path' { [FixtureDialog]::SetFilename($dialog, $Path, '') }
    $null = Wait-Until 'select the fixture viewer' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'viewer picker closed' { !(Find-OwnedDialog 'Choose Wireshark executable') }
    $prefix = 'Wireshark executable '
    $null = Wait-Until 'the fixture executable is active' {
        foreach ($label in Get-NativeTextLabels) {
            if ($label.StartsWith($prefix, [StringComparison]::Ordinal) -and
                [FixtureDialog]::SameFile($Path, $label.Substring($prefix.Length))) { return $true }
        }
    }
}

function Test-MissingViewer([string]$Action, [switch]$FromComparison) {
    # Exercise a missing explicit selection even on hosts with Wireshark installed.
    $temporaryViewer = Join-Path $State 'Temporary viewer.exe'
    Copy-Item -LiteralPath $viewer -Destination $temporaryViewer -ErrorAction Stop
    Select-Viewer -Path $temporaryViewer -FromComparison:$FromComparison
    Remove-Item -LiteralPath $temporaryViewer -ErrorAction Stop
    Click $Action
    $link = 'Open Wireshark download page'
    $null = Wait-Until 'missing viewer offers a download link and a local file picker' {
        (Find-Element 'Wireshark was not found.') -and
            (Find-Element $link ([System.Windows.Automation.ControlType]::Hyperlink)).Current.IsEnabled -and
            (Find-Element $chooseViewerLabel $button).Current.IsEnabled
    }
    # Use the local picker. The smoke test never opens a browser.
    Select-Viewer
    $null = Wait-Until 'choosing a working viewer dismisses the download prompt' {
        !(Find-Element $link)
    }
}

function Save-PacketComparison([string]$Path, [switch]$Json) {
    Click ('Export comparison' + [char]0x2026)
    $format = if ($Json) { 'JSON report (*.json)' } else { 'Text report (*.txt)' }
    Save-ComparisonDialog 'Save packet capture comparison' $Path $format
}

function Save-CaptureExcerpt([string]$Label, [string]$Path) {
    Click $Label
    $dialog = Wait-Until 'owned capture excerpt save dialog' { Find-OwnedDialog 'Save capture excerpt' }
    $suggestion = 'capture-excerpt' + [IO.Path]::GetExtension($Path)
    $null = Wait-Until 'enter the capture excerpt path' { [FixtureDialog]::SetTimestampedFilename($dialog, $Path, $suggestion) }
    $null = Wait-Until 'save the capture excerpt' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the capture excerpt is published' { [IO.File]::Exists($Path) }
}

function Wait-PacketSection([string]$Id) {
    Wait-Until "the capture exposes '$Id'" {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $condition = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        if ($item -and $item.Current.IsEnabled) { $item }
    }
}

function Open-PacketSection([string]$Id) {
    $expander = Wait-PacketSection $Id
    $expander.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    $expander
}

function Assert-FreshRollingTimeline {
    $expander = Open-PacketSection 'packet-timeline'
    $null = Wait-Until 'the fresh timeline counts both retained packets without reopening' {
        (Find-Element "Selected${dot}2 packets${dot}8 captured bytes") -and
            (Find-Element "Rolling capture${dot}3 captured${dot}2 files kept${dot}1 overwritten")
    }
    $expander.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
}

function Wait-CaptureCombo([string]$Name) {
    $search = @{ scroll = $null }
    Wait-Until "visible capture dropdown '$Name'" {
        $item = Find-Element $Name ([System.Windows.Automation.ControlType]::ComboBox)
        if ($item -and $item.Current.IsEnabled) {
            if (!$item.Current.IsOffscreen) { return $item }
            Move-NativeControlIntoView $item $search
        }
    }
}

function Select-ComparisonConversationType([string]$Name) {
    Select-NativeComboItem 'Conversation type' $Name
}

function Select-ComparisonCaptureSide([string]$Name) {
    Select-NativeComboItem 'Capture to open in Wireshark' $Name
}

function Udp-PortFilter([int]$Port) {
    'frame.protocols matches "^(?:(?!ip:|ipv6:)[^:]+:)*ip:udp(?::|$)" && ' +
        "((ip.src#1 == 192.0.2.1 && udp.srcport#1 == $Port && ip.dst#1 == 192.0.2.2 && udp.dstport#1 == 443) || " +
        "(ip.src#1 == 192.0.2.2 && udp.srcport#1 == 443 && ip.dst#1 == 192.0.2.1 && udp.dstport#1 == $Port))"
}

function Open-Conversation([string]$Label, [string]$Filter) {
    $row = Wait-Until "the conversation row '$Label' can be selected" {
        Find-Element $Label ([System.Windows.Automation.ControlType]::ListItem)
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Click 'Open conversation in Wireshark'
    $null = Wait-Until "Wireshark receives the original file and display filter for '$Label'" {
        $filterPath = $conversationCapture + '.filter'
        (Test-ViewerMarker $filterPath $Filter)
    }
}

function Open-BothInWireshark([string]$Action, [string]$Before, [string]$BeforeFilter, [string]$After, [string]$AfterFilter) {
    $beforePath = $Before + '.filter'
    $afterPath = $After + '.filter'
    foreach ($path in @($beforePath, $afterPath)) {
        if ([IO.File]::Exists($path)) { Remove-Item -LiteralPath $path -ErrorAction Stop }
    }
    Click $Action
    $null = Wait-Until 'both original captures reach Wireshark with their expected filters' {
        (Find-Element 'Opened both captures in Wireshark') -and
            (Test-ViewerMarker $beforePath $BeforeFilter) -and
            (Test-ViewerMarker $afterPath $AfterFilter)
    }
}

function Save-PairedExcerpts([string]$Action, [string]$FolderName) {
    $parent = Join-Path $State $FolderName
    $null = [IO.Directory]::CreateDirectory($parent)
    Click $Action
    $dialog = Wait-Until 'owned paired excerpt destination dialog' {
        Find-OwnedDialog 'Choose a folder for paired packet excerpts'
    }
    Select-DialogItem $dialog $FolderName
    $null = Wait-Until 'confirm paired excerpt output folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-Until 'the joined excerpt folder is published' {
        $published = @(Get-ChildItem -LiteralPath $parent -Directory -Filter 'packet-excerpts-*')
        if ($published.Count -eq 1) { $published[0].FullName }
    }
}

function Invoke-ExcerptHistoryAction([string]$Label, [string]$Action) {
    $trigger = "File actions for $Label"
    $search = @{scroll = $null}
    Invoke-Button (Get-NativeMenuAction $trigger $Action -Reveal {
        Move-NativeControlIntoView (Find-Element $trigger $button) $search
    })
}

function Open-PacketZip([string]$Path) {
    Click ('Open saved diagnostic' + [char]0x2026)
    $dialog = Wait-Until 'owned diagnostic picker for the ZIP' { Find-OwnedDialog 'Open saved diagnostic' }
    $null = Wait-Until 'enter the saved ZIP path' { [FixtureDialog]::SetFilename($dialog, $Path, '') }
    $null = Wait-Until 'select the ZIP' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-Until 'owned packet ZIP extraction destination' {
        Find-OwnedDialog 'Choose a folder for imported packet excerpts'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $local = (Sessions | Where-Object label -eq 'Palette PowerShell').id
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'Diagnostics overview' -Submenu 'Diagnostics')
    $null = Wait-Until 'overview shown alongside local PowerShell' {
        (Find-Element 'Diagnostics overview panel') -and
            (Find-Element 'Select a connected Linux SSH pane to run diagnostics.')
    }
    Click 'Packet capture'
    Select-Capture $clockChangeCapture
    $beforeLocal = Format-PacketTime ($beforeClockChange * 10000000)
    $afterLocal = Format-PacketTime (($beforeClockChange + 2) * 10000000)
    $null = Wait-Until 'packet timestamps use the Windows offset at each instant' {
        Find-Element "First packet ${beforeLocal}${dot}Last packet $afterLocal"
    }
    Select-Capture $olderCapture
    $null = Wait-Until 'an earlier capture opens before any SSH connection' {
        (Find-Element "PCAPNG${dot}292 bytes") -and
            (Find-Element "Packets 3${dot}12 captured bytes${dot}1 truncated${dot}16 original bytes") -and
            (Find-Element "Timestamp span 0.500 s${dot}2 of 3 packets timestamped") -and
            (Find-Element "Interfaces 2${dot}Ethernet, Linux cooked v2") -and
            (Find-Element "Interface packets 2${dot}8 captured bytes${dot}1 truncated${dot}12 original bytes") -and
            (Find-Element "Reported${dot}Received 12") -and
            (Find-Element "Reported${dot}Interface drops 1")
    }
    $expander = Open-PacketSection 'packet-timeline'
    $null = Wait-Until 'the timeline chart and its earliest peak are visible' {
        (Find-Element "Packet timeline chart${dot}selected +0.000 s" -Visible) -and
            (Find-Element 'Bucket width 0.008192 s' -Visible) -and
            (Find-Element "Peak 1 packet${dot}4 bytes${dot}+0.000 s from timeline start" -Visible)
    }
    $expander.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    Select-NativeComboItem 'Saved capture interfaces' "Section 1${dot}Interface 1${dot}wireless"
    $null = Wait-Until 'the selected interface shows its own capture totals and snap length' {
        (Find-Element "wireless${dot}Linux cooked v2${dot}Unlimited snap length") -and
            (Find-Element "Interface packets 1${dot}4 captured bytes${dot}0 truncated${dot}4 original bytes") -and
            (Find-Element "Reported${dot}Received 100") -and
            (Find-Element "Reported${dot}Interface drops 0${dot}OS drops 5")
    }
    $summary = & $Cli inspect-packet-capture $olderCapture | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$summary.complete -or $summary.format -cne 'pcapng' -or
        $summary.file_bytes -ne 292 -or $summary.packets -ne 3 -or $summary.captured_bytes -ne 12 -or
        $summary.original_bytes -ne 16 -or $summary.truncated_packets -ne 1 -or $summary.timestamped_packets -ne 2 -or
        $summary.timestamp_span_ns -cne '500000000' -or $summary.interfaces -ne 2 -or
        $summary.link_types.Count -ne 2 -or $summary.link_types[0] -ne 1 -or $summary.link_types[1] -ne 276 -or
        $summary.interface_details[0].name -cne 'wired' -or $summary.interface_details[0].packets -ne 2 -or
        $summary.interface_details[0].original_bytes -ne 12 -or
        $summary.interface_details[1].name -cne 'wireless' -or $summary.interface_details[1].packets -ne 1 -or
        $summary.interface_details[1].snap_length -ne $null -or
        $summary.interface_details[0].capture_statistics.os_dropped -ne $null -or
        $summary.interface_details[0].capture_statistics.interface_dropped -ne 1 -or
        $summary.interface_details[1].capture_statistics.timestamp_unix_ns -cne '2500000000' -or
        $summary.interface_details[1].capture_statistics.interface_dropped -ne 0 -or
        $summary.interface_details[1].capture_statistics.os_dropped -ne 5) {
        throw 'The offline inspection differs from the saved capture panel'
    }
    $timeline = $summary.timeline
    if ($timeline.start_unix_ns -cne '999424000' -or $timeline.bucket_width_ns -cne '8192000' -or
        $timeline.buckets.Count -ne 62 -or $timeline.buckets[0].packets -ne 1 -or
        $timeline.buckets[1].packets -ne 0 -or $timeline.buckets[-1].packets -ne 1 -or
        ($timeline.buckets | Measure-Object -Property captured_bytes -Sum).Sum -ne 8) {
        throw 'The CLI timeline disagrees with the capture timestamps or counts the untimed packet'
    }
    Select-Capture $invalidCapture
    $null = Wait-Until 'a non-capture file leaves the previous capture selected' {
        (Find-Element 'Choose a PCAP or PCAPNG capture file') -and (Find-Element "PCAPNG${dot}292 bytes")
    }
    Click 'Return to diagnostics overview'
    Click ('Reopen ' + [IO.Path]::GetFileName($olderCapture))
    $null = Wait-Until 'recent packet capture reopens and is validated again' {
        (Find-Element "PCAPNG${dot}292 bytes") -and
        (Find-Element "Interface packets 2${dot}8 captured bytes${dot}1 truncated${dot}12 original bytes") -and
        !(Find-Element 'Choose a PCAP or PCAPNG capture file') -and
        !(Find-Element 'Diagnostics overview panel')
    }
    Test-MissingViewer 'Open in Wireshark'
    if ([IO.File]::Exists($olderCapture + '.opened')) { throw 'Selecting the local file launched Wireshark' }
    $expander = Open-PacketSection 'packet-timeline'
    Select-NativeComboItem 'Packet timeline intervals' "+0.499712 s${dot}1 packet"
    $null = Wait-Until 'the timeline has applied the selected interval' {
        $localStart = Format-PacketTime 14991360
        $localEnd = Format-PacketTime 15073280
        (Find-Element "Packet timeline chart${dot}selected +0.499712 s") -and
            (Find-Element "Selected interval${dot}$localStart to before $localEnd")
    }
    Click 'Open interval in Wireshark'
    $null = Wait-Until 'the original capture and exact UTC interval reach Wireshark' {
        $displayFilter = $olderCapture + '.filter'
        (Test-ViewerMarker $displayFilter 'frame.time >= "1970-01-01T00:00:01.499136000Z" && frame.time < "1970-01-01T00:00:01.507328000Z"')
    }
    $excerpt = Join-Path $State 'selected wireless interval.pcapng'
    Save-CaptureExcerpt ('Save capture excerpt' + [char]0x2026) $excerpt
    $excerptReport = & $Cli inspect-packet-capture $excerpt | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$excerptReport.complete -or $excerptReport.packets -ne 1 -or
        $excerptReport.captured_bytes -ne 4 -or $excerptReport.timeline.start_unix_ns -cne '1500000000' -or
        $excerptReport.interfaces -ne 2 -or $excerptReport.interface_details[1].name -cne 'wireless' -or
        $null -ne $excerptReport.interface_details[0].capture_statistics -or
        $null -ne $excerptReport.interface_details[1].capture_statistics) {
        throw 'The PCAPNG excerpt did not preserve the selected packet and its interface'
    }
    Select-NativeComboItem 'Packet timeline intervals' "+0.008192 s${dot}0 packets" -Close
    $null = Wait-Until 'an empty bin shows zero and cannot act on the previous interval' {
        (Find-Element "Selected${dot}0 packets${dot}0 captured bytes") -and
            !(Find-Element 'Open interval in Wireshark' $button).Current.IsEnabled -and
            !(Find-Element ('Save capture excerpt' + [char]0x2026) $button).Current.IsEnabled
    }
    Select-NativeComboItem 'Packet timeline intervals' "+0.000 s${dot}1 packet" -Close
    Select-NativeComboItem 'Packet timeline range end' '+0.507904 s' -Close
    $null = Wait-Until 'both timed packets and the intervening gap form a single range' {
        (Find-Element "Packet timeline chart${dot}selected +0.000 to +0.507904 s") -and
            (Find-Element "Selected${dot}2 packets${dot}8 captured bytes")
    }
    Click 'Open interval in Wireshark'
    $null = Wait-Until 'the entire selection reaches the offline viewer with exclusive end time' {
        Test-ViewerMarker ($olderCapture + '.filter') 'frame.time >= "1970-01-01T00:00:00.999424000Z" && frame.time < "1970-01-01T00:00:01.507328000Z"'
    }
    $bothTimed = Join-Path $State 'both timed packets.pcapng'
    Save-CaptureExcerpt ('Save capture excerpt' + [char]0x2026) $bothTimed
    $bothReport = & $Cli inspect-packet-capture $bothTimed | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$bothReport.complete -or $bothReport.packets -ne 2 -or
        $bothReport.captured_bytes -ne 8 -or $bothReport.timeline.buckets.Count -ne 62) {
        throw 'Selected range lost a timestamped packet or included an untimed record'
    }
    Select-NativeComboItem 'Packet timeline metric' 'Captured bytes' -Close
    $null = Wait-Until 'rescaling keeps the selected range and updates the peak units' {
        (Find-Element "Packet timeline chart${dot}selected +0.000 to +0.507904 s") -and
            (Find-Element "Peak 4 bytes${dot}1 packet${dot}+0.000 s from timeline start")
    }
    Click 'Go to peak'
    $null = Wait-Until 'the first of two tied volume peaks is selected' {
        Find-Element "Packet timeline chart${dot}selected +0.000 s"
    }
    $expander.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    Click 'Open in Wireshark'
    $null = Wait-Until 'the local capture reaches Wireshark without an SSH pane' {
        $opened = $olderCapture + '.opened'
        (Test-ViewerMarker $opened '-r')
    }
    Select-Capture $partialCapture
    $null = Wait-Until 'a damaged capture retains its complete packets and can open in Wireshark' {
        $open = Find-Element 'Open in Wireshark' $button
        $open -and $open.Current.IsEnabled -and
            (Find-Element "Partial packet summary${dot}Incomplete or invalid PCAPNG block length") -and
            (Find-Element "Packets 3${dot}12 captured bytes${dot}1 truncated${dot}16 original bytes")
    }
    $partial = & $Cli inspect-packet-capture $partialCapture | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $partial.complete -or $partial.packets -ne 3 -or
        $partial.issue -cne 'Incomplete or invalid PCAPNG block length') {
        throw 'CLI inspection did not preserve complete records in the partial capture'
    }
    Select-Capture $conversationCapture
    $null = Wait-Until 'the conversation capture opens offline' {
        Test-CaptureFile $conversationCapture
    }
    $conversationTimeline = Open-PacketSection 'packet-timeline'
    $intervals = Wait-CaptureCombo 'Packet timeline intervals'
    $intervals.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    $reverseInterval = Wait-Until 'the interval containing the reverse IPv4 packet can be selected' {
        Find-Element "+1.048576 s${dot}1 packet" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $reverseInterval.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $conversationTimeline.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    $expander = Open-PacketSection 'packet-ip-conversations'
    $null = Wait-Until 'the address pair shows totals and bytes in both directions' {
        (Find-Element "192.0.2.1 $bothDirections 192.0.2.2" -Visible) -and
        (Find-Element "Tracked IP pairs 3${dot}Unclassified packets 1") -and
        (Find-Element "3 packets${dot}146 captured bytes") -and
        (Find-Element "Left to right 108 bytes${dot}Right to left 38 bytes")
    }
    $summary = & $Cli inspect-packet-capture $conversationCapture | ConvertFrom-Json
    $conversation = $summary.ip_conversations.top[0]
    if ($LASTEXITCODE -ne 0 -or $summary.ip_conversations.tracked_pairs -ne 3 -or
        $summary.ip_conversations.unclassified_packets -ne 1 -or $summary.ip_conversations.untracked_packets -ne 0 -or
        $conversation.a -cne '192.0.2.1' -or $conversation.b -cne '192.0.2.2' -or
        $conversation.a_to_b.packets -ne 2 -or $conversation.a_to_b.captured_bytes -ne 108 -or
        $conversation.b_to_a.packets -ne 1 -or $conversation.b_to_a.captured_bytes -ne 38) {
        throw 'The CLI conversation ranking differs from the offline capture panel'
    }
    $null = Wait-Until 'conversation launch needs a selected row' {
        $open = Find-Element 'Open conversation in Wireshark' $button
        $open -and !$open.Current.IsEnabled
    }
    $ipv4Filter = 'frame.protocols matches "^(?:(?!ip:|ipv6:)[^:]+:)*ip(?::|$)" && ' +
        '((ip.src#1 == 192.0.2.1 && ip.dst#1 == 192.0.2.2) || (ip.src#1 == 192.0.2.2 && ip.dst#1 == 192.0.2.1))'
    $ipv6Filter = 'frame.protocols matches "^(?:(?!ip:|ipv6:)[^:]+:)*ipv6(?::|$)" && ' +
        '((ipv6.src#1 == 2001:db8::1 && ipv6.dst#1 == 2001:db8::2) || (ipv6.src#1 == 2001:db8::2 && ipv6.dst#1 == 2001:db8::1))'
    $limitedIpv4Filter = "($ipv4Filter) && " +
        '(frame.time >= "1970-01-01T00:00:01.966080000Z" && frame.time < "1970-01-01T00:00:02.097152000Z")'
    Open-Conversation "192.0.2.1 $bothDirections 192.0.2.2" $ipv4Filter
    Open-Conversation "2001:db8::1 $bothDirections 2001:db8::2" $ipv6Filter
    $scopeLabel = "Limit to timeline interval${dot}+1.048576 to +1.179648 s"
    (Wait-CheckBox $scopeLabel ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    Open-Conversation "192.0.2.1 $bothDirections 192.0.2.2" $limitedIpv4Filter
    (Wait-CheckBox $scopeLabel ([System.Windows.Automation.ToggleState]::On)).Toggle()
    Open-Conversation "192.0.2.1 $bothDirections 192.0.2.2" $ipv4Filter
    $expander.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    Select-Capture $olderCapture $compareCaptureLabel 'Choose after packet capture'
    $null = Wait-Until 'comparison shows both files, signed capture changes, and the changed IP pair' {
        (Find-Element "Before${dot}IP conversations.pcap${dot}PCAP") -and
        (Find-Element "After${dot}older capture.pcapng${dot}PCAPNG") -and
        (Find-Element "Capture change${dot}-4 packets${dot}-330 captured bytes${dot}+1 truncated${dot}-326 original bytes") -and
        (Find-Element "After average${dot}Unavailable") -and
        (Find-Element 'IP conversation changes 3') -and
        (Find-Element "192.0.2.1 $bothDirections 192.0.2.2") -and
        (Find-Element "Change${dot}-3 packets${dot}-146 captured bytes")
    }
    $null = Wait-Until 'opening a compared conversation requires a selected row' {
        $open = Find-Element 'Open conversation in Wireshark' $button
        $open -and !$open.Current.IsEnabled
    }
    $changedPair = Wait-Until 'the changed IPv4 pair is selectable' {
        Find-Element "192.0.2.1 $bothDirections 192.0.2.2" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $changedPair.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Test-MissingViewer 'Open both conversations in Wireshark' -FromComparison
    Click 'Open conversation in Wireshark'
    $null = Wait-Until 'the default After file is launched with the compared pair filter' {
        $filterPath = $olderCapture + '.filter'
        (Test-ViewerMarker $filterPath $ipv4Filter)
    }
    Select-ComparisonCaptureSide 'Before capture'
    Remove-Item -LiteralPath ($conversationCapture + '.filter') -ErrorAction Stop
    Click 'Open conversation in Wireshark'
    $null = Wait-Until 'the same filter is sent to the original Before capture' {
        $filterPath = $conversationCapture + '.filter'
        (Test-ViewerMarker $filterPath $ipv4Filter)
    }
    $openBoth = 'Open both conversations in Wireshark'
    Open-BothInWireshark $openBoth $conversationCapture $ipv4Filter $olderCapture $ipv4Filter
    $paired = Save-PairedExcerpts ('Save both conversation excerpts' + [char]0x2026) 'paired conversation output'
    $pairedBefore = Join-Path $paired 'before.pcap'
    $pairedAfter = Join-Path $paired 'after.pcapng'
    $afterSummary = & $Cli inspect-packet-capture $pairedAfter | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $afterSummary.format -cne 'pcapng' -or
        !$afterSummary.complete -or $afterSummary.packets -ne 0 -or $afterSummary.interfaces.Count -ne 1) {
        throw 'The empty side of the paired PCAPNG export was unreadable'
    }
    $expectedBefore = Join-Path $State 'expected paired conversation.pcap'
    $null = & $Cli clip-packet-capture $conversationCapture --ip-pair '192.0.2.1,192.0.2.2' --output-file $expectedBefore
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($pairedBefore)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($expectedBefore))) {
        throw 'The paired Before conversation differed from the individual clip'
    }
    $cliPair = & $Cli clip-packet-captures $conversationCapture $olderCapture --ip-pair '192.0.2.1,192.0.2.2' --output-dir $State | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$cliPair.ok) { throw 'The CLI could not save both excerpts' }
    $archive = Join-Path $State 'shared packet pair.zip'
    $null = & $Cli pack-packet-excerpts $paired --output-file $archive
    if ($LASTEXITCODE -ne 0) { throw 'Could not archive the GUI packet pair' }
    $unpacked = & $Cli unpack-packet-excerpts $archive --output-dir $State | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$unpacked.ok) { throw 'Could not unpack the shared GUI pair' }
    foreach ($name in @('before.pcap', 'after.pcapng', 'w11term-packet-excerpts.json')) {
        $expected = [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $paired $name)))
        foreach ($folder in @($cliPair.result.folder, $unpacked.result.folder)) {
            if ($expected -cne [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $folder $name)))) {
                throw "The CLI or ZIP round trip changed $name"
            }
        }
    }
    $pairLabel = "Before + After${dot}" + [IO.Path]::GetFileName($paired)
    $pairCatalogPath = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
    Click 'Return to diagnostics overview'
    Invoke-ExcerptHistoryAction $pairLabel 'Pin'
    $null = Wait-Until 'both excerpts are pinned in a single ordered history entry' {
        $catalog = Read-AtomicFixtureJson $pairCatalogPath
        if (!$catalog) { return }
        $entries = @($catalog.entries | Where-Object { $_.paths -contains $pairedBefore -or $_.paths -contains $pairedAfter })
        $entries.Count -eq 1 -and $entries[0].pinned -and $entries[0].kind -ceq 'packet-capture' -and
            $entries[0].paths.Count -eq 2 -and $entries[0].paths[0] -ceq $pairedBefore -and $entries[0].paths[1] -ceq $pairedAfter
    }
    Click 'Packet capture'
    Remove-Item -LiteralPath ($conversationCapture + '.filter') -ErrorAction Stop
    $parked = Join-Path $State 'temporarily unavailable after capture.pcapng'
    [IO.File]::Move($olderCapture, $parked)
    try {
        Click $openBoth
        $null = Wait-Until 'both captures are checked before starting Wireshark' {
            Find-Element 'Preparing the After capture for Wireshark: The saved capture file is unavailable'
        }
        if ([IO.File]::Exists($conversationCapture + '.filter')) {
            throw 'Before was launched even though After failed validation'
        }
    } finally {
        [IO.File]::Move($parked, $olderCapture)
    }
    Set-Field 'Filter conversations' '2001:0DB8::/32'
    $null = Wait-Until 'IPv6 network filtering narrows the view before exporting' {
        (Find-Element 'Matching conversations 1 of 3') -and
        (Find-Element "2001:db8::1 $bothDirections 2001:db8::2") -and
        !(Find-Element "192.0.2.1 $bothDirections 192.0.2.2")
    }
    $guiText = Join-Path $State 'packet changes.txt'
    Save-PacketComparison $guiText
    $null = Wait-Until 'the Text comparison export is published' { [IO.File]::Exists($guiText) }
    $textReport = [IO.File]::ReadAllText($guiText)
    if (!$textReport.Contains("Before${dot}IP conversations.pcap${dot}PCAP") -or
        !$textReport.Contains("After${dot}older capture.pcapng${dot}PCAPNG") -or
        !$textReport.Contains("IP conversation changes${dot}3") -or
        !$textReport.Contains("Change${dot}-3 packets${dot}-146 captured bytes") -or $textReport.Contains($State)) {
        throw 'The text export did not preserve the comparison or included a full source path'
    }
    $jsonBase = Join-Path $State 'packet changes structured'
    Save-PacketComparison $jsonBase -Json
    $guiJson = "$jsonBase.json"
    $null = Wait-Until 'the JSON export uses the selected file extension' { [IO.File]::Exists($guiJson) }
    foreach ($format in @('text', 'json')) {
        $guiReport = if ($format -ceq 'text') { $guiText } else { $guiJson }
        $cliReport = Join-Path $State "packet comparison from CLI.$format"
        $null = & $Cli compare-packet-captures $conversationCapture $olderCapture --format $format --output-file $cliReport
        if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliReport)) -cne
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($guiReport))) {
            throw "The $format export differs between the packet viewer and CLI"
        }
    }
    Click 'Back to capture'
    $null = Wait-Until 'comparison returns to the original before capture' {
        Test-CaptureFile $conversationCapture
    }
    Select-Capture $slowerCapture $compareCaptureLabel 'Choose after packet capture'
    $null = Wait-Until 'equal packet counts show slower rates across the longer capture window' {
        (Find-Element "Capture change${dot}+0 packets${dot}+0 captured bytes${dot}+0 truncated${dot}+0 original bytes") -and
        (Find-Element "Before average${dot}1.167 packets/s, 57.000 captured bytes/s, 57.000 original bytes/s") -and
        (Find-Element "After average${dot}0.583 packets/s, 28.500 captured bytes/s, 28.500 original bytes/s") -and
        (Find-Element "Average change${dot}-0.583 packets/s, -28.500 captured bytes/s, -28.500 original bytes/s") -and
        (Find-Element 'IP conversation changes 3') -and
        (Find-Element "Average change${dot}-0.250 packets/s, -12.167 captured bytes/s")
    }
    $expander = Open-PacketSection 'comparison-packet-timeline'
    $null = Wait-Until 'the two elapsed timelines share a bucket width and selected interval' {
        $beforeStart = Format-PacketTime 10000000
        $beforeEnd = Format-PacketTime 12621440
        $afterStart = Format-PacketTime 20000000
        $afterEnd = Format-PacketTime 22621440
        (Find-Element 'Before packet timeline chart') -and
        (Find-Element 'After packet timeline chart') -and
        (Find-Element 'Interval width 0.262144 s') -and
        (Find-Element "Before interval${dot}1 packets${dot}34 captured bytes") -and
            (Find-Element "After interval${dot}1 packets${dot}34 captured bytes") -and
            (Find-Element "Before local time${dot}$beforeStart to before $beforeEnd") -and
            (Find-Element "After local time${dot}$afterStart to before $afterEnd")
    }
    Click 'Open Before interval in Wireshark'
    $null = Wait-Until 'the elapsed interval translates to the Before file clock' {
        $filter = $conversationCapture + '.filter'
        (Test-ViewerMarker $filter 'frame.time >= "1970-01-01T00:00:01.000000000Z" && frame.time < "1970-01-01T00:00:01.262144000Z"')
    }
    Click 'Open After interval in Wireshark'
    $null = Wait-Until 'the same elapsed interval translates to the After file clock' {
        $filter = $slowerCapture + '.filter'
        (Test-ViewerMarker $filter 'frame.time >= "1970-01-01T00:00:02.000000000Z" && frame.time < "1970-01-01T00:00:02.262144000Z"')
    }
    $intervals = Wait-CaptureCombo 'Compared timeline intervals'
    $intervals.SetFocus()
    $intervals.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    $empty = Wait-Until 'the empty elapsed interval is selectable' {
        Find-Element '+0.262144 to +0.524288 s' ([System.Windows.Automation.ControlType]::ListItem)
    }
    $empty.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'an empty interval has known zero counts and no Wireshark target' {
        $openBefore = Find-Element 'Open Before interval in Wireshark' $button
        $openAfter = Find-Element 'Open After interval in Wireshark' $button
        (Find-Element "Before interval${dot}0 packets${dot}0 captured bytes") -and
        (Find-Element "After interval${dot}0 packets${dot}0 captured bytes") -and
        $openBefore -and !$openBefore.Current.IsEnabled -and $openAfter -and !$openAfter.Current.IsEnabled
    }
    $expander.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    $row = Wait-Until 'a conversation can be selected with the timeline collapsed' {
        Find-Element "192.0.2.1 $bothDirections 192.0.2.2" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $elapsedLabel = "Limit to elapsed interval${dot}+0.262144 to +0.524288 s"
    (Wait-CheckBox $elapsedLabel ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox $elapsedLabel ([System.Windows.Automation.ToggleState]::On)
    Click 'Open conversation in Wireshark'
    $null = Wait-Until 'the IP pair opens in the selected empty interval on the After clock' {
        $filterPath = $slowerCapture + '.filter'
        $expected = "($ipv4Filter) && " +
            '(frame.time >= "1970-01-01T00:00:02.262144000Z" && frame.time < "1970-01-01T00:00:02.524288000Z")'
        (Test-ViewerMarker $filterPath $expected)
    }
    Select-ComparisonCaptureSide 'Before capture'
    Click 'Open conversation in Wireshark'
    $null = Wait-Until 'the same IP pair and elapsed interval open on the Before clock' {
        $filterPath = $conversationCapture + '.filter'
        $expected = "($ipv4Filter) && " +
            '(frame.time >= "1970-01-01T00:00:01.262144000Z" && frame.time < "1970-01-01T00:00:01.524288000Z")'
        (Test-ViewerMarker $filterPath $expected)
    }
    $beforeTimeFilter = 'frame.time >= "1970-01-01T00:00:01.262144000Z" && frame.time < "1970-01-01T00:00:01.524288000Z"'
    $afterTimeFilter = 'frame.time >= "1970-01-01T00:00:02.262144000Z" && frame.time < "1970-01-01T00:00:02.524288000Z"'
    Open-BothInWireshark $openBoth $conversationCapture "($ipv4Filter) && ($beforeTimeFilter)" $slowerCapture "($ipv4Filter) && ($afterTimeFilter)"
    $expander = Open-PacketSection 'comparison-packet-timeline'
    Select-NativeComboItem 'Packet timeline metric' 'Captured bytes' -Close
    Open-BothInWireshark 'Open both intervals in Wireshark' $conversationCapture $beforeTimeFilter $slowerCapture $afterTimeFilter
    Click 'Combined peak'
    $null = Wait-Until 'the combined byte peak at six seconds differs from the initial count peak' {
        (Find-Element "Before interval${dot}1 packets${dot}54 captured bytes") -and
        (Find-Element "After interval${dot}1 packets${dot}54 captured bytes")
    }
    Select-NativeComboItem 'Packet timeline metric' 'Packets' -Close
    Click 'Combined peak'
    $null = Wait-Until 'jumping back to the earliest combined packet peak' {
        (Find-Element "Before interval${dot}1 packets${dot}34 captured bytes") -and
        (Find-Element "After interval${dot}1 packets${dot}34 captured bytes")
    }
    $intervals = Wait-CaptureCombo 'Compared timeline intervals'
    $intervals.SetFocus()
    $intervals.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    $interval = Wait-Until 'an interval with one packet on the Before side is selectable' {
        Find-Element '+0.786432 to +1.048576 s' ([System.Windows.Automation.ControlType]::ListItem)
    }
    $interval.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the timeline selected the requested interval' {
        Find-Element "Before interval${dot}1 packets${dot}38 captured bytes"
    }
    Click 'Compare selected interval'
    $null = Wait-Until 'the comparison counts only packets within the selected interval' {
        (Find-Element "Comparing elapsed interval${dot}+0.786432 to +1.048576 s") -and
        (Find-Element "Capture change${dot}-1 packets${dot}-38 captured bytes${dot}+0 truncated${dot}-38 original bytes") -and
        (Find-Element 'Average rates over the selected elapsed interval') -and
        (Find-Element 'IP conversation changes 1')
    }
    $scopedBase = Join-Path $State 'elapsed comparison'
    Save-PacketComparison $scopedBase -Json
    $scopedPath = "$scopedBase.json"
    $null = Wait-Until 'the elapsed comparison export was published' { [IO.File]::Exists($scopedPath) }
    $cliScopedPath = Join-Path $State 'elapsed cli.json'
    $null = & $Cli compare-packet-captures $conversationCapture $slowerCapture --elapsed-ns '786432000:1048576000' --output-file $cliScopedPath
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($scopedPath)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliScopedPath))) {
        throw 'The elapsed comparison export differs from the CLI'
    }
    Set-Field 'Filter conversations' '192.0.2.1'
    $row = Wait-Until 'the scoped conversation can be selected before swapping' {
        Find-Element "192.0.2.1 $bothDirections 192.0.2.2" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $parked = "$slowerCapture.swap-test"
    [IO.File]::Move($slowerCapture, $parked)
    try {
        Click 'Swap captures'
        $null = Wait-Until 'a failed elapsed rescan leaves the displayed order intact' {
            (Find-Element "Before${dot}IP conversations.pcap${dot}PCAP") -and
                (Find-Element "Capture change${dot}-1 packets${dot}-38 captured bytes${dot}+0 truncated${dot}-38 original bytes") -and
                (Get-NativeTextLabels | Where-Object { $_ -like 'Scanning the before capture: Opening the capture file*' })
        }
    } finally {
        [IO.File]::Move($parked, $slowerCapture)
    }
    Click 'Swap captures'
    $null = Wait-Until 'swapping preserves the elapsed interval and flips the difference' {
        (Find-Element "Before${dot}IP conversations spaced out.pcap${dot}PCAP") -and
            (Find-Element "After${dot}IP conversations.pcap${dot}PCAP") -and
            (Find-Element "Comparing elapsed interval${dot}+0.786432 to +1.048576 s") -and
            (Find-Element "Capture change${dot}+1 packets${dot}+38 captured bytes${dot}+0 truncated${dot}+38 original bytes")
    }
    $null = Wait-Until 'the conversation filter is retained after swapping' { Find-Element 'Matching conversations 1 of 1' }
    $selectedFilterPath = $conversationCapture + '.filter'
    [IO.File]::Delete($selectedFilterPath)
    Click 'Open conversation in Wireshark'
    $null = Wait-Until 'the selected conversation and elapsed filter still target their original file' {
        $expected = "($ipv4Filter) && " +
            '(frame.time >= "1970-01-01T00:00:01.786432000Z" && frame.time < "1970-01-01T00:00:02.048576000Z")'
        (Test-ViewerMarker $selectedFilterPath $expected)
    }
    $swappedBase = Join-Path $State 'swapped elapsed comparison'
    Save-PacketComparison $swappedBase -Json
    $null = Wait-Until 'the swapped elapsed report was saved' { [IO.File]::Exists("$swappedBase.json") }
    $cliSwappedPath = Join-Path $State 'swapped elapsed CLI.json'
    $null = & $Cli compare-packet-captures $slowerCapture $conversationCapture --elapsed-ns '786432000:1048576000' --output-file $cliSwappedPath
    if ($LASTEXITCODE -ne 0 -or [IO.File]::ReadAllText("$swappedBase.json") -cne [IO.File]::ReadAllText($cliSwappedPath)) {
        throw 'The swapped elapsed report differs from reversed CLI inputs'
    }
    Click 'Swap captures'
    $null = Wait-Until 'swapping again restores the elapsed comparison' {
        Find-Element "Capture change${dot}-1 packets${dot}-38 captured bytes${dot}+0 truncated${dot}-38 original bytes"
    }
    Set-Field 'Filter conversations' ''
    Click 'Compare whole captures'
    $null = Wait-Until 'the full comparison returns without choosing the files again' {
        (Find-Element 'IP conversation changes 3') -and !(Find-Element 'Compare whole captures' $button)
    }
    Select-NativeComboItem 'Compared timeline range end' '+3.145728 s' -Close
    $beforeRangeStart = Format-PacketTime 17864320
    $beforeRangeEnd = Format-PacketTime 41457280
    $filterPath = $conversationCapture + '.filter'
    if ([IO.File]::Exists($filterPath)) { Remove-Item -LiteralPath $filterPath }
    $scroll = @{ scroll = $null }
    $openRange = Wait-Until 'the exact elapsed range is rendered and can be opened' {
        if (!(Find-Element "Before local time${dot}$beforeRangeStart to before $beforeRangeEnd") -or
            !(Find-Element "Before interval${dot}3 packets${dot}106 captured bytes") -or
            !(Find-Element "After interval${dot}1 packets${dot}38 captured bytes")) { return }
        $open = Find-Element 'Open Before interval in Wireshark' $button
        if (!$open -or !$open.Current.IsEnabled) { return }
        if ($open.Current.IsOffscreen) { Move-NativeControlIntoView $open $scroll }
        else { $open }
    }
    Invoke-Button $openRange
    $expectedRangeFilter = 'frame.time >= "1970-01-01T00:00:01.786432000Z" && frame.time < "1970-01-01T00:00:04.145728000Z"'
    try {
        $null = Wait-Until 'Wireshark receives the whole elapsed range on the Before clock' {
            Test-ViewerMarker $filterPath $expectedRangeFilter
        }
    } catch {
        $received = Get-Content -LiteralPath $filterPath -Raw -ErrorAction SilentlyContinue
        throw "$($_.Exception.Message). Received filter: '$received'."
    }
    $beforeExcerpt = Join-Path $State 'before range.pcap'
    Save-CaptureExcerpt ('Save Before excerpt' + [char]0x2026) $beforeExcerpt
    $cliExcerpt = Join-Path $State 'before range cli.pcap'
    $null = & $Cli clip-packet-capture $conversationCapture --elapsed-ns '786432000:3145728000' --output-file $cliExcerpt
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($beforeExcerpt)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliExcerpt))) {
        throw 'The saved Before excerpt differs from the CLI'
    }
    $paired = Save-PairedExcerpts ('Save both interval excerpts' + [char]0x2026) 'paired interval output'
    $expectedAfter = Join-Path $State 'after range cli.pcap'
    $null = & $Cli clip-packet-capture $slowerCapture --elapsed-ns '786432000:3145728000' --output-file $expectedAfter
    if ($LASTEXITCODE -ne 0 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $paired 'before.pcap'))) -cne
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($beforeExcerpt)) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $paired 'after.pcap'))) -cne
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($expectedAfter))) {
        throw 'The paired timeline export did not preserve each capture and elapsed interval'
    }
    Click 'Compare selected interval'
    $null = Wait-Until 'the report compares the complete selected range' {
        (Find-Element "Comparing elapsed interval${dot}+0.786432 to +3.145728 s") -and
        (Find-Element "Capture change${dot}-2 packets${dot}-68 captured bytes${dot}+0 truncated${dot}-68 original bytes") -and
        (Find-Element 'IP conversation changes 1') -and
        (Find-Element "2001:db8::1 $bothDirections 2001:db8::2")
    }
    $row = Wait-Until 'the scoped IPv6 conversation can be selected for saving' {
        Find-Element "2001:db8::1 $bothDirections 2001:db8::2" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $conversationExcerpt = Join-Path $State 'before scoped ipv6.pcap'
    Save-CaptureExcerpt ('Save conversation excerpt' + [char]0x2026) $conversationExcerpt
    $cliConversation = Join-Path $State 'before scoped ipv6 cli.pcap'
    $result = & $Cli clip-packet-capture $conversationCapture --ip-pair '2001:db8::1,2001:db8::2' --elapsed-ns '786432000:3145728000' --output-file $cliConversation | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $result.result.packets -ne 1 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($conversationExcerpt)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliConversation))) {
        throw 'The saved conversation excerpt differs from the scoped CLI selection'
    }
    $rangeBase = Join-Path $State 'elapsed range comparison'
    Save-PacketComparison $rangeBase -Json
    $rangePath = "$rangeBase.json"
    $null = Wait-Until 'the range export was published' { [IO.File]::Exists($rangePath) }
    $cliRangePath = Join-Path $State 'elapsed range cli.json'
    $null = & $Cli compare-packet-captures $conversationCapture $slowerCapture --elapsed-ns '786432000:3145728000' --output-file $cliRangePath
    if ($LASTEXITCODE -ne 0 -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($rangePath)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliRangePath))) {
        throw 'The elapsed range export differs from the CLI'
    }
    Click 'Compare whole captures'
    Click 'Back to capture'
    Select-Capture $partialCapture $compareCaptureLabel 'Choose after packet capture'
    $null = Wait-Until 'partial comparison preserves the issue and withholds capture deltas' {
        (Find-Element "After${dot}incomplete capture.pcapng${dot}PCAPNG") -and
        (Find-Element "Partial scan${dot}Incomplete or invalid PCAPNG block length") -and
        (Find-Element 'Capture deltas unavailable for a partial scan') -and
        (Find-Element "After average${dot}Unavailable") -and
        (Find-Element "After${dot}Pair coverage unavailable")
    }
    Click 'Back to capture'
    Select-Capture $protocolCapture
    $null = Wait-Until 'the standalone protocol fixture opens' { Test-CaptureFile $protocolCapture }
    $expander = Open-PacketSection 'packet-ip-protocols'
    $null = Wait-Until 'protocol totals and TCP flag coverage are visible' {
        (Find-Element "TCP${dot}5 packets${dot}200 captured bytes") -and
        (Find-Element "UDP${dot}1 packets${dot}28 captured bytes") -and
        (Find-Element "ICMPv6${dot}1 packets${dot}48 captured bytes") -and
        (Find-Element "Unclassified packets 1${dot}Unresolved IP protocols 1${dot}Fragmented IP packets 1") -and
        (Find-Element 'TCP flags available on 4 of 5 TCP packets') -and
        (Find-Element "SYN without ACK 1${dot}SYN-ACK 1${dot}RST 1${dot}FIN 1")
    }
    $summary = & $Cli inspect-packet-capture $protocolCapture | ConvertFrom-Json
    $protocols = $summary.ip_protocols
    if ($LASTEXITCODE -ne 0 -or !$summary.complete -or $protocols.by_number.'6'.packets -ne 5 -or
        $protocols.by_number.'17'.captured_bytes -ne 28 -or $protocols.by_number.'58'.captured_bytes -ne 48 -or
        $protocols.unclassified_packets -ne 1 -or $protocols.unresolved_protocol_packets -ne 1 -or
        $protocols.fragmented_packets -ne 1 -or $protocols.tcp_flags.decoded_headers -ne 4 -or
        $protocols.tcp_flags.syn_without_ack -ne 1 -or $protocols.tcp_flags.syn_ack -ne 1 -or
        $protocols.tcp_flags.rst -ne 1 -or $protocols.tcp_flags.fin -ne 1) {
        throw 'The CLI protocol report differs from the capture panel'
    }
    $expander.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    $expander = Open-PacketSection 'packet-transport-conversations'
    $null = Wait-Until 'TCP and UDP port pairs are displayed separately with directional totals' {
        (Find-Element "TCP${dot}192.0.2.1:49152 $bothDirections 192.0.2.2:443") -and
        (Find-Element "UDP${dot}192.0.2.1:49152 $bothDirections 192.0.2.2:443") -and
        (Find-Element "Tracked transport pairs 2${dot}TCP or UDP packets without ports 1") -and
        (Find-Element "Packets 4${dot}Captured bytes 160") -and
        (Find-Element "Left to right 3 packets, 120 bytes${dot}Right to left 1 packets, 40 bytes")
    }
    $transport = $summary.transport_conversations
    $tcp = $transport.top[0]
    $udp = $transport.top[1]
    if ($transport.tracked_pairs -ne 2 -or $transport.packets_without_ports -ne 1 -or
        $transport.untracked_packets -ne 0 -or $tcp.protocol -ne 6 -or $udp.protocol -ne 17 -or
        $tcp.a -cne '192.0.2.1:49152' -or $tcp.b -cne '192.0.2.2:443' -or
        $udp.a -cne $tcp.a -or $udp.b -cne $tcp.b -or
        $tcp.a_to_b.packets -ne 3 -or $tcp.a_to_b.captured_bytes -ne 120 -or
        $tcp.b_to_a.packets -ne 1 -or $tcp.b_to_a.captured_bytes -ne 40 -or
        $udp.a_to_b.captured_bytes -ne 28 -or $udp.b_to_a.packets -ne 0) {
        throw 'The CLI transport report differs from the capture panel'
    }
    $null = Wait-Until 'launching a transport pair requires a selection' {
        $open = Find-Element 'Open port pair in Wireshark' $button
        $open -and !$open.Current.IsEnabled
    }
    $transportFilterPath = $protocolCapture + '.filter'
    foreach ($kind in @('TCP', 'UDP')) {
        $protocolField = $kind.ToLowerInvariant()
        $expected = ('frame.protocols matches "^(?:(?!ip:|ipv6:)[^:]+:)*ip:{0}(?::|$)" && ' +
            '((ip.src#1 == 192.0.2.1 && {0}.srcport#1 == 49152 && ip.dst#1 == 192.0.2.2 && {0}.dstport#1 == 443) || ' +
            '(ip.src#1 == 192.0.2.2 && {0}.srcport#1 == 443 && ip.dst#1 == 192.0.2.1 && {0}.dstport#1 == 49152))') -f $protocolField
        if ($kind -ceq 'TCP') { $tcpPortFilter = $expected }
        $row = Wait-Until "the $kind port pair can be selected" {
            Find-Element "$kind${dot}192.0.2.1:49152 $bothDirections 192.0.2.2:443" ([System.Windows.Automation.ControlType]::ListItem)
        }
        $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
        Click 'Open port pair in Wireshark'
        $null = Wait-Until "Wireshark receives the original file and exact $kind port filter" {
            (Test-ViewerMarker $transportFilterPath $expected)
        }
    }
    $scopeLabel = "Limit port pair to timeline interval${dot}+0.000 to +0.131072 s"
    (Wait-CheckBox $scopeLabel ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox $scopeLabel ([System.Windows.Automation.ToggleState]::On)
    Click 'Open port pair in Wireshark'
    $limited = "($expected) && " +
        '(frame.time >= "1970-01-01T00:00:00.917504000Z" && frame.time < "1970-01-01T00:00:01.048576000Z")'
    $null = Wait-Until 'the standalone UDP pair can open with the timeline interval' {
        Test-ViewerMarker $transportFilterPath $limited
    }
    (Wait-CheckBox $scopeLabel ([System.Windows.Automation.ToggleState]::On)).Toggle()
    $null = Wait-CheckBox $scopeLabel ([System.Windows.Automation.ToggleState]::Off)
    $udpExcerpt = Join-Path $State 'selected UDP pair.pcap'
    Save-CaptureExcerpt ('Save port pair excerpt' + [char]0x2026) $udpExcerpt
    $report = & $Cli inspect-packet-capture $udpExcerpt | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$report.complete -or $report.packets -ne 1 -or
        $report.transport_conversations.top[0].protocol -ne 17 -or
        $report.transport_conversations.top[0].a -cne '192.0.2.1:49152') {
        throw 'The standalone excerpt did not preserve just the selected UDP pair'
    }
    $expander.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    Select-Capture $olderCapture $compareCaptureLabel 'Choose after packet capture'
    $expander = Open-PacketSection 'comparison-ip-protocols'
    $right = [char]0x2192
    $null = Wait-Until 'the comparison shows observed protocol changes and incomplete TCP header coverage' {
        (Find-Element "TCP${dot}5 $right 0 packets${dot}200 $right 0 captured bytes${dot}Change -5 packets, -200 bytes") -and
        (Find-Element "Unresolved IP protocols 1${dot}Fragmented IP packets 1") -and
        (Find-Element "TCP headers decoded${dot}Before 4 of 5${dot}After 0 of 0") -and
        (Find-Element "RST${dot}Before 1${dot}After 0") -and
        (Find-Element 'TCP flag deltas unavailable for this coverage')
    }
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $bounds = $root.Current.BoundingRectangle
    $resize = $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $resize.Resize($bounds.Width, [Math]::Round(280 * $scale))
    $scroll = Wait-Until 'the comparison summary can scroll' {
        $combo = Find-Element 'Conversation type' ([System.Windows.Automation.ControlType]::ComboBox)
        if ($combo) { Find-NativeVerticalScroll $combo }
    }
    $scroll.SetScrollPercent(-1, 100)
    Select-ComparisonConversationType 'TCP and UDP ports'
    $null = Wait-Until 'the transport comparison reports both pairs and their coverage' {
        (Find-Element 'TCP and UDP conversation changes 2') -and
        (Find-Element "TCP/UDP packets without ports 1${dot}Untracked TCP/UDP packets 0") -and
        (Find-Element "Before${dot}Left to right 3 packets, 120 bytes${dot}Right to left 1 packets, 40 bytes") -and
        (Find-Element "Change${dot}Unavailable")
    }
    $resize.Resize($bounds.Width, $bounds.Height)
    $row = Wait-Until 'the compared TCP pair can be selected' {
        Find-Element "TCP${dot}192.0.2.1:49152 $bothDirections 192.0.2.2:443" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Click 'Open conversation in Wireshark'
    $null = Wait-Until 'the After capture opens with the exact TCP pair filter' {
        $filterPath = $olderCapture + '.filter'
        (Test-ViewerMarker $filterPath $tcpPortFilter)
    }
    Select-ComparisonCaptureSide 'Before capture'
    Click 'Open conversation in Wireshark'
    $null = Wait-Until 'the Before capture opens with the same TCP pair filter' {
        (Test-ViewerMarker $transportFilterPath $tcpPortFilter)
    }
    Open-BothInWireshark $openBoth $protocolCapture $tcpPortFilter $olderCapture $tcpPortFilter
    Click 'Back to capture'
    Select-Capture $manyIpCapture
    $null = Wait-Until 'the many-IP capture is loaded' { Test-CaptureFile $manyIpCapture }
    $null = Open-PacketSection 'packet-ip-conversations'
    $null = Wait-Until 'standalone IP results have more than one page' {
        (Find-Element 'Page 1 of 2') -and (Find-Element 'Next IP page' $button)
    }
    Set-Field 'Filter IP conversations' '192.0.2.16/32'
    $row = Wait-Until 'standalone IP filtering finds a pair outside the top ten' {
        if (Find-Element 'Matching IP pairs 1 of 15') {
            Find-Element "192.0.2.1 $bothDirections 192.0.2.16" ([System.Windows.Automation.ControlType]::ListItem)
        }
    }
    $conversationMatches = & $Cli inspect-packet-capture $manyIpCapture --filter-conversations '192.0.2.16/32' | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $conversationMatches.conversation_results.ip.Count -ne 1 -or
        $conversationMatches.conversation_results.ip[0].b -cne '192.0.2.16') {
        throw 'The CLI and standalone IP search differ'
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $quietPair = Join-Path $State 'quiet IP pair.pcap'
    Save-CaptureExcerpt ('Save conversation excerpt' + [char]0x2026) $quietPair
    $report = & $Cli inspect-packet-capture $quietPair | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $report.packets -ne 1 -or $report.ip_conversations.top[0].b -cne '192.0.2.16') {
        throw 'The selected lower-ranked IP pair did not export correctly'
    }
    Click 'Clear IP filter'
    $null = Wait-Until 'clearing the standalone IP filter restores page one' {
        (Find-Element 'Page 1 of 2') -and !(Find-Element 'Matching IP pairs 1 of 15')
    }
    Select-Capture $manyPortsCapture
    $null = Wait-Until 'the many-port capture is loaded' { Test-CaptureFile $manyPortsCapture }
    $null = Open-PacketSection 'packet-transport-conversations'
    Click 'Next port pair page'
    $row = Wait-Until 'the second standalone port page displays lower-ranked results' {
        if (Find-Element 'Page 2 of 2') {
            Find-Element "UDP${dot}192.0.2.1:50011 $bothDirections 192.0.2.2:443" ([System.Windows.Automation.ControlType]::ListItem)
        }
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Set-Field 'Filter port pairs' 'UDP 192.0.2.0/24 :50015'
    $row = Wait-Until 'a standalone port filter clears the old selection and searches every page' {
        $open = Find-Element 'Open port pair in Wireshark' $button
        if ($open -and !$open.Current.IsEnabled -and (Find-Element 'Matching port pairs 1 of 15')) {
            Find-Element "UDP${dot}192.0.2.1:50015 $bothDirections 192.0.2.2:443" ([System.Windows.Automation.ControlType]::ListItem)
        }
    }
    $conversationMatches = & $Cli inspect-packet-capture $manyPortsCapture --filter-conversations 'UDP 192.0.2.0/24 :50015' | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $conversationMatches.conversation_results.transport.Count -ne 1 -or
        $conversationMatches.conversation_results.transport[0].a -cne '192.0.2.1:50015' -or
        $conversationMatches.conversation_results.ip.Count -ne 0) {
        throw 'The CLI and standalone port search differ'
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Click 'Open port pair in Wireshark'
    $expected = Udp-PortFilter 50015
    $null = Wait-Until 'Wireshark receives the lower-ranked standalone port pair' {
        $filterPath = $manyPortsCapture + '.filter'
        (Test-ViewerMarker $filterPath $expected)
    }
    Set-Field 'Filter port pairs' 'tcp 50015'
    $null = Wait-Until 'the standalone port view reports an empty filter result' {
        Find-Element 'No port pairs match the filter'
    }
    Click 'Clear port pair filter'
    $null = Wait-Until 'clearing the standalone port filter restores page one' {
        (Find-Element 'Page 1 of 2') -and !(Find-Element 'Clear port pair filter' $button)
    }
    Select-Capture $olderCapture $compareCaptureLabel 'Choose after packet capture'
    Select-ComparisonConversationType 'TCP and UDP ports'
    $null = Wait-Until 'the unfiltered transport comparison spans two pages' {
        (Find-Element 'TCP and UDP conversation changes 15') -and (Find-Element 'Page 1 of 2')
    }
    Set-Field 'Filter conversations' 'UDP 192.0.2.0/24 :50015'
    $row = Wait-Until 'the filter finds a pair that was off the first page' {
        if ((Find-Element 'Matching conversations 1 of 15') -and !(Find-Element 'Page 1 of 2')) {
            Find-Element "UDP${dot}192.0.2.1:50015 $bothDirections 192.0.2.2:443" ([System.Windows.Automation.ControlType]::ListItem)
        }
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Click 'Open conversation in Wireshark'
    $expected = Udp-PortFilter 50015
    $null = Wait-Until 'Wireshark opens the filtered transport pair' {
        $filterPath = $olderCapture + '.filter'
        (Test-ViewerMarker $filterPath $expected)
    }
    $elapsedLabel = "Limit to elapsed interval${dot}+0.000 to +0.262144 s"
    (Wait-CheckBox $elapsedLabel ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox $elapsedLabel ([System.Windows.Automation.ToggleState]::On)
    Click 'Open conversation in Wireshark'
    $limited = "($expected) && " +
        '(frame.time >= "1970-01-01T00:00:01.000000000Z" && frame.time < "1970-01-01T00:00:01.262144000Z")'
    $null = Wait-Until 'Wireshark receives the filtered UDP pair and its elapsed bounds' {
        Test-ViewerMarker ($olderCapture + '.filter') $limited
    }
    Set-Field 'Filter conversations' 'udp 50014'
    $null = Wait-Until 'a new filter clears selection even when it finds one row again' {
        $open = Find-Element 'Open conversation in Wireshark' $button
        (Find-Element "UDP${dot}192.0.2.1:50014 $bothDirections 192.0.2.2:443") -and $open -and !$open.Current.IsEnabled
    }
    Set-Field 'Filter conversations' 'tcp 50014'
    $null = Wait-Until 'an unmatched filter explains the empty list' {
        (Find-Element 'Matching conversations 0 of 15') -and (Find-Element 'No conversations match the filter')
    }
    Click 'Clear conversation filter'
    $null = Wait-Until 'clearing the filter restores the first page' {
        (Find-Element 'Page 1 of 2') -and !(Find-Element 'Clear conversation filter' $button)
    }
    Click 'Back to capture'
    Select-Capture $emptyCapture $compareCaptureLabel 'Choose after packet capture'
    $row = Wait-Until 'an IP pair is selectable with an untimed After capture' {
        Find-Element "192.0.2.1 $bothDirections 192.0.2.2" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $row.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    (Wait-CheckBox $elapsedLabel ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-Until 'elapsed filtering is unavailable for a capture without a timestamp origin' {
        $open = Find-Element 'Open conversation in Wireshark' $button
        $both = Find-Element $openBoth $button
        $saveBoth = Find-Element ('Save both conversation excerpts' + [char]0x2026) $button
        (Find-Element 'The selected capture has no timestamped records to align the interval.') -and
            $open -and !$open.Current.IsEnabled -and $both -and !$both.Current.IsEnabled -and
            $saveBoth -and !$saveBoth.Current.IsEnabled -and ![IO.File]::Exists($emptyCapture + '.filter')
    }
    (Wait-CheckBox $elapsedLabel ([System.Windows.Automation.ToggleState]::On)).Toggle()
    Click 'Open conversation in Wireshark'
    $null = Wait-Until 'clearing the interval allows the whole untimed capture to open again' {
        $filterPath = $emptyCapture + '.filter'
        (Test-ViewerMarker $filterPath $ipv4Filter)
    }
    Open-BothInWireshark $openBoth $manyPortsCapture $ipv4Filter $emptyCapture $ipv4Filter
    Click 'Back to capture'
    Click 'Return to diagnostics overview'
    Click 'CPU flame graph'
    $null = Wait-Until 'flame graph can open a saved artifact offline' {
        $openStacks = Find-Element 'Open folded stacks' $button
        $captureSsh = Find-Element 'Capture from SSH' $button
        $openStacks -and $openStacks.Current.IsEnabled -and $captureSsh -and !$captureSsh.Current.IsEnabled -and
            !(Find-Element 'Diagnostics overview panel')
    }
    Click 'Return to diagnostics overview'
    $null = Wait-Until 'returning from the flame graph restores the overview' { Find-Element 'Diagnostics overview panel' }
    Click 'Syscall trace viewer'
    $null = Wait-Until 'opening the offline syscall viewer dismisses the overview' {
        (Find-Element ('Open syscall trace' + [char]0x2026) $button) -and !(Find-Element 'Diagnostics overview panel')
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Run-Palette 'Diagnostics overview'
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    $sshProfile = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
    $null = Wait-Until 'overview updates to the authenticated SSH endpoint' {
        Find-Element "SSH pane${dot}$($sshProfile.user)@$($sshProfile.host):$($sshProfile.port)"
    }
    Click 'Linux performance triage'
    $null = Wait-Until 'triage offers a separately reviewed run on the selected pane' {
        (Find-Element 'Review selected SSH pane' $button) -and !(Find-Element 'Diagnostics overview panel')
    }
    Click 'Return to diagnostics overview'
    Click 'Packet capture'
    $null = Wait-Until 'default route populated before a manual list request' {
        $device = Find-Element 'Linux network interface' $edit
        $device -and $device.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'eth0' -and
            (Find-Element "Suggested${dot}eth0${dot}default route")
    }
    $catalog = Control @('list-packet-interfaces','--pane',"$remote")
    if (($catalog.interfaces.name -join ',') -cne 'eth0,any,lo' -or $catalog.truncated) {
        throw 'The CLI interface list did not match the reviewed SSH pane'
    }
    $combo = [System.Windows.Automation.ControlType]::ComboBox
    $null = Wait-Until 'capture interface picker loaded' { Find-Element 'Capture interfaces' $combo }
    if ([IO.File]::Exists($startMarker)) { throw 'Interface discovery started a capture' }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'the SSH interface list is unavailable from PowerShell' {
        $listButton = Find-Element 'List capture interfaces' $button
        $listButton -and !$listButton.Current.IsEnabled -and !(Find-Element 'Capture interfaces' $combo)
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    Select-NativeComboItem 'Capture interfaces' "lo${dot}[Up, Running, Loopback]"
    $null = Wait-Until 'selecting a device fills the editable interface field' {
        $field = Find-Element 'Linux network interface' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'lo'
    }
    Set-Field 'Maximum capture size in MiB' '1'
    Set-Field 'Packet limit (optional)' '1'
    $ram = Wait-Until 'RAM scratch option' { Find-Element 'Use RAM-backed scratch storage' $check }
    $ram.GetCurrentPattern($toggle).Toggle()
    $null = Wait-Until 'RAM mode selects the default tmpfs path' { Find-Element 'Default scratch directory /dev/shm' }
    Click 'Review packet capture'
    $null = Wait-Until 'verified tmpfs and packet budget shown' {
        (Find-Element '/dev/shm (tmpfs)') -and (Find-Element "15 seconds${dot}1 MiB${dot}Packet ceiling 1")
    }
    if ([IO.File]::Exists($startMarker)) { throw 'Review started a packet capture' }

    Set-Field 'Capture filter (optional)' 'udp and dst port 4321'
    $null = Wait-Until 'editing options invalidates the earlier review' { !(Find-Element $saveLabel $button) }
    Set-Field 'Packet limit (optional)' '3'
    Set-Field 'Rolling capture files (optional)' '2'
    Click 'Review packet capture'
    $null = Wait-Until 'BPF filter and rolling limits are visible in the review' {
        (Find-Element 'tcpdump ["-i","lo","-nn","-p","-s","192","-c","3","-w","-","--","udp and dst port 4321"]') -and
            (Find-Element "Keep up to 2 files${dot}524288 bytes per file. The oldest file is replaced when the buffer fills.")
    }

    $settingsFile = Join-Path $State 'packet capture settings.json'
    $null = Open-PacketSection 'packet-capture-settings'
    Click ('Save settings' + [char]0x2026)
    $dialog = Wait-Until 'owned packet settings save dialog' { Find-OwnedDialog 'Save packet capture settings' }
    $null = Wait-Until 'enter the settings destination' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $settingsFile, 'packet-capture-settings.json')
    }
    $null = Wait-Until 'save packet capture settings' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the saved capture settings and enabled inputs' {
        $field = Find-Element 'Capture filter (optional)' $edit
        [IO.File]::Exists($settingsFile) -and $field -and $field.Current.IsEnabled
    }
    $settings = [IO.File]::ReadAllText($settingsFile) | ConvertFrom-Json
    if ($settings.schema_version -ne 1 -or $settings.options.interface -cne 'lo' -or
        $settings.options.filter -cne 'udp and dst port 4321' -or $settings.options.snap_length -ne 192 -or
        $settings.options.seconds -ne 15 -or $settings.options.max_mib -ne 1 -or
        $settings.options.packet_limit -ne 3 -or $settings.options.rotate_files -ne 2 -or
        !$settings.options.require_tmpfs -or $settings.options.scratch_directory -cne '/dev/shm' -or
        @($settings.PSObject.Properties.Name).Count -ne 2) {
        throw 'The packet settings file changed the reviewed inputs or contained execution scope'
    }
    $cliSettings = Join-Path $State 'scripted capture settings.json'
    $created = & $Cli save-packet-capture-settings --interface lo --filter 'udp and dst port 4321' `
        --snap-length 192 --seconds 15 --max-mib 1 --packet-limit 3 --rotate-files 2 --tmpfs `
        --output-file $cliSettings | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$created.ok -or ![IO.File]::Exists($cliSettings) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliSettings)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($settingsFile))) {
        throw 'The CLI-generated capture settings differ from the Windows export'
    }

    Set-Field 'Capture filter (optional)' 'udp and dst port 1234'
    Set-Field 'Duration in seconds' '10'
    Click 'Review packet capture'
    $null = Wait-Until 'changed inputs have their own review' {
        Find-Element 'tcpdump ["-i","lo","-nn","-p","-s","192","-c","3","-w","-","--","udp and dst port 1234"]'
    }
    Select-Capture $cliSettings ('Load settings' + [char]0x2026) 'Open packet capture settings'
    $null = Wait-Until 'loading restores the original filter and clears the previous review' {
        $field = Find-Element 'Capture filter (optional)' $edit
        $duration = Find-Element 'Duration in seconds' $edit
        $field -and $field.Current.IsEnabled -and
            $field.GetCurrentPattern($value).Current.Value -ceq 'udp and dst port 4321' -and
            $duration -and $duration.GetCurrentPattern($value).Current.Value -ceq '15' -and
            !(Find-Element $saveLabel $button)
    }
    $plan = (Control @('preview-packet-capture','--pane',"$remote",'--settings',$settingsFile)).plan
    if (@($plan.options.PSObject.Properties.Name).Count -ne @($settings.options.PSObject.Properties.Name).Count) {
        throw 'The CLI preview returned a different set of capture options'
    }
    foreach ($property in $settings.options.PSObject.Properties) {
        $preview = $plan.options.PSObject.Properties[$property.Name]
        if ($null -eq $preview -or $preview.Value -cne $property.Value) {
            throw "The CLI preview differs from the exported packet setting $($property.Name)"
        }
    }
    if ([IO.File]::Exists($startMarker)) { throw 'Loading or reviewing settings started a capture' }
    # A new review replaces the scroller so the user sees the target.
    # Resolve the active expander instead of calling the retired UIA peer.
    $settingsSection = Wait-PacketSection 'packet-capture-settings'
    $settingsSection.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse()
    Click 'Review packet capture'
    $null = Wait-Until 'the reloaded packet settings receive a fresh review' {
        Find-Element 'tcpdump ["-i","lo","-nn","-p","-s","192","-c","3","-w","-","--","udp and dst port 4321"]'
    }
    $null = Wait-CheckBox $autoReport Off

    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'the other pane cannot start the reviewed capture' {
        $save = Find-Element $saveLabel $button
        $save -and !$save.Current.IsEnabled
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    Click $saveLabel
    $dialog = Wait-Until 'owned capture save dialog' { Find-OwnedDialog 'Save packet capture' }
    if ([IO.File]::Exists($startMarker)) { throw 'Capture started before a destination was chosen' }
    $null = Wait-Until 'enter the capture path' { [FixtureDialog]::SetTimestampedFilename($dialog, $destination, 'packet-capture.pcap') }
    $null = Wait-Until 'save the capture path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'tcpdump is running on the reviewed SSH pane' { [IO.File]::Exists($startMarker) }
    $null = Wait-Until 'progress and Stop stay on screen during capture' {
        (Find-Element 'Stop and save' $button -Visible) -and
            (Find-VisibleProgressBar 'Packet capture progress') -and (Find-CaptureClock 15)
    }
    Click 'Return to diagnostics overview'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'overview follows the active local pane while the capture runs' {
        (Find-Element 'Diagnostics overview panel') -and
            (Find-Element 'Select a connected Linux SSH pane to run diagnostics.') -and
            (Find-Element 'Open Packet capture activity' $button) -and
            (Find-Element "$($sshProfile.user)@$($sshProfile.host):$($sshProfile.port)") -and
            (Find-Element 'Running')
    }
    Click 'Open Packet capture activity'
    Click 'Stop and save'
    $null = Wait-Until 'verified capture published on Windows' {
        (Find-Element 'Saved packet capture') -and (Find-Element 'Packets dropped by kernel 0') -and
            (Find-Element "Stopped by request`nPackets retained 2${dot}64 bytes") -and
            (Find-Element "Rolling capture${dot}3 captured${dot}2 files kept${dot}1 overwritten") -and
            [IO.File]::Exists($destination)
    }
    if (Find-Element $repeatCompareLabel $button) {
        throw 'A standalone packet capture offered comparison with an unrelated original'
    }
    Assert-FreshRollingTimeline
    Set-Field 'Duration in seconds' '5'
    Click $reuseLabel
    Wait-ReusedSettings

    $null = Control @('close-pane','--pane',"$remote")
    Wait-Focus $local
    Click 'Return to diagnostics overview'
    Wait-DiagnosticArtifact 'Saved packet capture' $destination 'Stopped by request'
    $null = Wait-Until 'saved packet capture appears in recent files' {
        Find-Element ('Reopen ' + [IO.Path]::GetFileName($destination)) $button
    }
    Click 'Open Packet capture activity'
    $reportPath = $destination + '.json'
    if ([IO.File]::Exists($reportPath)) { throw 'A report was saved without opting in' }
    Click ('Save capture report' + [char]0x2026)
    $dialog = Wait-Until 'owned packet capture report picker' { Find-OwnedDialog 'Save packet capture report' }
    $null = Wait-Until 'accept the suggested packet capture report location' {
        [FixtureDialog]::SetFilename($dialog, $reportPath, [IO.Path]::GetFileName($reportPath))
    }
    $null = Wait-Until 'save the packet capture report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the capture report is saved after closing SSH' {
        [IO.File]::Exists($reportPath) -and (Find-Element 'Open in Wireshark' $button).Current.IsEnabled -and
            (Find-Element "Capture matches report${dot}64 bytes verified")
    }
    Click ('Save capture report' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save packet capture report'
    $nextReport = $destination + '-2.json'
    $null = Wait-Until 'another manual report suggests the next free filename' {
        [FixtureDialog]::SetFilename($dialog, $nextReport, [IO.Path]::GetFileName($nextReport))
    }
    $null = Wait-Until 'cancel the second manual report' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'the second report dialog closed' { !(Find-OwnedDialog 'Save packet capture report') }
    if ([IO.File]::Exists($nextReport)) { throw 'Cancelling created a second report' }
    $report = Read-LinkedCaptureReport $destination $reportPath $plan.host_key_fingerprint
    $reportSettings = Join-Path $State 'verified packet settings.json'
    $verified = & $Cli verify-packet-capture-report $destination $reportPath --save-settings $reportSettings | ConvertFrom-Json
    $details = $verified.result.details
    if ($LASTEXITCODE -ne 0 -or !$verified.ok -or $verified.result.sha256 -cne $report.sha256 -or $verified.result.bytes -ne 64 -or
        $details.file_name -cne $report.file_name -or $details.stop_reason -cne 'stopped' -or
        $null -eq $details.dropped_by_kernel -or $details.dropped_by_kernel -ne 0 -or
        $details.rotation.overwritten_files -ne 1 -or $details.reviewed.host_key_fingerprint -cne $plan.host_key_fingerprint -or
        $details.reviewed.options.snap_length -ne 192 -or $details.reviewed.options.filter -cne 'udp and dst port 4321') {
        throw 'The CLI did not verify the Windows capture with the recorded report details'
    }
    if (![FixtureDialog]::SameFile($reportSettings, $verified.result.settings_path) -or
        [IO.File]::ReadAllText($reportSettings) -cne [IO.File]::ReadAllText($settingsFile)) {
        throw 'The verified packet report did not reproduce the original settings file'
    }
    Select-Capture $destination
    $null = Wait-Until 'the saved packet file reopens in offline inspection' {
        (Find-Element "PCAP${dot}64 bytes") -and !(Find-Element ('Save capture report' + [char]0x2026) $button) -and
            !(Find-Element $reuseLabel $button)
    }
    $reportName = [IO.Path]::GetFileName($reportPath)
    Select-CaptureReport $reportPath $reportName
    $null = Wait-Until 'the offline viewer verifies the matching report' {
        (Find-Element "Capture matches report${dot}64 bytes verified") -and
            (Find-Element 'Details from capture report') -and
            (Find-Element "Capture filter${dot}udp and dst port 4321") -and
            (Find-Element "Stopped by request${dot}2 packets saved")
    }
    Click $verifyReportLabel
    $dialog = Wait-Until 'owned packet capture verification picker to cancel' {
        Find-OwnedDialog 'Open packet capture report'
    }
    $null = Wait-Until 'cancel verification of a replacement packet report' {
        [FixtureDialog]::ClickButton($dialog, 2)
    }
    $null = Wait-Until 'cancelled verification keeps the verified report and its reuse action' {
        $verify = Find-Element $verifyReportLabel $button
        $reuse = Find-Element $reuseLabel $button
        !(Find-OwnedDialog 'Open packet capture report') -and
            $verify -and $verify.Current.IsEnabled -and $reuse -and $reuse.Current.IsEnabled -and
            (Find-Element "Capture matches report${dot}64 bytes verified") -and
            (Find-Element 'Details from capture report') -and
            (Find-Element "Capture filter${dot}udp and dst port 4321")
    }

    $mismatchPath = Join-Path $State 'packet report with a mismatched checksum.json'
    $mismatch = [IO.File]::ReadAllText($reportPath) | ConvertFrom-Json
    $mismatch.sha256 = '0' * 64
    $mismatch.reviewed.options.filter = 'udp and dst port 9999'
    [IO.File]::WriteAllText($mismatchPath, ($mismatch | ConvertTo-Json -Depth 8))
    Select-CaptureReport $mismatchPath $reportName
    $null = Wait-Until 'checksum failure retains the original report and its reuse action' {
        $reuse = Find-Element $reuseLabel $button
        $reuse -and $reuse.Current.IsEnabled -and
            (Find-Element 'File SHA-256 differs from the expected digest') -and
            (Find-Element "Capture matches report${dot}64 bytes verified") -and
            (Find-Element 'Details from capture report') -and
            (Find-Element "Capture filter${dot}udp and dst port 4321") -and
            !(Find-Element "Capture filter${dot}udp and dst port 9999")
    }
    Set-Field 'Capture filter (optional)' 'udp and dst port 2345'
    Click $reuseLabel
    Wait-ReusedSettings
    $review = Find-Element 'Review packet capture' $button
    if (!$review -or $review.Current.IsEnabled -or !(Find-Element 'Details from capture report')) {
        throw 'Offline reuse did not retain the report or required SSH review'
    }
    Select-Viewer
    if ([IO.File]::Exists($destination + '.opened')) { throw 'Selecting a viewer opened it without activation' }
    Click 'Open in Wireshark'
    $null = Wait-Until 'viewer receives the saved path and -r flag' {
        $opened = $destination + '.opened'
        (Test-ViewerMarker $opened '-r')
    }
    $other = Join-Path (Split-Path -Parent $destination) 'packet-report-empty.pcap'
    Write-CaptureFixture $other 1 @()
    Select-Capture $other
    $null = Wait-Until 'switching the capture clears the previous report details' {
        (Test-CaptureFile $other) -and
            (Find-Element "PCAP${dot}24 bytes") -and
            !(Find-Element 'Details from capture report') -and
            !(Find-Element "Capture matches report${dot}64 bytes verified") -and !(Find-Element $reuseLabel $button)
    }

    Select-Capture $destination
    $invalidReport = Join-Path $State 'invalid packet capture settings.json'
    $report.reviewed.options.seconds = 0
    [IO.File]::WriteAllText($invalidReport, ($report | ConvertTo-Json -Depth 8))
    Select-CaptureReport $invalidReport $reportName
    $null = Wait-Until 'the report with invalid settings still verifies the capture bytes' {
        (Find-Element "Capture matches report${dot}64 bytes verified") -and
            (Find-Element "Interface lo${dot}192-byte snap length${dot}0 seconds${dot}1 MiB")
    }
    Set-Field 'Duration in seconds' '5'
    Click $reuseLabel
    $null = Wait-Until 'invalid recorded options leave the editable draft intact' {
        (Find-Element 'Invalid recorded capture settings: Packet capture duration must be 1..=60 seconds') -and
            (Read-CaptureField 'Duration in seconds') -ceq '5'
    }
    Select-CaptureReport $reportPath $reportName
    Click $reuseLabel
    Wait-ReusedSettings
    $startStamp = [IO.File]::GetLastWriteTimeUtc($startMarker)
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'Packet capture'
    Set-Field 'Duration in seconds' '5'
    Click 'Review packet capture'
    $null = Wait-Until 'the edited draft has a different review' {
        (Find-Element "5 seconds${dot}1 MiB${dot}Packet ceiling 3") -and
            (Find-Element $saveLabel $button)
    }
    # Opting in belongs to this review, even when the next one reuses settings.
    (Wait-CheckBox $autoReport Off).Toggle()
    $null = Wait-CheckBox $autoReport On
    Click $reuseLabel
    Wait-ReusedSettings
    Click 'Review packet capture'
    $null = Wait-Until 'restored packet settings are reviewed on the new SSH connection' {
        (Find-Element 'tcpdump ["-i","lo","-nn","-p","-s","192","-c","3","-w","-","--","udp and dst port 4321"]') -and
            (Find-Element '/dev/shm (tmpfs)')
    }
    (Wait-CheckBox $autoReport Off).Toggle()
    $null = Wait-CheckBox $autoReport On
    $existingReport = $repeated + '.json'
    $repeatedReport = $repeated + '-2.json'
    [IO.File]::WriteAllText($existingReport, 'keep this report')
    Click $saveLabel
    $dialog = Wait-OwnedDialog 'Save packet capture'
    if ([IO.File]::GetLastWriteTimeUtc($startMarker) -ne $startStamp) {
        throw 'The repeated packet capture started before destination approval'
    }
    $null = Wait-Until 'enter the new capture path' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $repeated, 'packet-capture.pcap')
    }
    $null = Wait-Until 'save the new capture path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the repeated packet capture starts' {
        [IO.File]::GetLastWriteTimeUtc($startMarker) -gt $startStamp
    }
    Click 'Stop and save'
    $null = Wait-Until 'the repeated packet capture is saved' {
        (Find-Element 'Saved packet capture') -and [IO.File]::Exists($repeated) -and
            (Find-Element "Capture matches report${dot}64 bytes verified") -and
            (Find-Element $repeatCompareLabel $button)
    }
    Assert-FreshRollingTimeline
    if ([IO.File]::ReadAllText($existingReport) -cne 'keep this report') { throw 'Automatic report replaced an existing file' }
    $null = Read-LinkedCaptureReport $repeated $repeatedReport $plan.host_key_fingerprint

    $original = [IO.File]::ReadAllBytes($destination)
    $changed = [byte[]]$original.Clone()
    $changed[$changed.Length - 1] = [byte]($changed[$changed.Length - 1] -bxor 1)
    try {
        [IO.File]::WriteAllBytes($destination, $changed)
        Click $repeatCompareLabel
        $null = Wait-Until 'a size-preserving change to the original capture is rejected' {
            (Find-Element 'Opening the original capture: File SHA-256 differs from the expected digest') -and
                !(Find-Element 'Back to capture' $button)
        }
    } finally {
        [IO.File]::WriteAllBytes($destination, $original)
    }
    Click $repeatCompareLabel
    $null = Wait-Until 'the original and repeat are compared in capture order' {
        (Find-Element "Before${dot}reviewed capture.pcap${dot}PCAP") -and
            (Find-Element "After${dot}reused settings.pcap${dot}PCAP") -and
            (Find-Element 'Back to capture' $button)
    }
    Click 'Back to capture'
    $null = Wait-Until 'the repeated result and its report export remain available' {
        (Test-CaptureFile $repeated) -and (Find-Element $repeatCompareLabel $button) -and
            (Find-Element ('Save capture report' + [char]0x2026) $button)
    }
    Select-Capture $other
    $null = Wait-Until 'opening another capture clears the repeat link' {
        (Test-CaptureFile $other) -and !(Find-Element $repeatCompareLabel $button)
    }

    Click 'Return to diagnostics overview'
    $parkedExcerpt = "$pairedAfter.parked"
    [IO.File]::Move($pairedAfter, $parkedExcerpt)
    try {
        Click "Reopen $pairLabel"
        $null = Wait-Until 'a missing After excerpt leaves the previous capture selected' {
            $warning = Get-NativeTextLabels | Where-Object { $_ -like 'Opening the after capture:*' }
            $warning -and
                (Test-CaptureFile $other) -and !(Find-Element 'Back to capture' $button)
        }
    } finally {
        [IO.File]::Move($parkedExcerpt, $pairedAfter)
    }
    Click 'Return to diagnostics overview'
    Click "Reopen $pairLabel"
    $null = Wait-Until 'the pinned pair reopens in the correct order with the recorded counts' {
        (Find-Element "Before${dot}before.pcap${dot}PCAP") -and
            (Find-Element "After${dot}after.pcapng${dot}PCAPNG") -and
            (Find-Element "Capture change${dot}-3 packets${dot}-146 captured bytes${dot}+0 truncated${dot}-146 original bytes")
    }
    $null = Open-PacketSection 'comparison-packet-clip-history'
    $null = Wait-Until 'the reopened pair shows the original conversation filter' {
        Find-Element "Conversation${dot}192.0.2.1 $bothDirections 192.0.2.2"
    }
    $null = Open-PacketSection 'comparison-packet-timeline'
    $null = Wait-Until 'the exported pair retains its original clock even for the empty side' {
        $openBoth = Find-Element 'Open both intervals in Wireshark' $button
        (Find-Element 'Elapsed time from the recorded capture origins') -and
            (Find-Element "After${dot}0 of 0 packets timestamped") -and $openBoth -and $openBoth.Current.IsEnabled
    }
    $guiPairReport = Join-Path $State 'reopened packet pair'
    Save-PacketComparison $guiPairReport -Json
    $null = Wait-Until 'the reopened pair comparison report is saved' { [IO.File]::Exists("$guiPairReport.json") }
    $cliPairReport = Join-Path $State 'reopened packet pair CLI.json'
    $null = & $Cli compare-packet-excerpts (Split-Path -Parent $pairedBefore) --output-file $cliPairReport
    if ($LASTEXITCODE -ne 0 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes("$guiPairReport.json")) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliPairReport))) {
        throw 'The CLI and viewer disagree on the reopened packet pair'
    }
    Click 'Return to diagnostics overview'
    Invoke-ExcerptHistoryAction $pairLabel 'Open After capture'
    $null = Wait-Until 'the history menu can open the After excerpt by itself' {
        (Test-CaptureFile $pairedAfter) -and !(Find-Element 'Back to capture' $button)
    }

    Click 'Return to diagnostics overview'
    Invoke-ExcerptHistoryAction $pairLabel ('Save pair as ZIP' + [char]0x2026)
    $dialog = Wait-Until 'owned packet ZIP save dialog' { Find-OwnedDialog 'Save packet excerpt ZIP' }
    $sourcePair = Split-Path -Parent $pairedBefore
    $suggestedZip = [IO.Path]::GetFileName($sourcePair) + '.zip'
    $sharedArchive = Join-Path $State 'viewer shared pair.zip'
    $null = Wait-Until 'replace the suggested ZIP filename' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $sharedArchive, $suggestedZip) -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $sharedArchive)
    }
    $null = Wait-Until 'confirm ZIP export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the ZIP save dialog closes after submission' { !(Find-OwnedDialog 'Save packet excerpt ZIP') }
    try {
        $null = Wait-Until 'the ZIP export publishes the chosen file' { [IO.File]::Exists($sharedArchive) }
        $archiveStatusPrefix = "Saved packet excerpt ZIP${dot}"
        $null = Wait-Until 'the ZIP export announces the published file' {
            foreach ($label in Get-NativeTextLabels) {
                if ($label.StartsWith($archiveStatusPrefix, [StringComparison]::Ordinal) -and
                    [FixtureDialog]::SameFile($sharedArchive, $label.Substring($archiveStatusPrefix.Length))) {
                    return $true
                }
            }
        }
    } catch {
        $failure = $_
        $archives = Get-ChildItem -LiteralPath @($State, (Split-Path -Parent $sourcePair)) -File -Filter '*.zip'
        $labels = Get-NativeTextLabels | Where-Object { $_ -match 'ZIP|Reading|Verifying|Saving|changed|unavailable' }
        throw "$failure Observed archives [$($archives.FullName -join ', ')]. Diagnostic text [$($labels -join ' | ')]."
    }

    $received = Join-Path $State 'received packet pairs'
    $null = [IO.Directory]::CreateDirectory($received)
    $dialog = Open-PacketZip $sharedArchive
    $null = Wait-Until 'cancel ZIP import' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancelling import leaves the overview usable' {
        $open = Find-Element ('Open saved diagnostic' + [char]0x2026) $button
        $open -and $open.Current.IsEnabled -and !(Find-OwnedDialog 'Choose a folder for imported packet excerpts')
    }
    if (Get-ChildItem -LiteralPath $received -Force) { throw 'A cancelled import left files behind' }

    $dialog = Open-PacketZip $sharedArchive
    Select-DialogItem $dialog 'received packet pairs'
    $null = Wait-Until 'confirm ZIP extraction destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the imported ZIP opens as a mixed-format comparison' {
        (Find-Element "Before${dot}before.pcap${dot}PCAP") -and
            (Find-Element "After${dot}after.pcapng${dot}PCAPNG") -and
            (Find-Element 'Back to capture' $button)
    }
    $receivedPair = (Get-ChildItem -LiteralPath $received -Directory -Filter 'packet-excerpts-*').FullName
    if (!$receivedPair) { throw 'The ZIP import did not publish a pair' }
    foreach ($name in @('before.pcap', 'after.pcapng', 'w11term-packet-excerpts.json')) {
        $expected = [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $sourcePair $name)))
        if ($expected -cne [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $receivedPair $name)))) {
            throw "The native ZIP round trip changed $name"
        }
    }
    $receivedBefore = Join-Path $receivedPair 'before.pcap'
    $receivedAfter = Join-Path $receivedPair 'after.pcapng'
    $null = Wait-Until 'the imported files enter history as a pair in order' {
        $catalog = Read-AtomicFixtureJson $pairCatalogPath
        if (!$catalog) { return }
        $catalog.entries | Where-Object {
            $_.paths.Count -eq 2 -and
                [FixtureDialog]::SameFile($receivedBefore, $_.paths[0]) -and
                [FixtureDialog]::SameFile($receivedAfter, $_.paths[1])
        }
    }
    Click 'Back to capture'
    $null = Wait-Until 'the Before side now opens from the imported folder' { Test-CaptureFile $receivedBefore }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
