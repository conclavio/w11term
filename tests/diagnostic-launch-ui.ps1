[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$dot = ' ' + [char]0xb7 + ' '
$dropFixture = Join-Path $State 'diagnostic-drop.json'
$env:W11TERM_TEST_DIAGNOSTIC_DROP = $dropFixture
[IO.File]::WriteAllText($profiles, '{"startup_profile":"Startup shell","profiles":{"Startup shell":{"backend":"local","executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}}}')
[IO.File]::WriteAllText((Join-Path $State 'saved CPU.folded'), "worker;main 5`n")
[IO.File]::WriteAllText((Join-Path $State 'baseline CPU.folded'), "worker;main 5`n")
[IO.File]::WriteAllText((Join-Path $State 'candidate CPU.folded'), "worker;main 3`nworker;other 3`n")
[IO.File]::WriteAllText((Join-Path $State 'cancelled CPU.folded'), "worker;main 1`n")
[IO.File]::WriteAllText((Join-Path $State 'empty CPU.folded'), '')
$beforeCpu = Join-Path $State 'baseline CPU.folded'
$afterCpu = Join-Path $State 'candidate CPU.folded'
$beforeCpuReport = Join-Path $State 'baseline CPU report.json'
$afterCpuReport = Join-Path $State 'candidate CPU report.json'
$badCpuReport = Join-Path $State 'incorrect CPU report.json'
$differentCpuSampling = "Sampling settings differ${dot}frequency"
function Get-FixtureSha256([byte[]]$Bytes, [switch]$BadChecksum) {
    if ($BadChecksum) { return '0' * 64 }
    $hash = [Security.Cryptography.SHA256]::Create()
    try { [BitConverter]::ToString($hash.ComputeHash($Bytes)).Replace('-', '') }
    finally { $hash.Dispose() }
}

function Save-CpuReport([string]$ProfilePath, [string]$ReportPath, [int]$Samples, [int]$Stacks, [int]$Frequency, [switch]$BadChecksum) {
    $bytes = [IO.File]::ReadAllBytes($ProfilePath)
    $capture = @{
        schema_version = 1; kind = 'cpu-profile-capture'; samples = $Samples; distinct_stacks = $Stacks
        unresolved_frames = 0; stopped_by_user = $false
        folded = @{
            file_name = [IO.Path]::GetFileName($ProfilePath); bytes = $bytes.Length
            sha256 = Get-FixtureSha256 $bytes -BadChecksum:$BadChecksum
        }
        reviewed = @{
            host = 'lab.example'; user = 'user'; port = 22; host_key_fingerprint = 'SHA256:fixture'
            event = 'cpu-clock:u'; raw_perf_data_requested = $false
            target = @{
                mode = 'process'; process_name = 'worker'; process_start_ticks = 42
                options = @{ target_pid = 7; seconds = 2; frequency = $Frequency; call_graph = 'fp' }
            }
        }
    }
    [IO.File]::WriteAllText($ReportPath, ($capture | ConvertTo-Json -Depth 8))
}
Save-CpuReport $beforeCpu $beforeCpuReport 5 1 71
Save-CpuReport $afterCpu $afterCpuReport 6 2 79
Save-CpuReport $afterCpu $badCpuReport 6 2 83 -BadChecksum
[IO.File]::WriteAllText((Join-Path $State 'split trace.300'), "1700000000.001000 getpid() = 300`n")
[IO.File]::WriteAllText((Join-Path $State 'split trace.301'), "1700000000.002000 close(3) = 0`n")
$workingTrace = @'
1700000000.000000 execve("/bin/diag", ["diag"], NULL) = 0
1700000000.001000 openat(AT_FDCWD, "/tmp/settings", O_RDONLY) = 3</tmp/settings>
'@
$failingTrace = @'
1800000000.000000 execve("/bin/diag", ["diag"], NULL) = 0
1800000000.001000 openat(AT_FDCWD, "/tmp/settings", O_RDONLY) = -1 ENOENT (No such file or directory)
'@
[IO.File]::WriteAllText((Join-Path $State 'working trace.600'), $workingTrace + "`n")
[IO.File]::WriteAllText((Join-Path $State 'failing trace.700'), $failingTrace + "`n")
[IO.File]::WriteAllText((Join-Path $State 'working trace.601'), '1700000000.002000 execve("/bin/helper", ["helper"], NULL) = 0' + "`n")
[IO.File]::WriteAllText((Join-Path $State 'failing trace.701'), '1800000000.002000 execve("/bin/helper", ["helper"], NULL) = 0' + "`n")
$baselineTraceFile = Join-Path $State 'reported working.strace'
$comparisonTraceFile = Join-Path $State 'reported failing.strace'
[IO.File]::Copy((Join-Path $State 'working trace.600'), $baselineTraceFile)
[IO.File]::Copy((Join-Path $State 'failing trace.700'), $comparisonTraceFile)
$baselineReport = Join-Path $State 'working capture report.json'
$comparisonReport = Join-Path $State 'failing capture report.json'
$badReport = Join-Path $State 'wrong checksum report.json'
function Save-SyscallReport([string]$TracePath, [string]$ReportPath, [string]$Preset, [switch]$BadChecksum) {
    $bytes = [IO.File]::ReadAllBytes($TracePath)
    $digest = Get-FixtureSha256 $bytes -BadChecksum:$BadChecksum
    $filter = if ($Preset -ceq 'files') { '%file,%desc,%process' } else { 'all' }
    $capture = @{
        schema_version = 1; kind = 'syscall-capture'; file_name = [IO.Path]::GetFileName($TracePath)
        bytes = $bytes.Length; sha256 = $digest
        stop_reason = 'command-exited'; command_exit_status = 0
        reviewed = @{
            host = 'lab.example'; user = 'user'; port = 22; host_key_fingerprint = 'SHA256:fixture'
            program = '/bin/diag'; directory = '/tmp'; strace_arguments = @('-e',"trace=$filter",'--','/bin/diag')
            options = @{ program = 'diag'; arguments = @(); directory = '/tmp'; seconds = 15; max_mib = 1
                         string_size = 128; filter = $Preset }
        }
    }
    [IO.File]::WriteAllText($ReportPath, ($capture | ConvertTo-Json -Depth 8))
}
Save-SyscallReport $baselineTraceFile $baselineReport 'all'
Save-SyscallReport $comparisonTraceFile $comparisonReport 'files'
Save-SyscallReport $comparisonTraceFile $badReport 'files' -BadChecksum
$presetMismatch = "Different capture presets${dot}Working All calls${dot}Failing Files and descriptors"
[IO.File]::Copy((Join-Path $State 'working trace.600'), (Join-Path $State 'picker working.710'))
[IO.File]::Copy((Join-Path $State 'working trace.601'), (Join-Path $State 'picker working.711'))
[IO.File]::Copy((Join-Path $State 'failing trace.700'), (Join-Path $State 'picker failing.810'))
[IO.File]::Copy((Join-Path $State 'failing trace.701'), (Join-Path $State 'picker failing.811'))
[IO.File]::WriteAllBytes((Join-Path $State 'saved packets.pcap'), [byte[]]@(
    0xd4,0xc3,0xb2,0xa1, 2,0,4,0, 0,0,0,0, 0,0,0,0, 0xff,0xff,0,0, 1,0,0,0
))
$beforePackets = Join-Path $State 'baseline packets.pcap'
$afterPackets = Join-Path $State 'candidate packets.pcapng'
$badPackets = Join-Path $State 'invalid packets.pcapng'
[IO.File]::Copy((Join-Path $State 'saved packets.pcap'), $beforePackets)
[IO.File]::WriteAllBytes($afterPackets, [byte[]]@(
    10,13,13,10, 28,0,0,0, 77,60,43,26, 1,0,0,0, 255,255,255,255,255,255,255,255, 28,0,0,0,
    1,0,0,0, 20,0,0,0, 101,0,0,0, 64,0,0,0, 20,0,0,0,
    6,0,0,0, 52,0,0,0, 0,0,0,0, 0,0,0,0, 1,0,0,0, 20,0,0,0, 20,0,0,0,
    69,0,0,20, 0,0,0,0, 64,253,0,0, 192,0,2,1, 192,0,2,2, 52,0,0,0
))
[IO.File]::WriteAllText($badPackets, 'invalid capture')
$packetReports = @(
    (Join-Path $State 'baseline packet digest.json'),
    (Join-Path $State 'candidate packet digest.json')
)
$packetSources = @($beforePackets, $afterPackets)
for ($index = 0; $index -lt $packetSources.Length; $index++) {
    $captureBytes = [IO.File]::ReadAllBytes($packetSources[$index])
    $digest = @{ schema_version = 1; bytes = $captureBytes.Length; sha256 = Get-FixtureSha256 $captureBytes }
    [IO.File]::WriteAllText($packetReports[$index], ($digest | ConvertTo-Json))
}
$badPacketReport = Join-Path $State 'bad packet digest.json'
$invalidPacketDigest = [IO.File]::ReadAllText($packetReports[1]) | ConvertFrom-Json
$invalidPacketDigest.sha256 = '0' * 64
[IO.File]::WriteAllText($badPacketReport, ($invalidPacketDigest | ConvertTo-Json))
$ids = @('uptime','dmesg','vmstat','mpstat','pidstat','iostat','free','sar-dev','sar-tcp','top')
$triage = @{
    version = 1
    target = @{
        connection_generation = 1; host = 'lab.example'; user = 'user'; port = 22
        host_key_fingerprint = 'SHA256:fixture'; deadline_seconds = 60; max_bytes_per_stream = 16384
        probes = @($ids | ForEach-Object { @{id = $_; command = $_; sampling = 'Fixture'} })
    }
    collection = @{
        started_unix_ms = 1; finished_unix_ms = 2; supervisor_status = 0
        samples = @($ids | ForEach-Object { @{
            id = $_; status = 'ok'; exit_status = 0
            stdout = @{text = ''; at_byte_limit = $false}; stderr = @{text = ''; at_byte_limit = $false}
        } })
    }
}
[IO.File]::WriteAllText((Join-Path $State 'saved triage.json'), ($triage | ConvertTo-Json -Depth 10))
[IO.File]::WriteAllText((Join-Path $State 'baseline triage.json'), ($triage | ConvertTo-Json -Depth 10))
$triage.collection.samples[1].status = 'permission-denied'
$triage.collection.samples[1].exit_status = 1
$triage.collection.samples[1].stderr.text = 'Operation not permitted'
[IO.File]::WriteAllText((Join-Path $State 'candidate triage.json'), ($triage | ConvertTo-Json -Depth 10))

function Open-Artifact([string[]]$LaunchArguments, [string]$Title) {
    $launch = @('--profiles', ('"' + $profiles + '"')) + $LaunchArguments
    $script:app = Start-Process -FilePath $Gui -ArgumentList $launch -WorkingDirectory $State `
        -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    $null = $app.Handle
    $script:window = Wait-InputWindow
    $null = Wait-Until "window title for $Title" {
        $app.Refresh()
        $app.MainWindowTitle -ceq "w11term${dot}$Title"
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening the saved file started a terminal session' }
}

function Open-RestartedDiagnosticOverview {
    Open-Artifact @('--open-cpu-profile','"saved CPU.folded"') 'CPU flame graph'
    # The viewer title and Back button can appear while the profile is loading.
    # Wait for the loaded view before resolving its navigation control.
    $back = Wait-Until 'the restarted profile and its navigation are ready' {
        if (Find-Element '5 samples') {
            Find-Element 'Return to diagnostics overview' $button -Visible
        }
    }
    Invoke-Button $back
    $null = Wait-Until 'the overview is open before checking restored history' {
        Find-Element ('Open saved diagnostic' + [char]0x2026) $button
    }
}

function Close-Artifact {
    if ($script:app) {
        Close-FixtureApp $script:app
        $script:app = $null
    }
}

function Choose-Diagnostic([string]$Title, [string]$Filename) {
    $dialog = Wait-Until "owned dialog '$Title'" { Find-OwnedDialog $Title }
    $null = Wait-Until "enter source in '$Title'" { [FixtureDialog]::SetFilename($dialog, $Filename, '') }
    $null = Wait-Until "accept '$Title'" { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Search-SavedDiagnostics([string]$Query) {
    Run-Palette ('Find saved diagnostic' + [char]0x2026)
    $field = Wait-PickerEditor 'Search saved diagnostics' 'Find saved diagnostic'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}

function Select-HistoryPacketBaseline {
    Run-Palette ('Compare from Diagnostics history' + [char]0x2026)
    $field = Wait-PickerEditor 'Search diagnostic baseline' 'the Diagnostics comparison palette'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('^baseline\ packets.pcap$')
    $null = Wait-Until 'the saved baseline file is available to the palette' {
        Find-Element "baseline packets.pcap    Packet capture${dot}Recent${dot}$beforePackets" $button
    }
    $null = Press-FocusedKey 13
    Wait-PickerEditor 'Search diagnostic candidate' 'choosing the packet baseline'
}

function Find-RecentArtifact($Entries, [string[]]$Names) {
    $expected = @($Names | ForEach-Object { Join-Path $State $_ })
    foreach ($entry in $Entries) {
        if ($entry.paths.Count -ne $expected.Count) { continue }
        $found = @($expected | Where-Object {
            $path = $_
            $entry.paths | Where-Object { [FixtureDialog]::SameFile($path, $_) } | Select-Object -First 1
        })
        if ($found.Count -eq $expected.Count) { return $entry }
    }
}

function Start-SavedComparison {
    Invoke-Button (Get-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026))
}

function Wait-PacketComparison {
    $null = Wait-Until 'packet comparison shows the two roles and the recorded change' {
        (Find-Element "Before${dot}baseline packets.pcap${dot}PCAP") -and
            (Find-Element "After${dot}candidate packets.pcapng${dot}PCAPNG") -and
            (Find-Element "Capture change${dot}+1 packets${dot}+20 captured bytes${dot}+0 truncated${dot}+20 original bytes") -and
            (Find-Element 'IP conversation changes 1')
    }
}

function Wait-VerifiedPacketComparison {
    Wait-PacketComparison
    $null = Wait-Until 'both reports appear in the comparison' {
        (Find-Element 'Before verified capture report') -and (Find-Element 'After verified capture report')
    }
}

function Wait-ExcerptComparison([switch]$Reversed) {
    $before = if ($Reversed) { "before.pcapng${dot}PCAPNG" } else { "before.pcap${dot}PCAP" }
    $after = if ($Reversed) { "after.pcap${dot}PCAP" } else { "after.pcapng${dot}PCAPNG" }
    $change = if ($Reversed) { '-' } else { '+' }
    $null = Wait-Until 'the copied excerpts open in Before and After order' {
        (Find-Element "Before${dot}$before") -and (Find-Element "After${dot}$after") -and
            (Find-Element "Capture change${dot}${change}1 packets${dot}${change}20 captured bytes${dot}+0 truncated${dot}${change}20 original bytes")
    }
}

function Verify-PacketDigest([string]$CapturePath, [string]$ReportPath) {
    Invoke-Button (Wait-Until 'verify the packet capture' { Find-Element ('Verify capture report' + [char]0x2026) $button })
    $dialog = Wait-OwnedDialog 'Open packet capture report'
    $suggested = [IO.Path]::GetFileName($CapturePath) + '.json'
    $null = Wait-Until 'enter a packet report path' {
        [FixtureDialog]::SetFilename($dialog, $ReportPath, $suggested) -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $ReportPath)
    }
    $null = Wait-Until 'select the report to verify' { [FixtureDialog]::ClickButton($dialog, 1) }
    $bytes = [IO.File]::ReadAllBytes($CapturePath).Length
    $null = Wait-Until 'the digest-only report is verified' {
        Find-Element "Capture matches report${dot}$Bytes bytes verified"
    }
}

function Open-DiagnosticHistory {
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'Diagnostics overview' -Submenu 'Diagnostics')
}

try {
    $paneCapture = Join-Path $State 'pane output.w11diff'
    $fileCapture = Join-Path $State 'file changes.w11diff'
    $pair = @{
        format = 'w11term-pane-comparison'; version = 1
        before = @{ label = 'Saved first'; text = 'release A' }
        after = @{ label = 'Saved second'; text = 'release B' }
    }
    [IO.File]::WriteAllText($paneCapture, ($pair | ConvertTo-Json))
    $left = Join-Path $State 'old build.txt'
    $right = Join-Path $State 'new build.txt'
    [IO.File]::WriteAllText($left, "build`r`nrelease A`r`n")
    [IO.File]::WriteAllText($right, "build`nrelease A`n")
    $offline = & $Cli compare-text-files $left $right --save-comparison $fileCapture | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$offline.ok -or $offline.result.matches) { throw 'Offline file comparison failed' }
    [IO.File]::WriteAllText($right, 'later release')
    Open-Artifact @('--open-file-comparison','"pane output.w11diff"') 'Saved pane text comparison'
    $null = Wait-Until 'both captured sides open without the startup profile' {
        (Find-Element 'Text differences') -and (Find-Element 'Saved first') -and (Find-Element 'Saved second')
    }
    if (Find-Element 'Use first capture as pane text reference' $button) { throw 'A standalone viewer cannot retain a pin' }
    $history = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
    $null = Wait-Until 'only the comparison path is saved in Diagnostics' {
        $raw = Read-AtomicFixtureText $history
        if ($null -eq $raw) { return }
        $item = ($raw | ConvertFrom-Json).entries[0]
        $item.kind -ceq 'file-comparison' -and $item.paths[0] -eq $paneCapture -and !$raw.Contains('release A')
    }
    Invoke-Button (Find-Element 'Close comparison' $button)
    if (!$app.WaitForExit(5000) -or $app.ExitCode -ne 0) { throw 'Closing a standalone comparison left an empty window' }
    Close-Artifact

    Open-Artifact @('--open-cpu-profile','"saved CPU.folded"') 'CPU flame graph'
    $null = Wait-Until 'the saved profile fills the window' {
        $chart = Find-Element 'CPU flame graph chart'
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $chart -and (Find-Element '5 samples') -and
            $chart.Current.BoundingRectangle.Width -gt ($root.Current.BoundingRectangle.Width * 0.8)
    }
    $history = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
    $null = Wait-Until 'the launched report is remembered under its absolute path' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        $recent.entries[0].paths[0] -eq (Join-Path $State 'saved CPU.folded')
    }
    Invoke-Button (Find-Element 'Close CPU flame graph' $button)
    if (!$app.WaitForExit(5000)) { throw 'Closing the only viewer left the process running' }
    if ($app.ExitCode -ne 0) { throw "Closing the only viewer returned exit code '$($app.ExitCode)'" }
    Close-Artifact

    Open-Artifact @('--open-triage-report','"saved triage.json"') 'Linux performance triage'
    $null = Wait-Until 'the saved performance report loads' { Find-Element 'Opened Linux triage report' }
    Close-Artifact

    Open-Artifact @('--open-packet-capture','"saved packets.pcap"') 'Packet capture'
    $null = Wait-Until 'packet capture details and Wireshark action' {
        (Find-Element "PCAP${dot}24 bytes") -and (Find-Element 'Open in Wireshark' $button)
    }
    Close-Artifact

    Open-Artifact @('--open-packet-capture','"baseline packets.pcap"','--before-report','"baseline packet digest.json"',
        '--compare-with','"candidate packets.pcapng"','--after-report','"candidate packet digest.json"') 'Packet capture'
    Wait-VerifiedPacketComparison
    $null = Wait-Until 'both captures are remembered with their verified reports' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        $before = Find-RecentArtifact $recent.entries @('baseline packets.pcap')
        $after = Find-RecentArtifact $recent.entries @('candidate packets.pcapng')
        $before.capture_report -and $after.capture_report -and
            [FixtureDialog]::SameFile($before.capture_report, $packetReports[0]) -and
            [FixtureDialog]::SameFile($after.capture_report, $packetReports[1])
    }
    Invoke-Button (Find-Element 'Back to capture' $button)
    $null = Wait-Until 'back returns to the verified packet baseline installed at launch' {
        (Find-Element $beforePackets) -and (Find-Element "Capture matches report${dot}24 bytes verified")
    }
    Close-Artifact

    Open-Artifact @('--open-syscall-trace','"split trace.301"','--open-syscall-trace','"split trace.300"') 'Syscall trace viewer'
    $null = Wait-Until 'both trace parts merge by epoch' { Find-Element 'Files merged by epoch timestamp' }
    Close-Artifact

    Open-Artifact @('--open-cpu-profile','"baseline CPU.folded"','--before-report','"baseline CPU report.json"',
        '--compare-with','"candidate CPU.folded"','--after-report','"candidate CPU report.json"') 'CPU flame graph'
    $null = Wait-Until 'both CPU comparison sources load with their roles' {
        (Find-Element "Before${dot}baseline CPU.folded${dot}5 samples") -and
            (Find-Element "After${dot}candidate CPU.folded${dot}6 samples") -and
            (Find-Element "2 of 2 changed stacks${dot}Page 1 of 1") -and (Find-Element $differentCpuSampling)
    }
    $null = Wait-Until 'both newly opened CPU inputs appear in history' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        $before = Find-RecentArtifact $recent.entries @('baseline CPU.folded')
        $after = Find-RecentArtifact $recent.entries @('candidate CPU.folded')
        $before.capture_report -and $after.capture_report -and
            [FixtureDialog]::SameFile($before.capture_report, $beforeCpuReport) -and
            [FixtureDialog]::SameFile($after.capture_report, $afterCpuReport)
    }
    Invoke-Button (Find-Element 'Swap profiles' $button)
    $null = Wait-Until 'the verified CPU sources reverse roles together' {
        (Find-Element "Before${dot}candidate CPU.folded${dot}6 samples") -and
            (Find-Element "After${dot}baseline CPU.folded${dot}5 samples") -and
            (Find-Element $differentCpuSampling)
    }
    Invoke-Button (Find-Element 'Back to flame graph' $button)
    $null = Wait-Until 'the new baseline keeps its verified capture report after leaving the comparison' {
        (Find-Element '6 samples') -and (Find-Element 'CPU profile capture report')
    }
    Set-NativeExpansion 'CPU profile capture report' $true
    $null = Wait-Until 'the reopened graph uses the candidate report frequency' {
        Find-Element "2 seconds${dot}79 Hz${dot}Frame pointers${dot}cpu-clock:u"
    }
    $null = Wait-Until 'comparison history has both verified CPU reports' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        $pair = $recent.comparisons | Where-Object { $_.kind -eq 'cpu-profile' } | Select-Object -First 1
        $pair -and $pair.capture_reports[0] -and $pair.capture_reports[1] -and
            [FixtureDialog]::SameFile($pair.capture_reports[0], $beforeCpuReport) -and
            [FixtureDialog]::SameFile($pair.capture_reports[1], $afterCpuReport)
    }
    Close-Artifact

    Open-RestartedDiagnosticOverview
    $cpuPair = "CPU profiles${dot}baseline CPU.folded $([char]0x2192) candidate CPU.folded"
    Invoke-Button (Wait-Until 'saved comparison is available after restart' {
        Find-Element "Reopen comparison $cpuPair" $button
    })
    $null = Wait-Until 'reopened CPU comparison keeps its original order and sampling details' {
        (Find-Element "Before${dot}baseline CPU.folded${dot}5 samples") -and
            (Find-Element "After${dot}candidate CPU.folded${dot}6 samples") -and
            (Find-Element $differentCpuSampling)
    }
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    $null = Wait-Until 'the overview is ready for history search' {
        Find-Element "Reopen comparison $cpuPair" $button
    }

    # Both recent files and the saved comparison refer to this profile.
    Search-SavedDiagnostics '^baseline\ CPU.folded$'
    $null = Wait-Until 'an exact filename still selects the standalone profile first' {
        $rows = @(Get-PickerRows ' CPU\.folded    Folded CPU profile')
        $rows.Count -eq 1 -and $rows[0] -like 'baseline CPU.folded    Folded CPU profile*'
    }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'the individual CPU profile opens with its verified report' {
        !(Find-Element 'Search saved diagnostics') -and (Find-Element '5 samples') -and
            (Find-Element 'CPU profile capture report') -and !(Find-Element 'Swap profiles' $button)
    }

    Search-SavedDiagnostics 'comparison baseline candidate .folded$'
    $cpuResult = "baseline CPU.folded $([char]0x2192) candidate CPU.folded    CPU profiles${dot}Recent comparison"
    $null = Wait-Until 'both filenames match one ordered comparison in the palette' {
        (Find-Element $cpuResult $button) -and !(Get-PickerRows ' CPU\.folded    Folded CPU profile')
    }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'the palette restores both verified profiles in the saved order' {
        !(Find-Element 'Search saved diagnostics') -and
            (Find-Element "Before${dot}baseline CPU.folded${dot}5 samples") -and
            (Find-Element "After${dot}candidate CPU.folded${dot}6 samples") -and
            (Find-Element $differentCpuSampling)
    }
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    $comparisonActions = "Comparison actions for $cpuPair"
    $search = @{scroll = $null}
    Invoke-Button (Get-NativeMenuAction $comparisonActions 'Forget comparison' -Reveal {
        Move-NativeControlIntoView (Find-Element $comparisonActions $button) $search
    })
    $null = Wait-Until 'forgetting removes the comparison and keeps its saved files' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        (-not ($recent.comparisons | Where-Object { $_.kind -eq 'cpu-profile' })) -and
            (Find-RecentArtifact $recent.entries @('baseline CPU.folded')) -and
            (Find-RecentArtifact $recent.entries @('candidate CPU.folded')) -and
            (-not (Find-Element "Reopen comparison $cpuPair" $button))
    }
    Close-Artifact

    Open-Artifact @('--open-triage-report','"baseline triage.json"','--compare-with','"candidate triage.json"') 'Linux performance triage'
    $null = Wait-Until 'the saved triage pair shows the coverage regression' {
        (Find-Element "Before${dot}baseline triage.json") -and
            (Find-Element "After${dot}candidate triage.json") -and
            (Find-Element "After${dot}Permission denied${dot}Exit 1")
    }
    Close-Artifact

    $splitComparison = @('--open-syscall-trace','"working trace.600"','--open-syscall-trace','"working trace.601"',
        '--compare-with','"failing trace.700"','--compare-with','"failing trace.701"')
    Open-Artifact $splitComparison 'Syscall trace viewer'
    $firstResultDivergence = "First divergence${dot}Changed result${dot}openat${dot}`"/tmp/settings`""
    $null = Wait-Until 'the split comparison identifies the baseline and first result divergence' {
        (Find-Element "Working${dot}working trace.600") -and (Find-Element "Failing${dot}failing trace.700") -and
            (Find-Element "${firstResultDivergence}${dot}Working PID 600${dot}Failing PID 700")
    }
    $null = Wait-Until 'recent history retains both split trace sets' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        $working = Find-RecentArtifact $recent.entries @('working trace.600','working trace.601')
        $failing = Find-RecentArtifact $recent.entries @('failing trace.700','failing trace.701')
        $pair = $recent.comparisons | Where-Object { $_.kind -eq 'syscall-trace' } | Select-Object -First 1
        $working -and $failing -and $pair -and $pair.sides.Count -eq 2 -and
            $pair.sides[0].Count -eq 2 -and $pair.sides[1].Count -eq 2 -and
            [FixtureDialog]::SameFile($pair.sides[0][0], (Join-Path $State 'working trace.600')) -and
            [FixtureDialog]::SameFile($pair.sides[0][1], (Join-Path $State 'working trace.601')) -and
            [FixtureDialog]::SameFile($pair.sides[1][0], (Join-Path $State 'failing trace.700')) -and
            [FixtureDialog]::SameFile($pair.sides[1][1], (Join-Path $State 'failing trace.701'))
    }
    Invoke-Button (Find-Element 'Back to working trace' $button)
    $null = Wait-Until 'the working side reopens as a merged trace' { Find-Element 'Files merged by epoch timestamp' }
    Close-Artifact

    Open-RestartedDiagnosticOverview
    $browse = Wait-Until 'open a diagnostic directly from the overview' {
        Find-Element ('Open saved diagnostic' + [char]0x2026) $button
    }
    $overflow = Wait-Until 'the file overflow shares the open button row' {
        $more = Find-Element 'More diagnostic file actions' $button -Visible
        if ($more) {
            $openRect = $browse.Current.BoundingRectangle
            $moreRect = $more.Current.BoundingRectangle
            if ($openRect.Height -gt 0 -and $moreRect.Height -gt 0 -and
                $openRect.Right -le $moreRect.Left -and $moreRect.Top -lt $openRect.Bottom -and
                $openRect.Top -lt $moreRect.Bottom) { $more }
        }
    }
    if ($overflow.Current.BoundingRectangle.Width -gt ($overflow.Current.BoundingRectangle.Height * 1.1)) {
        throw 'The file overflow is wider than an icon button'
    }
    Invoke-Button $browse
    $picker = Wait-Until 'owned diagnostic picker' { Find-OwnedDialog 'Open saved diagnostic' }
    $packetPath = Join-Path $State 'saved packets.pcap'
    $null = Wait-Until 'enter the packet capture in the diagnostic picker' { [FixtureDialog]::SetFilename($picker, $packetPath, '') }
    $null = Wait-Until 'accept the generic diagnostic chooser' { [FixtureDialog]::ClickButton($picker, 1) }
    $null = Wait-Until 'the generic picker routes a packet capture' { Find-Element "PCAP${dot}24 bytes" }
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)

    $mixedPaths = @($packetPath, (Join-Path $State 'saved CPU.folded'))
    [IO.File]::WriteAllText($dropFixture, (ConvertTo-Json -InputObject $mixedPaths))
    $target = Wait-Until 'drop target in Diagnostics overview' { Find-Element 'Drop fixture diagnostic' $button }
    Invoke-Button $target
    $null = Wait-Until 'a mixed drop is rejected in the overview' {
        Find-Element 'Choose one diagnostic or the matching parts of one split syscall trace: Select one combined trace or matching NAME.PID files'
    }
    $splitPaths = @((Join-Path $State 'split trace.301'), (Join-Path $State 'split trace.300'))
    [IO.File]::WriteAllText($dropFixture, (ConvertTo-Json -InputObject $splitPaths))
    Invoke-Button (Find-Element 'Drop fixture diagnostic' $button)
    $null = Wait-Until 'the diagnostic drop opens both parts of the trace' { Find-Element 'Files merged by epoch timestamp' }
    Close-Artifact

    Open-RestartedDiagnosticOverview
    Start-SavedComparison
    Choose-Diagnostic 'Choose baseline diagnostic' (Join-Path $State 'cancelled CPU.folded')
    $picker = Wait-Until 'the baseline determines the type of the after dialog' {
        Find-OwnedDialog 'Choose after CPU profile'
    }
    $null = Wait-Until 'cancel the after dialog' { [FixtureDialog]::ClickButton($picker, 2) }
    Start-SavedComparison
    Choose-Diagnostic 'Choose baseline diagnostic' (Join-Path $State 'baseline CPU.folded')
    Choose-Diagnostic 'Choose after CPU profile' (Join-Path $State 'candidate CPU.folded')
    $null = Wait-Until 'the picker preserves the before and after CPU roles' {
        (Find-Element "Before${dot}baseline CPU.folded${dot}5 samples") -and
            (Find-Element "After${dot}candidate CPU.folded${dot}6 samples")
    }
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)

    Start-SavedComparison
    Choose-Diagnostic 'Choose baseline diagnostic' (Join-Path $State 'baseline triage.json')
    Choose-Diagnostic 'Choose after triage report' (Join-Path $State 'candidate triage.json')
    $null = Wait-Until 'the picker opens the triage comparison with its coverage regression' {
        (Find-Element "Before${dot}baseline triage.json") -and
            (Find-Element "After${dot}candidate triage.json") -and
            (Find-Element "After${dot}Permission denied${dot}Exit 1")
    }
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)

    Start-SavedComparison
    Choose-Diagnostic 'Choose baseline diagnostic' $beforePackets
    Choose-Diagnostic 'Choose after packet capture' $afterPackets
    Wait-PacketComparison
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    Choose-DiagnosticFileAction 'baseline packets.pcap' 'Use as baseline'
    Choose-DiagnosticFileAction 'candidate packets.pcapng' 'Compare with baseline'
    Wait-PacketComparison
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)

    Start-SavedComparison
    Choose-Diagnostic 'Choose baseline diagnostic' '"picker working.710" "picker working.711"'
    Choose-Diagnostic 'Choose failing syscall trace' '"picker failing.810" "picker failing.811"'
    $null = Wait-Until 'both picked syscall runs show their roles and first result divergence' {
        (Find-Element "Working${dot}picker working.710") -and
            (Find-Element "Failing${dot}picker failing.810") -and
            (Find-Element "${firstResultDivergence}${dot}Working PID 710${dot}Failing PID 810")
    }
    $null = Wait-Until 'both picked split sets enter history and the cancelled baseline stays out' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        $working = Find-RecentArtifact $recent.entries @('picker working.710', 'picker working.711')
        $failing = Find-RecentArtifact $recent.entries @('picker failing.810', 'picker failing.811')
        $cancelled = Find-RecentArtifact $recent.entries @('cancelled CPU.folded')
        !$cancelled -and $working -and $failing
    }
    Close-Artifact

    # The worker must outlive the window even when another process owns the
    # catalog lock at close. Release it only after the UI has gone away.
    $historyLock = [IO.File]::Open([IO.Path]::ChangeExtension($history, 'lock'),
        [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::ReadWrite)
    try {
        $historyLock.Lock(0, 1)
        Open-Artifact @('--open-syscall-trace','"reported working.strace"','--working-report','"working capture report.json"',
            '--compare-with','"reported failing.strace"','--failing-report','"failing capture report.json"') 'Syscall trace viewer'
        $null = Wait-Until 'startup attaches both syscall capture reports' {
            (Find-Element $presetMismatch) -and (Find-Element "Working${dot}reported working.strace") -and
                (Find-Element "Failing${dot}reported failing.strace")
        }
        if (!$app.CloseMainWindow()) { throw 'The fixture could not close the syscall viewer' }
        $null = Wait-Until 'the window closes while history is locked' {
            $app.Refresh()
            $app.MainWindowHandle -eq [IntPtr]::Zero
        }
    } finally { $historyLock.Dispose() }
    if (!$app.WaitForExit(5000) -or $app.ExitCode -ne 0) { throw 'Shutdown did not finish cleanly after releasing history' }
    $catalog = Read-AtomicFixtureJson $history
    $pair = $catalog.comparisons[0]
    if ($pair.kind -cne 'syscall-trace' -or $pair.capture_reports.Count -ne 2) { throw 'Shutdown lost the syscall comparison' }
    foreach ($i in 0..1) {
        $tracePath = @($baselineTraceFile, $comparisonTraceFile)[$i]
        $reportPath = @($baselineReport, $comparisonReport)[$i]
        $entry = Find-RecentArtifact $catalog.entries @([IO.Path]::GetFileName($tracePath))
        if (!$entry -or ![FixtureDialog]::SameFile($entry.capture_report, $reportPath) -or
            $pair.sides[$i].Count -ne 1 -or ![FixtureDialog]::SameFile($pair.sides[$i][0], $tracePath) -or
            ![FixtureDialog]::SameFile($pair.capture_reports[$i], $reportPath)) {
            throw "Shutdown lost the verified trace or comparison association for $tracePath"
        }
    }
    Close-Artifact

    Open-Artifact @('--open-cpu-profile','"empty CPU.folded"') 'CPU flame graph'
    $null = Wait-Until 'a malformed artifact is reported in its viewer' { Find-Element 'The folded stacks file has no samples' }

    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $other = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) `
        -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'other-gui.log')
    try {
        $otherWindow = Wait-Until 'other window is ready' {
            $other.Refresh()
            if ($other.MainWindowTitle.StartsWith("w11term${dot}")) { $other.MainWindowHandle }
        }
        $foreground = [FixtureMessages]::GetForegroundWindow()
        $open = @('open-diagnostic','--window',"$windowId")
        $details = Control ($open + @('--kind','file-comparison','--file',$fileCapture))
        if ($details.window_id -ne $windowId -or $details.kind -cne 'file-comparison' -or !$details.comparison) {
            throw 'Control did not report the saved file comparison'
        }
        $null = Wait-Until 'the offline CLI archive keeps the original file contents' {
            (Find-Element 'Text differences') -and (Find-Element "Before${dot}old build.txt") -and (Find-Element "After${dot}new build.txt")
        }
        if ($foreground -ne $window -and [FixtureMessages]::GetForegroundWindow() -eq $window) {
            throw 'Opening a comparison activated the window'
        }
        (Wait-CheckBox 'Ignore line endings' Off).Toggle()
        $null = Wait-Until 'the saved comparison matches with line endings ignored' {
            Find-Element 'The captured text matches when line endings are ignored.'
        }
        (Wait-CheckBox 'Ignore line endings' On).Toggle()
        $null = Wait-Until 'the saved file comparison returns to exact mode' { Find-Element 'Text differences' }
        Invoke-Button (Find-Element 'Close comparison' $button)
        $null = Wait-Until 'the previous viewer stays open' { !(Find-Element 'Close comparison' $button) -and (Find-Element 'The folded stacks file has no samples') }
        $badPair = Join-Path $State 'broken.w11diff'
        [IO.File]::WriteAllText($badPair, '{}')
        $invalid = Open-ComparisonAfterDialog $windowId $badPair
        if ($invalid.ExitCode -ne 1 -or $invalid.Reply.ok -or $invalid.Reply.error -notlike '*Invalid saved file comparison*') {
            throw "Unexpected result for a malformed comparison: $($invalid | ConvertTo-Json)"
        }
        Invoke-Button (Wait-Until 'dismiss failed comparison' { Find-Element 'Close comparison' $button })
        $null = Wait-Until 'invalid comparison dismissed' { !(Find-Element 'Close comparison' $button) }
        $saved = Wait-Until 'available diagnostics after failed open' { Read-AtomicFixtureText $history }
        if ($saved.Contains('broken.w11diff')) { throw 'A failed open changed history' }
        $foreground = [FixtureMessages]::GetForegroundWindow()
        $details = Control ($open + @('--kind','cpu-profile','--file',(Join-Path $State 'baseline CPU.folded'),
            '--compare-with',(Join-Path $State 'candidate CPU.folded')))
        if ($details.window_id -ne $windowId -or $details.kind -cne 'cpu-profile' -or !$details.comparison) {
            throw 'Control replied with the wrong diagnosis target'
        }
        $null = Wait-Until 'control opens a comparison in the requested window' {
            (Find-Element "Before${dot}baseline CPU.folded${dot}5 samples") -and
                (Find-Element "After${dot}candidate CPU.folded${dot}6 samples")
        }
        if ($foreground -ne $window -and [FixtureMessages]::GetForegroundWindow() -eq $window) {
            throw "Opening a diagnostic activated the target window over $foreground (other window $otherWindow)"
        }

        $empty = Join-Path $State 'empty CPU.folded'
        $invalid = & $Cli --pid $app.Id @open --kind cpu-profile --file $empty | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $invalid.ok -or $invalid.error -notmatch 'has no samples') {
            throw 'Control did not return the diagnostic reader failure'
        }
        $badWindow = & $Cli --pid $app.Id open-diagnostic --window 999 --kind cpu-profile --file $empty | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $badWindow.ok -or $badWindow.error -notmatch 'window') {
            throw 'Control did not reject an unknown target window'
        }

        $null = Control ($open + @('--kind','triage-report','--file',(Join-Path $State 'saved triage.json')))
        $null = Wait-Until 'control opens a saved triage report' { Find-Element 'Opened Linux triage report' }
        $null = Control ($open + @('--kind','packet-capture','--file',(Join-Path $State 'saved packets.pcap')))
        $null = Wait-Until 'control opens a saved packet capture' { Find-Element "PCAP${dot}24 bytes" }
        $packetForeground = [FixtureMessages]::GetForegroundWindow()
        $packetSingle = $open + @('--kind','packet-capture','--file',$beforePackets,'--before-report',$packetReports[0])
        $packetPair = $packetSingle + @('--compare-with',$afterPackets,'--after-report')
        $details = Control ($packetPair + @($packetReports[1]))
        if ($details.window_id -ne $windowId -or $details.kind -cne 'packet-capture' -or !$details.comparison) {
            throw 'Expected a completed packet comparison in the requested window'
        }
        Wait-VerifiedPacketComparison
        if ($packetForeground -ne $window -and [FixtureMessages]::GetForegroundWindow() -eq $window) {
            throw 'Opening the packet comparison stole focus'
        }
        $invalid = & $Cli --pid $app.Id @open --kind packet-capture --file $beforePackets --compare-with $badPackets | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $invalid.ok -or $invalid.error -notmatch 'Opening the after capture') {
            throw 'Control did not return the packet comparison reader failure'
        }
        $null = Wait-Until 'a failed replacement leaves the previous comparison and reports the reader error' {
            (Find-Element "After${dot}candidate packets.pcapng${dot}PCAPNG") -and
                (Find-Element 'Opening the after capture: Choose a PCAP or PCAPNG capture file')
        }
        $invalid = & $Cli --pid $app.Id @packetPair $badPacketReport | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $invalid.ok -or $invalid.error -notmatch 'Opening the after capture.+File SHA-256 differs') {
            throw 'Control did not return the capture report verification failure on the After side'
        }
        Wait-VerifiedPacketComparison
        $details = Control $packetSingle
        if ($details.comparison -or $details.kind -cne 'packet-capture') { throw 'Expected a standalone verified packet capture' }
        $null = Wait-Until 'the standalone packet launch displays the verified report' {
            Find-Element "Capture matches report${dot}24 bytes verified"
        }
        $cpuSingle = $open + @('--kind','cpu-profile','--file',$beforeCpu,'--before-report',$beforeCpuReport)
        $cpuPair = $cpuSingle + @('--compare-with',$afterCpu,'--after-report')
        $cpuForeground = [FixtureMessages]::GetForegroundWindow()
        $details = Control ($cpuPair + @($afterCpuReport))
        if ($details.window_id -ne $windowId -or $details.kind -cne 'cpu-profile' -or !$details.comparison) {
            throw 'Expected the requested CPU viewer to complete the verified comparison'
        }
        $null = Wait-Until 'the control CPU comparison restores verified settings' { Find-Element $differentCpuSampling }
        $invalid = & $Cli --pid $app.Id @cpuPair $badCpuReport | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $invalid.ok -or $invalid.error -notmatch 'Reading After profile.+Folded profile SHA-256 differs') {
            throw 'Control did not return the CPU checksum failure on the After side'
        }
        $null = Wait-Until 'a failed report leaves the previous CPU comparison visible' { Find-Element $differentCpuSampling }
        $details = Control $cpuSingle
        if ($details.comparison -or $details.kind -cne 'cpu-profile') { throw 'Expected a standalone verified CPU profile' }
        $null = Wait-Until 'a standalone control launch attaches its CPU report' {
            (Find-Element 'CPU profile capture report') -and (Find-Element '5 samples')
        }
        if ($cpuForeground -ne $window -and [FixtureMessages]::GetForegroundWindow() -eq $window) {
            throw 'Opening the CPU profile reports activated the target window'
        }
        $null = Control ($open + @('--kind','syscall-trace','--file',(Join-Path $State 'split trace.300'),
            '--file',(Join-Path $State 'split trace.301')))
        $null = Wait-Until 'control opens a split trace' { Find-Element 'Files merged by epoch timestamp' }
        $details = Control ($open + @('--kind','syscall-trace','--file',(Join-Path $State 'working trace.600'),
            '--file',(Join-Path $State 'working trace.601'),'--compare-with',(Join-Path $State 'failing trace.700'),
            '--compare-with',(Join-Path $State 'failing trace.701')))
        if (!$details.comparison) { throw 'Expected a completed syscall comparison' }
        $null = Wait-Until 'control opens the requested split comparison' {
            (Find-Element "Working${dot}working trace.600") -and (Find-Element "Failing${dot}failing trace.700")
        }
        if ($foreground -ne $window -and [FixtureMessages]::GetForegroundWindow() -eq $window) {
            throw 'Opening the split syscall comparison activated the target window'
        }
        $single = $open + @('--kind','syscall-trace','--file',$baselineTraceFile,'--working-report',$baselineReport)
        $paired = $single + @('--compare-with',$comparisonTraceFile,'--failing-report')
        $details = Control ($paired + @($comparisonReport))
        if (!$details.comparison) { throw 'Expected a completed comparison with both capture reports' }
        $null = Wait-Until 'control opens the two verified capture reports in the comparison' { Find-Element $presetMismatch }
        $invalid = & $Cli --pid $app.Id @paired $badReport | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $invalid.ok -or $invalid.error -notmatch 'Trace SHA-256 differs from the syscall capture report') {
            throw 'Control did not return the capture report verification failure'
        }
        $standalone = Control $single
        if ($standalone.comparison -or $standalone.kind -cne 'syscall-trace') { throw 'Expected a standalone verified syscall trace' }
        $null = Wait-Until 'a standalone control launch attaches the capture outcome' {
            Find-Element "Capture coverage${dot}Complete${dot}Command exit status 0"
        }
        if ($foreground -ne $window -and [FixtureMessages]::GetForegroundWindow() -eq $window) {
            throw 'Opening a syscall viewer with capture reports activated the target window'
        }
        Set-NativeExpansion 'Syscall capture report' $true
        $null = Wait-Until 'the opened report retains its descriptive settings' {
            (Find-Element 'Executable /bin/diag') -and (Find-Element ('Repeat capture' + [char]0x2026))
        }
        if ((Control @('list')).sessions.Count -ne 0) { throw 'A diagnostic control request opened a terminal session' }
    } finally {
        Close-FixtureApp $other
    }
    # Both reports can still be present from the earlier command-line launch.
    # Wait for the new comparison and the final standalone open to promote the
    # working trace ahead of the failing trace before closing this process.
    $null = Wait-Until 'latest control opens saved both reports and promoted the working trace' {
        $recent = Read-AtomicFixtureJson $history
        if ($recent.entries.Count -lt 2 -or !$recent.comparisons) { return }
        $working, $failing = $recent.entries[0,1]
        $pair = $recent.comparisons[0]
        $pair.kind -eq 'syscall-trace' -and
            [FixtureDialog]::SameFile($pair.sides[0][0], $baselineTraceFile) -and
            [FixtureDialog]::SameFile($pair.sides[1][0], $comparisonTraceFile) -and
            [FixtureDialog]::SameFile($working.paths[0], $baselineTraceFile) -and
            [FixtureDialog]::SameFile($failing.paths[0], $comparisonTraceFile) -and
            $working.capture_report -and $failing.capture_report -and
            [FixtureDialog]::SameFile($working.capture_report, $baselineReport) -and
            [FixtureDialog]::SameFile($failing.capture_report, $comparisonReport)
    }
    Close-Artifact

    Open-RestartedDiagnosticOverview
    Invoke-Button (Wait-Until 'remembered working trace ready on restart' {
        $item = Find-Element 'Reopen reported working.strace' $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
    $null = Wait-Until 'reopening history restores its verified report' {
        Find-Element "Capture coverage${dot}Complete${dot}Command exit status 0"
    }
    Open-DiagnosticHistory
    Choose-DiagnosticFileAction 'reported working.strace' 'Use as baseline'
    Choose-DiagnosticFileAction 'reported failing.strace' 'Compare with baseline'
    $null = Wait-Until 'comparing from history restores both verified presets' { Find-Element $presetMismatch }

    $validReport = [IO.File]::ReadAllBytes($comparisonReport)
    try {
        [IO.File]::Copy($badReport, $comparisonReport, $true)
        Open-DiagnosticHistory
        Choose-DiagnosticFileAction 'reported failing.strace' 'Compare with baseline'
        $null = Wait-Until 'a stale report warns on its side and keeps the comparison' {
            (Find-Element "Working capture${dot}Complete${dot}Command exit status 0") -and
                (Find-Element "Failing${dot}reported failing.strace") -and !(Find-Element $presetMismatch) -and
                @(Get-NativeTextLabels | Where-Object {
                    $_.StartsWith("Failing capture${dot}Saved capture report could not be verified") -and $_.Contains('SHA-256 differs')
                }).Count -gt 0
        }
    } finally {
        [IO.File]::WriteAllBytes($comparisonReport, $validReport)
    }
    Open-DiagnosticHistory
    Choose-DiagnosticFileAction 'reported failing.strace' 'Compare with baseline'
    $null = Wait-Until 'the retained association recovers after restoring the report' { Find-Element $presetMismatch }
    Close-Artifact

    foreach ($index in 0..1) {
        $capture = $packetSources[$index]
        Open-Artifact @('--open-packet-capture',('"' + [IO.Path]::GetFileName($capture) + '"')) 'Packet capture'
        Verify-PacketDigest $capture $packetReports[$index]
        $null = Wait-Until 'history stores the manually verified packet report' {
            $recent = Read-AtomicFixtureJson $history
            if (!$recent) { return }
            $entry = Find-RecentArtifact $recent.entries @([IO.Path]::GetFileName($capture))
            $entry.capture_report -and [FixtureDialog]::SameFile($entry.capture_report, $packetReports[$index])
        }
        Close-Artifact
    }

    Open-RestartedDiagnosticOverview
    Invoke-Button (Wait-Until 'the baseline packet file is listed' { Find-Element 'Reopen baseline packets.pcap' $button })
    $null = Wait-Until 'reopening the baseline restores its verified report' {
        (Find-Element "PCAP${dot}24 bytes") -and (Find-Element "Capture matches report${dot}24 bytes verified")
    }
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    Choose-DiagnosticFileAction 'baseline packets.pcap' 'Use as baseline'
    Choose-DiagnosticFileAction 'candidate packets.pcapng' 'Compare with baseline'
    Wait-VerifiedPacketComparison

    Invoke-Button (Find-Element 'Back to capture' $button)
    $field = Select-HistoryPacketBaseline
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('^baseline\ packets.pcap$')
    $null = Wait-Until 'the baseline is shown and cannot be its own candidate' {
        (Find-Element "Baseline${dot}baseline packets.pcap") -and
            (Find-Element 'No matching files to compare')
    }
    $null = Press-FocusedKey 27
    $null = Wait-Until 'canceling the candidate returns to the current capture' {
        !(Find-Element 'Search diagnostic candidate') -and !(Find-Element 'Back to capture' $button) -and
            (Find-Element "Capture matches report${dot}24 bytes verified")
    }

    $field = Select-HistoryPacketBaseline
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('cnddt .pcapng$')
    $null = Wait-Until 'the compatible saved candidate matches by name and suffix' {
        Find-Element "candidate packets.pcapng    Packet capture${dot}Recent${dot}$afterPackets" $button
    }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'the completed selection closes the comparison picker' { !(Find-Element 'Search diagnostic candidate') }
    Wait-VerifiedPacketComparison

    $packetReportBackup = [IO.File]::ReadAllBytes($packetReports[1])
    try {
        [IO.File]::Copy($badPacketReport, $packetReports[1], $true)
        Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
        Choose-DiagnosticFileAction 'candidate packets.pcapng' 'Compare with baseline'
        Wait-PacketComparison
        $null = Wait-Until 'the stale After report warns while Before remains verified' {
            (Find-Element 'Before verified capture report') -and !(Find-Element 'After verified capture report') -and
                (Find-Element "After capture${dot}Saved capture report could not be verified${dot}File SHA-256 differs from the expected digest")
        }
        Invoke-Button (Find-Element 'Swap captures' $button)
        $null = Wait-Until 'the valid report and the warning follow their captures' {
            (Find-Element "Before${dot}candidate packets.pcapng${dot}PCAPNG") -and
                (Find-Element "After${dot}baseline packets.pcap${dot}PCAP") -and
                (Find-Element "Capture change${dot}-1 packets${dot}-20 captured bytes${dot}+0 truncated${dot}-20 original bytes") -and
                !(Find-Element 'Before verified capture report') -and (Find-Element 'After verified capture report') -and
                (Find-Element "Before capture${dot}Saved capture report could not be verified${dot}File SHA-256 differs from the expected digest")
        }
        Invoke-Button (Find-Element 'Back to capture' $button)
        $null = Wait-Until 'Back to capture opens the new baseline with its report warning' {
            !(Find-Element 'Back to capture' $button) -and (Find-Element $afterPackets) -and
                (Find-Element "Saved capture report could not be verified${dot}File SHA-256 differs from the expected digest")
        }
    } finally {
        [IO.File]::WriteAllBytes($packetReports[1], $packetReportBackup)
    }
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    Choose-DiagnosticFileAction 'candidate packets.pcapng' 'Compare with baseline'
    $null = Wait-Until 'restoring the report restores the After verification' { Find-Element 'After verified capture report' }
    Close-Artifact

    $folder = Join-Path $State 'Copied packet pair'
    $reversed = Join-Path $State 'Moved packet evidence'
    $ambiguous = Join-Path $State 'Ambiguous packet pair'
    foreach ($directory in @($folder, $reversed, $ambiguous)) {
        $null = [IO.Directory]::CreateDirectory($directory)
    }
    [IO.File]::Copy($beforePackets, (Join-Path $folder 'before.pcap'))
    [IO.File]::Copy($afterPackets, (Join-Path $folder 'after.pcapng'))
    [IO.File]::Copy($afterPackets, (Join-Path $reversed 'before.pcapng'))
    [IO.File]::Copy($beforePackets, (Join-Path $reversed 'after.pcap'))
    [IO.File]::Copy($beforePackets, (Join-Path $ambiguous 'before.pcap'))
    [IO.File]::Copy($beforePackets, (Join-Path $ambiguous 'after.pcap'))
    [IO.File]::Copy($afterPackets, (Join-Path $ambiguous 'before.pcapng'))

    Open-Artifact @('--open-packet-excerpts','"Copied packet pair"') 'Packet capture'
    Wait-ExcerptComparison
    $null = Wait-Until 'the imported pair enters history in order' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        $entry = Find-RecentArtifact $recent.entries @('Copied packet pair\before.pcap','Copied packet pair\after.pcapng')
        $entry -and [FixtureDialog]::SameFile($entry.paths[0], (Join-Path $folder 'before.pcap'))
    }
    Close-Artifact
    Open-Artifact @('--open-packet-capture','"saved packets.pcap"') 'Packet capture'
    $null = Wait-Until 'the original capture is the most recent picker location' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        (Find-Element "PCAP${dot}24 bytes") -and [FixtureDialog]::SameFile(
            $recent.entries[0].paths[0],
            (Join-Path $State 'saved packets.pcap'))
    }
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    Invoke-Button (Get-NativeMenuAction 'More diagnostic file actions' ('Open paired packet excerpts' + [char]0x2026))
    $dialog = Wait-Until 'owned packet excerpt folder picker' { Find-OwnedDialog 'Open paired packet excerpts' }
    Select-DialogItem $dialog 'Copied packet pair'
    $null = Wait-Until 'accept the packet excerpt folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-ExcerptComparison

    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    [IO.File]::WriteAllText($dropFixture, (ConvertTo-Json -InputObject @($ambiguous) -Compress))
    Invoke-Button (Wait-Until 'drop an ambiguous packet excerpt folder' { Find-Element 'Drop fixture diagnostic' $button })
    $null = Wait-Until 'the ambiguous replacement is rejected' {
        Find-Element 'The excerpt folder contains both before.pcap and before.pcapng'
    }
    Wait-ExcerptComparison
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    [IO.File]::WriteAllText($dropFixture, (ConvertTo-Json -InputObject @($reversed) -Compress))
    Invoke-Button (Wait-Until 'drop a copied packet excerpt folder' { Find-Element 'Drop fixture diagnostic' $button })
    Wait-ExcerptComparison -Reversed

    $zipPath = Join-Path $State 'shared packet excerpts.zip'
    $null = & $Cli pack-packet-excerpts $folder --output-file $zipPath
    if ($LASTEXITCODE -ne 0) { throw 'Could not prepare the ZIP drop fixture' }
    $received = Join-Path $State 'shared excerpts destination'
    $null = [IO.Directory]::CreateDirectory($received)
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    [IO.File]::WriteAllText($dropFixture, (ConvertTo-Json -InputObject @($zipPath) -Compress))
    Invoke-Button (Wait-Until 'drop a packet excerpt ZIP' { Find-Element 'Drop fixture diagnostic' $button })
    $dialog = Wait-Until 'owned extraction destination for a dropped ZIP' {
        Find-OwnedDialog 'Choose a folder for imported packet excerpts'
    }
    Select-DialogItem $dialog 'shared excerpts destination'
    $null = Wait-Until 'accept the extraction destination' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-ExcerptComparison
    if (!(Get-ChildItem -LiteralPath $received -Directory -Filter 'packet-excerpts-*')) {
        throw 'The dropped ZIP was not extracted to the selected folder'
    }

    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    $pairLabel = "Before + After${dot}Copied packet pair"
    Choose-DiagnosticFileAction $pairLabel 'Pin'
    $null = Wait-Until 'the original copied pair is pinned for the palette test' {
        $recent = Read-AtomicFixtureJson $history
        if (!$recent) { return }
        (Find-RecentArtifact $recent.entries @('Copied packet pair\before.pcap','Copied packet pair\after.pcapng')).pinned
    }
    Close-Artifact
    Open-Artifact @('--open-packet-capture','"saved packets.pcap"') 'Packet capture'
    $null = Wait-Until 'the original capture is ready before filtering history' { Find-Element "PCAP${dot}24 bytes" }
    Search-SavedDiagnostics '^missing-diagnostic$'
    $null = Wait-Until 'the history picker reports a query with no matches' {
        Find-Element 'No matching saved diagnostics'
    }
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Escape leaves the original capture open' {
        !(Find-Element 'Search saved diagnostics') -and (Find-Element "PCAP${dot}24 bytes")
    }

    Search-SavedDiagnostics 'cpdpr ^packet\ excerpts$ pinned after.pcapng$ !moved'
    $prefix = "$pairLabel    Packet excerpts${dot}Pinned${dot}"
    $expectedFolder = [FixtureDialog]::DirectoryPath($folder)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $seen = [System.Collections.Generic.List[string]]::new()
    try {
        $null = Wait-Until 'the pinned pair matches title, kind and member path' {
            $seen.Clear()
            foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
                $label = $item.Current.Name
                if ($label -like '*Packet excerpts*') { $seen.Add($label) }
                if (!$label.StartsWith($prefix, [StringComparison]::Ordinal)) { continue }
                $reportedFolder = $label.Substring($prefix.Length)
                if ([IO.Directory]::Exists($reportedFolder) -and
                    [FixtureDialog]::DirectoryPath($reportedFolder) -ieq $expectedFolder) {
                    return $true
                }
            }
        }
    } catch {
        throw "$_ Expected directory [$expectedFolder]. Observed excerpt results [$($seen -join ' | ')]."
    }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'Enter closes the history picker' { !(Find-Element 'Search saved diagnostics') }
    Wait-ExcerptComparison
    Invoke-Button (Find-Element 'Return to diagnostics overview' $button)
    [IO.File]::WriteAllText($dropFixture, (ConvertTo-Json -InputObject @($paneCapture) -Compress))
    Invoke-Button (Wait-Until 'drop a pane comparison' { Find-Element 'Drop fixture diagnostic' $button })
    $null = Wait-Until 'the dropped archive shows its two saved sides' {
        (Find-Element 'Saved first') -and (Find-Element 'Saved second') -and (Find-Element 'Text differences')
    }
    Invoke-Button (Find-Element 'Close comparison' $button)
    $null = Wait-Until 'return to the overview after a drop' {
        !(Find-Element 'Close comparison' $button) -and (Find-Element 'Drop fixture diagnostic' $button) -and
            (Find-Element 'More diagnostic file actions' $button)
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Reopening diagnostics created a shell' }
} finally {
    Close-Artifact
}
