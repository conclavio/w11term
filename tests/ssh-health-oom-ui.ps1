[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/log-snapshot.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$samplePath = Join-Path $fixture 'health-sample'
$boot = '9bad41f7-3825-4cc5-b7e9-28eba53a1615'
$journal = 'Kernel journal for last OOM increase'
$recording = $null
$dot = ' ' + [char]0xb7 + ' '
$edit = [System.Windows.Automation.ControlType]::Edit
$saveBudget = 'Save OOM budget report' + [char]0x2026

function Set-Sample([string]$BootId, [int]$Uptime, [int]$Kills) {
    $records = @(
        'w11term-health-v1',
        "boot-id $BootId",
        "uptime $Uptime",
        'load 0 0 0',
        'cpu cpu 100 0 0 800',
        'memory MemTotal 8192',
        'memory MemFree 4096',
        "oom-kill $Kills",
        'end'
    ) | ForEach-Object { $_.Replace(' ', [string][char]9) }
    # The Health protocol uses LF on Linux.
    [IO.File]::WriteAllText($samplePath, (($records -join [char]10) + [char]10))
}

function Find-Reading([string]$Name, [string]$Value) {
    $labels = @(Get-NativeTextLabels)
    $index = [Array]::IndexOf($labels, $Name)
    $index -ge 0 -and $index + 1 -lt $labels.Count -and $labels[$index + 1] -ceq $Value
}

function Test-DisplayedBundle([string]$Expected) {
    # The file picker can return a different spelling of the same Windows path.
    $suffix = '\' + [IO.Path]::GetFileName($Expected)
    foreach ($label in Get-NativeTextLabels) {
        if ($label.EndsWith($suffix, [StringComparison]::OrdinalIgnoreCase) -and
            [FixtureDialog]::SameFile($Expected, $label)) {
            return $true
        }
    }
    return $false
}

function Click-OomControl([string]$Name) {
    $null = Wait-ProfileControl $Name $button -Invoke
}

function Wait-VictimRows([string]$Rows, [int]$Index = 0, [int]$Line = 0) {
    Wait-Until "snapshot match $Index with original rows $Rows and filter 891" {
        try {
            $field = Find-ReaderItem 'Filter log snapshot'
            if (!$field -or $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne '891') { return }
            $visible = Read-DisplayedHealthLog $readerWindow
            # Each page replaces the scroll viewport and its text provider.
            if (!$visible) { return }
            $numbers = [regex]::Matches([string]$visible, '(\d+)\s+kernel:') | ForEach-Object { $_.Groups[1].Value }
            if (($numbers -join ',') -cne $Rows -or $visible -notlike '*pid=891*' -or
                $visible -notlike '*Killed process 891*') { return }
            if ($Index -eq 0) {
                if ((Find-ReaderItem 'Show match context').Current.IsEnabled -and !(Find-ReaderItem 'Back to matches')) {
                    return $visible
                }
                return
            }
            $prev = Find-ReaderItem 'Previous match'
            $next = Find-ReaderItem 'Next match'
            if ($prev -and $next -and $prev.Current.IsEnabled -eq ($Index -gt 1) -and
                $next.Current.IsEnabled -eq ($Index -lt 2) -and (Find-ReaderItem 'Back to matches').Current.IsEnabled -and
                !(Find-ReaderItem 'Show match context') -and (Find-ReaderItem "Match $Index of 2${dot}Line $Line")) {
                return $visible
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Save-OomEvidence([string]$Name) {
    $path = Join-Path $State $Name
    Click-OomControl ('Save OOM evidence bundle' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save OOM evidence bundle'
    Enter-OpenDialogPath $dialog $path
    $null = Wait-Until 'save the OOM evidence path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the verified bundle is published' { [IO.File]::Exists($path) }
    $path
}

Set-Sample $boot 100 7
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),
    '--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    $null = Wait-Until 'initial Health sample' { Find-Element 'Memory' }
    Set-NativeExpansion 'Memory' $true
    $null = Wait-Until 'first boot total without an OOM incident link' {
        (Find-Reading 'Kernel OOM kills since boot' '7') -and !(Find-Element $journal $button)
    }

    Set-NativeExpansion 'Memory' $false
    if (Find-Element '7 OOM kills in history') { throw 'The boot total was counted as a new incident' }
    Set-Sample $boot 105 9
    Invoke-Button (Wait-Until 'refresh is enabled' { Find-Element 'Refresh SSH Health' $button })
    $null = Wait-Until 'collapsed Memory flags only kills observed since the baseline' {
        Find-Element '2 OOM kills in history'
    }
    Set-NativeExpansion 'Memory' $true
    $null = Wait-Until 'the observed increase is associated with the original boot' {
        (Find-Reading 'Kernel OOM kills since boot' '9') -and (Find-Reading 'Last observed OOM increase' '2')
    }
    Invoke-Button (Wait-Until 'refresh again' { Find-Element 'Refresh SSH Health' $button })
    $null = Wait-Until 'a quiet sample keeps the recent event link' {
        (Find-Reading 'Kernel OOM kills since previous sample' '0') -and
            (Find-Reading 'Last observed OOM increase' '2') -and (Find-Element $journal $button)
    }

    $snapshot = Join-Path $State 'oom-health.json'
    $reply = Control @('ssh-health-snapshot','--pane',"$pane",'--connection-generation',"$generation",
        '--output-file',$snapshot)
    if ($reply.snapshot_path -cne $snapshot) {
        throw 'The CLI did not return its saved snapshot path'
    }
    $saved = Get-Content -Raw -LiteralPath $snapshot | ConvertFrom-Json
    if ($saved.memory.oom_kills_since_boot -ne 9 -or $saved.memory.oom_kills_since_previous_sample -ne 0) {
        throw 'The saved snapshot omitted the sampled OOM counters'
    }

    $rolling = Join-Path $State 'oom-rolling.json'
    $null = Control @('ssh-health-history','--pane',"$pane",'--connection-generation',"$generation",
        '--output-file',$rolling)
    $rollingReport = Get-Content -Raw -LiteralPath $rolling | ConvertFrom-Json
    $liveIncreases = @($rollingReport.buckets | Where-Object oom_increase)
    if ($liveIncreases.Count -ne 1 -or $liveIncreases[0].oom_increase.kills -ne 2) {
        throw 'The rolling history lost the increase or counted it again on a quiet refresh'
    }

    Click-OomControl $journal
    $null = Wait-Until 'the kernel journal shows the OOM evidence' {
        (Find-Element 'Back to SSH Health' $button) -and
            (Read-DisplayedHealthLog $window) -like '*Out of memory: Killed process 891*'
    }
    Click-OomControl 'Pop out log snapshot'
    $reader = Wait-LogSnapshot 'Kernel journal' 'Killed process 891'
    Assert-ReaderContrast $reader
    $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
    # The oom-kill metadata and the victim log are lines 4 and 5. Each
    # context view starts two original lines before the selected match.
    Set-ReaderFilter '891'
    $victims = Wait-VictimRows '4,5'
    Invoke-Button (Find-ReaderItem 'Show match context')
    $firstContext = Wait-VictimRows '2,3,4,5' 1 4
    Invoke-Button (Find-ReaderItem 'Next match')
    $null = Wait-VictimRows '3,4,5' 2 5
    Invoke-Button (Find-ReaderItem 'Previous match')
    if ((Wait-VictimRows '2,3,4,5' 1 4) -cne $firstContext) { throw 'Previous match lost the first context' }
    Invoke-Button (Find-ReaderItem 'Back to matches')
    if ((Wait-VictimRows '4,5') -cne $victims) { throw 'Back to matches changed the filtered log' }
    Set-ReaderFilter 'Killed process 891'
    $null = Wait-Until 'snapshot shows only the matching victim' {
        $visible = Read-DisplayedHealthLog $readerWindow
        $visible -like '*Killed process 891*' -and $visible -notlike '*memory: usage 49152kB*'
    }
    Set-ReaderFilter 'no-such-fixture-line'
    $null = Wait-Until 'snapshot displays an explicit empty result' {
        (Find-ReaderItem 'No matching lines') -and !(Read-DisplayedHealthLog $readerWindow)
    }
    Set-ReaderFilter ''
    $null = Wait-Until 'clearing the snapshot filter restores the retained log' {
        $visible = Read-DisplayedHealthLog $readerWindow
        $visible -like '*memory: usage 49152kB*' -and $visible -like '*Killed process 891*' -and
            !(Find-ReaderItem 'No matching lines')
    }
    $toggle = [System.Windows.Automation.TogglePattern]::Pattern
    (Find-ReaderItem 'Regex').GetCurrentPattern($toggle).Toggle()
    Set-ReaderFilter 'killed process 89[1]'
    $null = Wait-Until 'regex search ignores case by default' {
        (Read-DisplayedHealthLog $readerWindow) -like '*Killed process 891*'
    }
    (Find-ReaderItem 'Match case').GetCurrentPattern($toggle).Toggle()
    $null = Wait-Until 'case-sensitive regex excludes the capital K' { Find-ReaderItem 'No matching lines' }
    (Find-ReaderItem 'Log line number or timestamp').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('5')
    Invoke-Button (Wait-Until 'the reader accepts a line number' {
        $go = Find-ReaderItem 'Go to line'
        if ($go.Current.IsEnabled) { $go }
    })
    $null = Wait-Until 'line jump clears the filter and shows the requested original line' {
        $visible = Read-DisplayedHealthLog $readerWindow
        $visible -like '*Killed process 891*' -and $visible -notlike '*memory: usage 49152kB*' -and
            (Find-ReaderItem 'First page').Current.IsEnabled
    }
    Invoke-Button (Find-ReaderItem 'First page')
    $null = Wait-Until 'First page returns to the beginning' {
        (Read-DisplayedHealthLog $readerWindow) -like '*memory: usage 49152kB*'
    }
    $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    $liveBundle = Save-OomEvidence 'live incident.w11oom'
    $live = & $Cli unpack-ssh-oom-evidence $liveBundle --output-dir (Join-Path $State 'live evidence') | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$live.ok -or $live.result.evidence.oom_increase.kills -ne 2 -or
        [IO.File]::ReadAllText($live.result.journal_file) -notlike '*Out of memory: Killed process 891*') {
        throw 'The GUI did not save the displayed live incident'
    }
    $bytes = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes(([string][char]13 + [char]10) + 'ssh-alive-during-oom-report'))
    $null = Control @('send-text','--pane',"$pane",'--no-paste','--base64',$bytes)
    Wait-Text $pane 'ssh-alive-during-oom-report'
    Invoke-Button (Find-Element 'Back to SSH Health' $button)

    Set-Sample '9bad41f7-3825-4cc5-b7e9-28eba53a1616' 5000 17
    Invoke-Button (Wait-Until 'refresh after the new boot' { Find-Element 'Refresh SSH Health' $button })
    $null = Wait-Until 'the different boot resets the incident even with higher uptime and counter' {
        (Find-Reading 'Kernel OOM kills since boot' '17') -and
            !(Find-Element 'Last observed OOM increase') -and !(Find-Element $journal $button)
    }
    Set-NativeExpansion 'Memory' $false
    if ((Find-Element '2 OOM kills in history') -or (Find-Element '17 OOM kills in history')) {
        throw 'The new boot retained or invented an OOM warning'
    }
    if ((Control @('wait-ssh-connected','--pane',"$pane",'--timeout','3')).connection_generation -ne $generation) {
        throw 'The OOM workflow replaced the SSH connection'
    }

    Click-OomControl 'Close SSH Health'
    Set-Sample $boot 100 12
    $sampled = Join-Path $fixture 'oom-record-sampled'
    [IO.File]::WriteAllText((Join-Path $fixture 'health-mode'), 'oom-record')
    $timed = Join-Path $State 'oom-timed.json'
    $autoBundle = Join-Path $State 'recorded incident.w11oom'
    $recordingArgs = @('--pid',"$($app.Id)",'ssh-health-record','--pane',"$pane",
        '--connection-generation',"$generation",'--seconds','5','--output-file',('"' + $timed + '"'),
        '--oom-evidence-file',('"' + $autoBundle + '"'))
    $recordingOutput = Join-Path $State 'recording.json'
    $recording = Start-Process -FilePath $Cli -ArgumentList $recordingArgs -WindowStyle Hidden -PassThru -RedirectStandardOutput $recordingOutput
    # Keep the original process handle so Windows reports the exit code after it stops.
    $null = $recording.Handle
    $null = Wait-Until 'the recording captured its first count' { Test-Path -LiteralPath $sampled }
    Set-Sample $boot 105 18
    if (!$recording.WaitForExit(20000)) { throw 'The timed recording did not return' }
    $recordingReply = Get-Content -Raw -LiteralPath $recordingOutput | ConvertFrom-Json
    if ($recording.ExitCode -ne 0 -or !$recordingReply.ok -or $recordingReply.result.successful_samples -ne 2 -or
        ![IO.File]::Exists($timed) -or $recordingReply.result.oom_evidence.status -cne 'saved' -or
        $recordingReply.result.oom_evidence.path -cne $autoBundle -or $recordingReply.result.oom_evidence.oom_increase.kills -ne 6) {
        throw "Timed OOM recording failed: $($recordingReply | ConvertTo-Json -Compress)"
    }
    $automatic = & $Cli unpack-ssh-oom-evidence $autoBundle --output-dir (Join-Path $State 'automatic evidence') | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$automatic.ok -or $automatic.result.evidence.seconds_before_latest_interval -ne 0 -or
        [IO.File]::ReadAllText($automatic.result.journal_file) -notlike '*Out of memory: Killed process 891*' -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($automatic.result.history_file)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($timed))) {
        throw 'The timed command did not bundle the captured journal and exact saved history'
    }
    $timedReport = Get-Content -Raw -LiteralPath $timed | ConvertFrom-Json
    $timedIncreases = @($timedReport.buckets | Where-Object oom_increase)
    if ($timedIncreases.Count -ne 1 -or $timedReport.buckets[-1].oom_increase.kills -ne 6) {
        throw 'The timed recording did not place the increase in its ending bucket'
    }
    $check = & $Cli check-ssh-health-oom $timed --max-kills 6 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $check.outcome -cne 'passed' -or $check.observed_kills -ne 6 -or
        $check.first_sample.oom_kills_since_boot -ne 12 -or $check.last_sample.oom_kills_since_boot -ne 18) {
        throw "Unexpected recorded OOM budget: $($check | ConvertTo-Json -Depth 6 -Compress)"
    }
    $quietBundle = Join-Path $State 'quiet evidence.w11oom'
    $quiet = Control @('ssh-health-record','--pane',"$pane",'--connection-generation',"$generation",
        '--seconds','5','--oom-evidence-file',$quietBundle)
    if ($quiet.oom_evidence.status -cne 'no-recorded-increase' -or $quiet.successful_samples -ne 2 -or
        !$quiet.history -or [IO.File]::Exists($quietBundle)) {
        throw "A quiet recording did not retain its history without a bundle: $($quiet | ConvertTo-Json -Compress)"
    }

    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',$timed)
    Set-NativeExpansion 'Inspect interval' $true
    $savedJournal = 'Kernel journal for this OOM increase'
    $null = Wait-Until 'the reopened recording shows the event and its journal link' {
        (Find-Element ('Observed kernel OOM kills' + $dot + '6')) -and (Find-Element $savedJournal $button)
    }
    Click-OomControl $savedJournal
    $null = Wait-Until 'the reopened recording opens the captured boot window' {
        (Find-Element 'Back to interval' $button) -and
            (Read-DisplayedHealthLog $window) -like '*Out of memory: Killed process 891*'
    }
    $heldHistory = Join-Path $State 'held history.json'
    [IO.File]::Move($timed, $heldHistory)
    try {
        $guiBundle = Save-OomEvidence 'saved incident.w11oom'
        $savedEvidence = & $Cli unpack-ssh-oom-evidence $guiBundle --output-dir (Join-Path $State 'saved evidence') | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or !$savedEvidence.ok -or $savedEvidence.result.evidence.oom_increase.kills -ne 6 -or
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($savedEvidence.result.history_file)) -cne
            [Convert]::ToBase64String([IO.File]::ReadAllBytes($heldHistory))) {
            throw 'The bundle did not preserve the already loaded history'
        }
    } finally {
        [IO.File]::Move($heldHistory, $timed)
    }
    Click-OomControl 'Back to interval'
    $null = Wait-Until 'return restores the OOM interval' { Find-Element ('Observed kernel OOM kills' + $dot + '6') }
    Set-NativeExpansion 'Inspect interval' $false
    Set-NativeExpansion 'OOM kill budget' $true
    $null = Wait-Until 'the default zero-kill budget shows the six recorded kills' {
        (Find-Element 'OOM budget exceeded') -and (Find-Element "Observed OOM kills 6${dot}Limit 0")
    }
    $limit = Wait-Until 'the budget is editable' { Find-Element 'Maximum OOM kills' $edit }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $limit.GetCurrentPattern($value).SetValue('-1')
    $null = Wait-Until 'an invalid limit disables export' {
        (Find-Element 'Enter a nonnegative whole number of OOM kills.') -and !(Find-Element $saveBudget $button)
    }
    $limit.GetCurrentPattern($value).SetValue('6')
    $null = Wait-Until 'the exact inclusive limit passes' {
        (Find-Element 'OOM budget passed') -and (Find-Element "Observed OOM kills 6${dot}Limit 6")
    }
    Click-OomControl $saveBudget
    $dialog = Wait-OwnedDialog 'Save OOM budget report'
    $guiBudget = Join-Path $State 'gui-oom-budget.json'
    $cliBudget = Join-Path $State 'cli-oom-budget.json'
    Enter-OpenDialogPath $dialog $guiBudget
    $null = Wait-Until 'confirm the OOM budget file path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the saved report appears' { [IO.File]::Exists($guiBudget) }
    $null = & $Cli check-ssh-health-oom $timed --max-kills 6 --output-file $cliBudget
    if ($LASTEXITCODE -ne 0 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($guiBudget)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliBudget))) {
        throw 'The sidebar report differs from the CLI budget report'
    }

    # Older histories can carry an incident even when neither raw counter was retained.
    $legacy = Join-Path $State 'oom-without-counters.json'
    $timedReport.buckets | ForEach-Object { $_.PSObject.Properties.Remove('oom_kills_since_boot') }
    [IO.File]::WriteAllText($legacy, ($timedReport | ConvertTo-Json -Depth 12))
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',$legacy)
    Set-NativeExpansion 'OOM kill budget' $true
    $null = Wait-Until 'an older history displays the missing counter and offers an inconclusive report' {
        (Find-Element 'OOM budget inconclusive') -and (Find-Element 'The first or last sample has no OOM counter.') -and
            (Find-Element $saveBudget $button)
    }

    # The other capture has a recorded increase, but the active SSH pane cannot match its port.
    $other = Join-Path $State 'oom-other-port.json'
    $timedReport.endpoint.port = if ($timedReport.endpoint.port -eq 22) { 2222 } else { 22 }
    [IO.File]::WriteAllText($other, ($timedReport | ConvertTo-Json -Depth 12))
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history',
        '--file',$other,'--compare-with',$timed)
    Set-NativeExpansion 'Compare OOM kills' $true
    $count = 'Kernel OOM kills during retained samples 6'
    $unavailable = 'Kernel OOM count unavailable' + $dot + 'The first or last sample has no OOM counter.'
    $beforeJournal = 'Kernel journal for Before OOM'
    $afterJournal = 'Kernel journal for After OOM'
    $null = Wait-Until 'each side reports its own count and only the active SSH match offers a journal' {
        (Find-Element ('Before' + $dot + $unavailable)) -and (Find-Element ('After' + $dot + $count)) -and
            !(Find-Element $beforeJournal $button) -and (Find-Element $afterJournal $button)
    }
    Click-OomControl 'Swap Before and After histories'
    $null = Wait-Until 'swapping also swaps the count and journal action' {
        (Find-Element ('Before' + $dot + $count)) -and (Find-Element ('After' + $dot + $unavailable)) -and
            (Find-Element $beforeJournal $button) -and !(Find-Element $afterJournal $button)
    }
    Click-OomControl $beforeJournal
    $increase = $timedIncreases[0].oom_increase
    $start = [DateTimeOffset]::Parse($increase.from).ToUnixTimeSeconds()
    $end = [DateTimeOffset]::Parse($increase.observed_at).ToUnixTimeSeconds() + 1
    $dateFormat = 'yyyy-MM-dd HH:mm:ss zzz'
    $from = [DateTimeOffset]::FromUnixTimeSeconds($start).ToLocalTime().ToString($dateFormat)
    $to = [DateTimeOffset]::FromUnixTimeSeconds($end).ToLocalTime().ToString($dateFormat)
    $null = Wait-Until 'the selected side opens the exact saved sample window on its boot' {
        (Find-Element ('Kernel journal' + $dot + 'historical range')) -and
            (Find-Element ("From $from" + $dot + "Before $to")) -and
            (Read-DisplayedHealthLog $window) -like '*Out of memory: Killed process 891*'
    }
    $comparedBundle = Save-OomEvidence 'compared incident.w11oom'
    $compared = & $Cli unpack-ssh-oom-evidence $comparedBundle --output-dir (Join-Path $State 'compared evidence') | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$compared.ok -or $compared.result.evidence.oom_increase.kills -ne 6 -or
        $compared.result.evidence.seconds_before_latest_interval -ne 0) {
        throw 'The GUI did not export the selected side of the swapped comparison'
    }
    Click-OomControl 'Back to history comparison'
    $null = Wait-Until 'return restores expanded evidence in the swapped order' {
        (Find-Element ('Before' + $dot + $count)) -and (Find-Element $beforeJournal $button)
    }

    $multiple = Join-Path $State 'oom-two-increases.json'
    $two = Get-Content -Raw -LiteralPath $timed | ConvertFrom-Json
    $first = $two.buckets[-2].last_sampled_at
    $older = @{
        kills = 2
        from = [DateTimeOffset]::Parse($first).AddSeconds(-1).ToString('o')
        observed_at = $first
    }
    $two.buckets[-2] | Add-Member -NotePropertyName oom_increase -NotePropertyValue $older
    [IO.File]::WriteAllText($multiple, ($two | ConvertTo-Json -Depth 12))
    $captured = Join-Path $State 'oom-kernel.txt'
    $captureArgs = @('ssh-health-oom-log','--pane',"$pane",'--connection-generation',"$generation")
    $receipt = Control ($captureArgs + @('--history',$multiple,'--output-file',$captured))
    $snapshot = [IO.File]::ReadAllLines($captured)
    if ($receipt.seconds_before_latest_interval -ne 0 -or $receipt.oom_increase.kills -ne 6 -or
        $receipt.source -cne 'Kernel journal' -or $receipt.snapshot_path -cne $captured -or
        $snapshot -cnotcontains ('Journal boot' + $dot + $boot.Replace('-', '')) -or
        -not ($snapshot -like '*Out of memory: Killed process 891*')) {
        throw "The latest CLI capture lost the range, boot, or journal evidence: $($receipt | ConvertTo-Json -Compress)"
    }
    $olderPath = Join-Path $State 'oom-older.txt'
    $receipt = Control ($captureArgs + @('--history',$multiple,'--seconds-before-latest','5',
        '--original-timestamps','--output-file',$olderPath))
    if ($receipt.seconds_before_latest_interval -ne 5 -or $receipt.oom_increase.kills -ne 2 -or
        [IO.File]::ReadAllLines($olderPath) -cnotcontains 'Original log timestamps') {
        throw "The CLI did not select the older recorded interval: $($receipt | ConvertTo-Json -Compress)"
    }
    $bundle = Join-Path $State 'older incident.w11oom'
    $packed = & $Cli pack-ssh-oom-evidence $multiple $olderPath --seconds-before-latest 5 --output-file $bundle | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$packed.ok -or $packed.result.evidence.oom_increase.kills -ne 2) {
        throw "The captured journal could not be bundled: $($packed | ConvertTo-Json -Compress)"
    }
    $restoredPath = Join-Path $State 'restored incident'
    $restored = & $Cli unpack-ssh-oom-evidence $bundle --output-dir $restoredPath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$restored.ok -or $restored.result.evidence.seconds_before_latest_interval -ne 5 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($restored.result.history_file)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($multiple)) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($restored.result.journal_file)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($olderPath))) {
        throw 'The OOM incident bundle did not restore both captured files and the selected bucket'
    }
    $rejected = Join-Path $State 'must-not-write.txt'
    foreach ($case in @(
        @{ File = $other; Age = '0'; Error = '*does not match the history endpoint*' },
        @{ File = $multiple; Age = '10'; Error = '*has no recorded OOM increase*' },
        @{ File = $multiple; Age = '1'; Error = '*in 5-second steps*' }
    )) {
        $failure = & $Cli --pid $app.Id @captureArgs --history $case.File --seconds-before-latest $case.Age --output-file $rejected | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $failure.ok -or $failure.error -notlike $case.Error -or [IO.File]::Exists($rejected)) {
            throw "The invalid capture was accepted: $($failure | ConvertTo-Json -Compress)"
        }
    }

    [IO.File]::Delete($sampled)
    [IO.File]::WriteAllText((Join-Path $fixture 'oom-journal-boot'), '9bad41f738254cc5b7e928eba53a1699')
    Set-Sample $boot 200 18
    $preserved = Join-Path $State 'preserved history.json'
    $failedBundle = Join-Path $State 'unavailable journal.w11oom'
    $failedOutput = Join-Path $State 'failed-evidence.json'
    $failedArgs = @('--pid',"$($app.Id)",'ssh-health-record','--pane',"$pane",
        '--connection-generation',"$generation",'--seconds','5','--output-file',('"' + $preserved + '"'),
        '--oom-evidence-file',('"' + $failedBundle + '"'))
    $recording = Start-Process -FilePath $Cli -ArgumentList $failedArgs -WindowStyle Hidden -PassThru -RedirectStandardOutput $failedOutput
    $null = $recording.Handle
    $null = Wait-Until 'the failure-path recording captured its first count' { Test-Path -LiteralPath $sampled }
    Set-Sample $boot 205 19
    if (!$recording.WaitForExit(20000)) { throw 'The failed journal capture did not return' }
    $partial = Get-Content -Raw -LiteralPath $failedOutput | ConvertFrom-Json
    if ($recording.ExitCode -ne 1 -or !$partial.ok -or $partial.result.oom_evidence.status -cne 'failed' -or
        !$partial.result.oom_evidence.error -or $partial.result.history_path -cne $preserved -or
        ![IO.File]::Exists($preserved) -or [IO.File]::Exists($failedBundle)) {
        throw "A journal failure did not preserve the completed history: $($partial | ConvertTo-Json -Compress)"
    }

    Close-FixtureApp $app
    $app = $null
    [IO.File]::Delete($multiple)
    [IO.File]::Delete($olderPath)
    $app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-oom-evidence',('"' + $bundle + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'offline-oom.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'the offline bundle opens at its selected older interval' {
        (Find-Element 'SSH OOM evidence') -and (Find-Element ('Observed kernel OOM kills' + $dot + '2')) -and
            (Find-Element 'Open bundled kernel journal' $button)
    }
    $null = Wait-Until 'the offline window control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening the bundle created a terminal session' }
    Set-NativeExpansion 'Kernel journal victims' $true
    $null = Wait-Until 'the offline bundle describes the recognized victim separately from the counter' {
        (Find-Element ('Recognized kill records' + $dot + '1')) -and
            (Find-Element ('fixture' + $dot + 'PID 891' + $dot + 'Memory cgroup OOM')) -and
            (Find-Element 'Task cgroup /system.slice/fixture.service') -and
            (Find-Element 'RSS 1.0 MiB') -and
            (Find-Element ('Memory usage 48.0 MiB / 48.0 MiB' + $dot + 'Kernel failcnt 15')) -and
            (Find-Element ('Swap usage 0 B / 0 B' + $dot + 'Kernel failcnt 2'))
    }
    Click-OomControl 'Open OOM limit journal line 1'
    $null = Wait-Until 'the cgroup reading opens its exact kernel source' {
        (Find-Element 'Opened at line 1') -and
            (Read-DisplayedHealthLog $window) -like '*memory: usage 49152kB, limit 49152kB, failcnt 15*'
    }
    Click-OomControl 'Return to SSH OOM evidence'
    Click-OomControl 'Open OOM journal line 5'
    $null = Wait-Until 'the kernel journal opens without its original file or an SSH connection' {
        (Find-Element 'Saved SSH log snapshot') -and (Find-Element 'Return to SSH OOM evidence' $button) -and
            (Find-Element 'Opened at line 5') -and
            (Read-DisplayedHealthLog $window) -like '*Out of memory: Killed process 891*'
    }
    $find = Wait-Until 'the bundled journal can be searched' { Find-Element 'Find in ssh log snapshot' $edit }
    $find.GetCurrentPattern($value).SetValue('Killed process 891')
    Click-OomControl 'Find'
    $null = Wait-Until 'the journal search finds the incident' { Find-Element ('Match 1 of 1' + $dot + 'line 5') }
    Click-OomControl 'Return to SSH OOM evidence'
    $null = Wait-Until 'return restores the bundled interval and journal action' {
        (Find-Element ('Observed kernel OOM kills' + $dot + '2')) -and
            (Find-Element 'Open OOM journal line 5' $button) -and (Find-Element 'Open bundled kernel journal' $button)
    }

    Click-OomControl 'Return to diagnostics overview'
    Click-OomControl ('Open saved diagnostic' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $picker $bundle
    $null = Wait-Until 'open the picked OOM bundle' { [FixtureDialog]::ClickButton($picker, 1) }
    $null = Wait-Until 'the diagnostic picker opens the bundled incident' {
        (Find-Element 'SSH OOM evidence') -and (Find-Element ('Observed kernel OOM kills' + $dot + '2'))
    }

    Click-OomControl 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026)
    foreach ($source in @(@{Title='Choose baseline diagnostic'; Path=$bundle},
                          @{Title='Choose after SSH OOM evidence bundle'; Path=$autoBundle})) {
        $picker = Wait-OwnedDialog $source.Title
        Enter-OpenDialogPath $picker $source.Path
        $null = Wait-Until 'accept the OOM comparison input' { [FixtureDialog]::ClickButton($picker, 1) }
    }
    $null = Wait-Until 'the offline comparison groups the victim while keeping both counters' {
        (Find-Element 'SSH OOM evidence comparison') -and (Find-Element ('Victim groups' + $dot + '1')) -and
            (Find-Element ('Before observed kernel OOM kills' + $dot + '2')) -and
            (Find-Element ('After observed kernel OOM kills' + $dot + '6')) -and
            (Find-Element ('Before 1' + $dot + 'Peak RSS 1.0 MiB' + $dot + 'After 1' + $dot + 'Peak RSS 1.0 MiB')) -and
            (Find-Element ('After first dump' + $dot + 'Memory usage 48.0 MiB / 48.0 MiB' + $dot + 'Kernel failcnt 15'))
    }
    Click-OomControl 'Open After OOM journal line 1'
    $null = Wait-Until 'the After link opens the correct bundle at line 1' {
        (Find-Element 'Opened at line 1') -and (Test-DisplayedBundle $autoBundle)
    }
    $null = Wait-Until 'the After journal contains the original cgroup reading' {
        (Read-DisplayedHealthLog $window) -like '*memory: usage 49152kB, limit 49152kB, failcnt 15*'
    }
    Click-OomControl 'Return to SSH OOM evidence comparison'
    Click-OomControl 'Open Before OOM journal line 5'
    $null = Wait-Until 'the Before link opens the correct bundle at line 5' {
        (Find-Element 'Opened at line 5') -and (Test-DisplayedBundle $bundle)
    }
    $null = Wait-Until 'the Before journal contains the original victim record' {
        (Read-DisplayedHealthLog $window) -like '*Killed process 891*'
    }
    Click-OomControl 'Return to SSH OOM evidence comparison'
    Click-OomControl 'Swap Before and After OOM evidence'
    $null = Wait-Until 'swapping changes the counter and captured bundle shown on each side' {
        (Find-Element ('Before observed kernel OOM kills' + $dot + '6')) -and
            (Find-Element ('After observed kernel OOM kills' + $dot + '2'))
    }
    Click-OomControl 'Open Before OOM journal line 5'
    $null = Wait-Until 'the swapped Before link follows the correct journal' {
        (Find-Element 'Opened at line 5') -and (Test-DisplayedBundle $autoBundle)
    }
    Click-OomControl 'Return to SSH OOM evidence comparison'
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $reopened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-oom-evidence',
        '--file',$bundle,'--compare-with',$autoBundle)
    if (!$reopened.comparison -or (Control @('list')).sessions.Count -ne 0) {
        throw 'The control request did not open an offline OOM comparison'
    }
    $null = Wait-Until 'the control request restores the original comparison order' {
        (Find-Element ('Before observed kernel OOM kills' + $dot + '2')) -and
            (Find-Element ('After observed kernel OOM kills' + $dot + '6'))
    }

    $corrupt = Join-Path $State 'corrupt incident.w11oom'
    $bytes = [IO.File]::ReadAllBytes($bundle)
    $bytes[-1] = $bytes[-1] -bxor 1
    [IO.File]::WriteAllBytes($corrupt, $bytes)
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $failure = & $Cli --pid $app.Id open-diagnostic --window $windowId --kind health-oom-evidence --file $corrupt | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $failure.ok -or $failure.error -notlike '*checksum does not match*') {
        throw "Diagnostics accepted corrupt OOM evidence: $($failure | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'a corrupt bundle cannot open a journal' {
        (Find-Element 'The bundled kernel journal checksum does not match') -and
            !(Find-Element 'Open bundled kernel journal' $button)
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)$([char]10)Visible text: $((Get-NativeTextLabels) -join ' | ')"
} finally {
    if ($recording -and !$recording.HasExited) { $recording.Kill(); $recording.WaitForExit() }
    Close-FixtureApp $app
}
