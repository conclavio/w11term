[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$command = Join-Path $fixture 'triage-command'
$ssh = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($ssh.user)@$($ssh.host):$($ssh.port)`nHost key $($ssh.host_key)"
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$back = 'Go back in active view'

function Write-Reading($Time, $Available) {
    $lines = @(
        'w11term-health-v1', "uptime`t$Time", "load`t0.1`t0.2`t0.3", "cpu`tcpu`t100`t0`t0`t400",
        "memory`tMemTotal`t8192", "memory`tMemFree`t$Available", "memory`tMemAvailable`t$Available", 'end'
    )
    $processes = "process-units`t$Time`t100`t4096`nprocess`t42`t7`t2`t0`t256`tworker`nprocess-end`tcomplete`n"
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), $processes)
    [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), ($lines -join "`n") + "`n")
}

function Wait-HealthHistory {
    $null = Wait-Until 'expanded Memory retains the earlier peak beside the current reading' {
        $memory = Get-NativeExpander 'Memory'
        $memory -and $memory.Current.ExpandCollapseState -eq 'Expanded' -and
            (Find-Element '6.0 MiB available of 8.0 MiB') -and
            (Find-Element "RAM used history${dot}Peak 75%") -and
            !(Find-Element 'Run triage' $button) -and !(Find-Element 'Triage samples')
    } 20
}

function Open-HealthTriage {
    Invoke-NativeMenuAction 'SSH Health options' ('Review Linux performance triage' + [char]0x2026)
    $null = Wait-Until 'a review for this SSH endpoint, without a previous report' {
        $run = Find-Element 'Run triage' $button
        $run -and $run.Current.IsEnabled -and (Find-Element 'Triage limit per stream') -and
            !(Find-Element 'Triage samples') -and (Find-Element $endpoint)
    }
}

function Wait-Report {
    $null = Wait-Until 'collected report with the original vmstat evidence' {
        (Find-Element $endpoint) -and (Find-Element '7 of 10 checks complete') -and
            (Find-Element 'Show evidence for Peak CPU busy' $button) -and
            (Find-Element 'Find in triage report' $button) -and !(Find-Element 'Run triage' $button)
    }
}

function Wait-NetworkDraft {
    $null = Wait-Until 'the packet draft selects the reported interface from the live list' {
        $device = Find-Element 'Linux network interface' $edit
        $review = Find-Element 'Review packet capture' $button
        $device -and $device.GetCurrentPattern($value).Current.Value -ceq 'lo' -and
            (Find-Element 'Capture interfaces' ([System.Windows.Automation.ControlType]::ComboBox)) -and
            $review -and $review.Current.IsEnabled
    }
}

Write-Reading '100.00' 2048
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $local = (Control @('list')).sessions[0].id
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    $null = Wait-Until '75 percent RAM in use' { Find-Element '2.0 MiB available of 8.0 MiB' }
    Write-Reading '105.00' 6144
    Set-NativeExpansion 'Memory' $true
    Wait-HealthHistory
    Open-HealthTriage
    Click $back
    Wait-HealthHistory
    Open-HealthTriage
    if ([IO.File]::Exists($command)) { throw 'Health started triage before confirmation' }
    # The fixture releases the supplied report unchanged when Stop arrives.
    $response = Join-Path $fixture 'triage-response'
    $stopped = [IO.File]::ReadAllText($response).Replace("`t124`n", "`t143`tstopped`n")
    $pidstat = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes(
        "09:40:00 UID PID %usr %system %guest %wait %CPU CPU Command`n" +
        "09:40:01 1000 42 78.00 2.00 0.00 0.00 80.00 1 worker`n"))
    $stopped = $stopped.Replace("pidstat`t1000`t2000`t0`t`t", "pidstat`t1000`t2000`t0`t$pidstat`t")
    # tcpdump recommends eth0. The busiest device in this report is lo.
    $interfaces = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes(
        "09:40:00 IFACE rxkB/s txkB/s`n" +
        "09:40:01 eth0 1.00 2.00`n" +
        "09:40:01 lo 14.00 12.00`n"))
    $stopped = $stopped.Replace("sar-dev`t1000`t2000`t0`t`t", "sar-dev`t1000`t2000`t0`t$interfaces`t")
    [IO.File]::WriteAllText($response, $stopped)
    [IO.File]::WriteAllText((Join-Path $fixture 'triage-wait-for-stop'), '')
    Click 'Run triage'
    $null = Wait-Until 'the SSH collection reports progress before switching panes' {
        (Find-Element '3 of 10 checks finished') -and (Find-Element 'Stop and keep report' $button)
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'the original collection is still running beside PowerShell' {
        (Find-Element '3 of 10 checks finished') -and (Find-Element 'Stop and keep report' $button).Current.IsEnabled
    }
    Click 'Stop and keep report'
    Wait-Report
    Wait-Focus $local
    $reportLink = "Return to triage source pane $remote"
    Invoke-Button (Wait-Until 'a stopped report links to the SSH shell that collected it' {
        if (Find-Element 'Stopped by request') { Find-Element $reportLink }
    })
    Wait-Focus $remote
    Wait-Report
    $null = Wait-Until 'the same stopped report is back at its source' {
        (Find-Element 'Stopped by request') -and !(Find-Element $reportLink)
    }

    Click 'Find in triage report'
    Set-Field 'Search triage output' '40 12 46'
    $matchLabel = "1 of 1${dot}vmstat${dot}stdout line 3"
    $null = Wait-Until 'one vmstat search result' { Find-Element $matchLabel }
    Click 'Inspect triage match'
    $null = Wait-Until 'original vmstat output at the selected line' {
        (Find-Element "vmstat${dot}stdout line 3") -and (Find-Element '3: 3 0 0 8 40 12 46 1 1')
    }
    Click $back
    $null = Wait-Until 'Back returns to the same search result' {
        (Find-Element $matchLabel) -and (Find-Element 'Inspect triage match' $button)
    }
    Click $back
    Wait-Report
    Click 'Inspect PID 42 in SSH Health'
    $null = Wait-Until 'the live report opens the verified worker in SSH Health' {
        (Find-Element '/usr/bin/worker') -and (Find-Element 'Back to Linux triage' $button)
    }
    Click $back
    Wait-Report
    $null = Wait-Until 'the original stopped report remains selected' {
        (Find-Element 'Stopped by request') -and (Find-Element 'Inspect PID 42 in SSH Health' $button)
    }
    Click "Profile worker${dot}PID 42${dot}80.0% peak CPU"
    $null = Wait-Until 'triage supplied worker to the CPU profile draft' {
        $target = Find-Element 'Linux process ID' $edit
        $target -and $target.GetCurrentPattern($value).Current.Value -eq '42'
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Invoke-Button (Wait-Until 'only the original SSH pane can review this process' {
        $review = Find-Element 'Review CPU profile' $button
        if ($review -and !$review.Current.IsEnabled) { Find-Element "Return to CPU profile source pane $remote" }
    })
    Wait-Focus $remote
    $null = Wait-Until 'the same process is ready for review' {
        (Find-Element 'Review CPU profile' $button).Current.IsEnabled
    }
    Click $back
    Wait-Report
    $null = Select-NativeComboItem 'Triage resources' 'Network' -Close
    Click 'Show evidence for Peak interface traffic'
    $evidence = "Evidence${dot}sar-dev output line 3"
    $null = Wait-Until 'network finding selects the peak sar row' { Find-Element $evidence }
    Click 'Review packet capture on lo'
    Wait-NetworkDraft
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Invoke-Button (Wait-Until 'the network draft remains pinned to its triage connection' {
        $review = Find-Element 'Review packet capture' $button
        if ($review -and !$review.Current.IsEnabled) { Find-Element "Return to packet capture source pane $remote" }
    })
    Wait-Focus $remote
    Wait-NetworkDraft
    $reviewTrace = Join-Path $fixture 'pcap-review-trace'
    if ((Get-Item -LiteralPath $reviewTrace).Length -ne 0) { throw 'Opening the draft started a packet review' }
    Click 'Review packet capture'
    $saveCapture = 'Capture and save' + [char]0x2026
    $null = Wait-Until 'review is a separate step before recording' {
        (Find-Element $saveCapture $button).Current.IsEnabled
    }
    Click 'List capture interfaces'
    Wait-NetworkDraft
    if (Find-Element $saveCapture $button) { throw 'Refreshing the interface list retained a stale plan' }
    Click $back
    $null = Wait-Until 'Back restores the network finding and its original evidence' {
        (Find-Element $evidence) -and (Find-Element 'Review packet capture on lo' $button) -and
            (Find-Element 'Stopped by request')
    }
    $null = Select-NativeComboItem 'Triage resources' 'CPU' -Close
    Wait-Report
    Click $back
    Wait-HealthHistory

    # A fresh review must neither retarget itself nor displace the last completed report.
    Open-HealthTriage
    $reviewLink = "Return to triage review source pane $remote"
    [IO.File]::WriteAllText($command, 'waiting for triage approval')
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Invoke-Button (Wait-Until 'the Health preview can return to its original SSH pane' {
        $run = Find-Element 'Run triage' $button
        if ($run -and !$run.Current.IsEnabled) { Find-Element $reviewLink }
    })
    Wait-Focus $remote
    $null = Wait-Until 'the original Health review is ready without starting a new collection' {
        $run = Find-Element 'Run triage' $button
        $run -and $run.Current.IsEnabled -and (Find-Element $endpoint) -and
            !(Find-Element $reviewLink) -and !(Find-Element 'Triage samples')
    }
    Click $back
    Wait-HealthHistory
    Open-HealthTriage
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'the SSH review cannot run from PowerShell' {
        $run = Find-Element 'Run triage' $button
        $run -and !$run.Current.IsEnabled
    }
    Click $back
    $null = Wait-Until 'Back on another pane goes to diagnostics' { Find-Element 'Diagnostics overview panel' }
    Click 'Open Linux performance triage activity'
    Wait-Report
    Wait-Focus $local
    if ([IO.File]::ReadAllText($command) -cne 'waiting for triage approval') {
        throw 'Returning to the Health review or restoring its previous report started triage'
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
