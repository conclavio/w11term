[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$samplePath = Join-Path $fixture 'health-sample'
$boot = '9bad41f7-3825-4cc5-b7e9-28eba53a1615'
$journal = 'Kernel journal for last OOM increase'
$recording = $null
$dot = ' ' + [char]0xb7 + ' '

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

function Click-OomControl([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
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

    Set-Sample $boot 105 9
    Invoke-Button (Wait-Until 'refresh is enabled' { Find-Element 'Refresh SSH Health' $button })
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
    if ((Control @('wait-ssh-connected','--pane',"$pane",'--timeout','3')).connection_generation -ne $generation) {
        throw 'The OOM workflow replaced the SSH connection'
    }

    Click-OomControl 'Close SSH Health'
    Set-Sample $boot 100 12
    $sampled = Join-Path $fixture 'oom-record-sampled'
    [IO.File]::WriteAllText((Join-Path $fixture 'health-mode'), 'oom-record')
    $timed = Join-Path $State 'oom-timed.json'
    $recordingArgs = @('--pid',"$($app.Id)",'ssh-health-record','--pane',"$pane",
        '--connection-generation',"$generation",'--seconds','5','--output-file',('"' + $timed + '"'))
    $recordingOutput = Join-Path $State 'recording.json'
    $recording = Start-Process -FilePath $Cli -ArgumentList $recordingArgs -WindowStyle Hidden -PassThru -RedirectStandardOutput $recordingOutput
    $null = Wait-Until 'the recording captured its first count' { Test-Path -LiteralPath $sampled }
    Set-Sample $boot 105 18
    if (!$recording.WaitForExit(20000)) { throw 'The timed recording did not return' }
    $recordingReply = Get-Content -Raw -LiteralPath $recordingOutput | ConvertFrom-Json
    if (!$recordingReply.ok -or $recordingReply.result.successful_samples -ne 2 -or ![IO.File]::Exists($timed)) {
        throw "Timed OOM recording failed: $($recordingReply | ConvertTo-Json -Compress)"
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
    Click-OomControl 'Back to interval'
    $null = Wait-Until 'return restores the OOM interval' { Find-Element ('Observed kernel OOM kills' + $dot + '6') }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)$([char]10)Visible text: $((Get-NativeTextLabels) -join ' | ')"
} finally {
    if ($recording -and !$recording.HasExited) { $recording.Kill(); $recording.WaitForExit() }
    Close-FixtureApp $app
}
