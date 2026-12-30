[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/triage-reading.ps1')
$cpuColumns = 'CPU user nice system idle iowait irq softirq steal guest guest_nice'
$interfaceColumns = 'Interface RX_bytes RX_packets RX_errs RX_drop RX_fifo RX_frame RX_compressed RX_multicast TX_bytes TX_packets TX_errs TX_drop TX_fifo TX_colls TX_carrier TX_compressed'
$dot = ' ' + [char]0xb7 + ' '
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$checkName = 'Check installation options'
$sysstat = 'Copy apt-get install sysstat'
$insert = 'Insert apt-get install sysstat at SSH prompt'
$strace = 'Copy apt-get install strace'
$inspect = 'Inspect PID 42 in SSH Health'
$trace = Join-Path $fixture 'health-trace'
$inventory = Join-Path $fixture 'diagnostic-tool-inspection'

function Wait-InstallCheck {
    Wait-Until 'on-demand installation help for the live mpstat sample' {
        $link = Find-Element $checkName
        if ($link -and $link.Current.IsEnabled) { $link }
    }
}

function Wait-TriageReturnLink {
    Wait-Until 'a link back to the shell that collected the report' {
        $link = Find-Element $returnLink
        if ($link -and $link.Current.IsEnabled) { $link }
    }
}

function Test-InterfaceEvidence([string[]]$Labels) {
    # eth0 changes position. Require individual evidence rows, not a match in the full stdout block.
    ($Labels -ccontains "Evidence${dot}sar-dev") -and
        ($Labels -ccontains "Before${dot}Line 3") -and ($Labels -ccontains "After${dot}Line 9") -and
        (Test-TriageReading $interfaceColumns 'eth0 100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0' -Wrapped) -and
        (Test-TriageReading $interfaceColumns 'eth0 1100 2 0 0 0 0 0 0 2200 4 0 0 0 0 0 0' -Wrapped)
}

function Assert-ToolIsolation([string]$PaneName) {
    $null = Wait-Until "SSH installation help and live inspection are unavailable on the $PaneName" {
        $link = Find-Element $checkName
        $inspection = Find-Element $inspect $button
        $inspection -and !$inspection.Current.IsEnabled -and
            (!$link -or !$link.Current.IsEnabled) -and !(Find-Element $sysstat $button) -and
            !(Find-Element $insert $button) -and !(Find-Element 'apt-get install sysstat')
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $local = (Control @('list')).sessions[0].id
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    $returnLink = "Return to triage source pane $remote"
    $mpstatEvidence = "Fallback stdout${dot}Two /proc/stat snapshots about 2 seconds apart"
    Wait-Focus $remote
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    Run-Palette 'Linux performance triage'
    Invoke-Button (Wait-Until 'review distinguishes single and paired /proc reads before collection' {
        $run = Find-Element 'Run triage' $button
        if ($run -and $run.Current.IsEnabled -and
            (Find-Element 'If free or uptime is missing, triage reads /proc/meminfo or /proc/loadavg once. For missing vmstat, mpstat, pidstat, iostat or sar, it reads counters twice, about 2 seconds apart. Process readings include PIDs and names.')) { $run }
    })
    $null = Wait-Until 'fallback evidence is separate from successful utility checks' {
        (Find-Element '4 of 10 checks complete') -and
        (Find-Element "/proc fallbacks${dot}5") -and
        (Find-Element 'Show evidence for /proc/stat fallback' $button)
    }
    $loadLabel = "Snapshot from /proc/loadavg${dot}uptime unavailable"
    $memoryLabel = "Snapshot from /proc/meminfo${dot}free unavailable"
    Invoke-Button (Wait-Until 'load snapshot finding' { Find-Element 'Show evidence for /proc/loadavg fallback' $button })
    $null = Wait-Until 'load finding cites the original line alongside the failed uptime check' {
        (Find-Element $loadLabel) -and (Find-Element "Evidence${dot}uptime output line 1") -and
            (Test-TriageReading '1m 5m 15m Running/total Last_PID' '1.25 0.75 0.50 2/120 188') -and (Find-Element "Utility missing${dot}Exit 127") -and
            ((Get-NativeTextLabels) -match 'uptime: command not found')
    }
    $null = Select-NativeComboItem 'Triage resources' 'Memory' -Close
    Invoke-Button (Wait-Until 'memory snapshot finding' { Find-Element 'Show evidence for /proc/meminfo fallback' $button })
    $null = Wait-Until 'memory finding cites MemAvailable and keeps the free error' {
        (Find-Element $memoryLabel) -and (Find-Element "Evidence${dot}free output line 2") -and
            (Find-Element 'MemAvailable: 49152 kB') -and (Find-Element "Utility missing${dot}Exit 127") -and
            ((Get-NativeTextLabels) -match 'free: command not found')
    }
    $null = Select-NativeComboItem 'Triage resources' 'Network' -Close
    Invoke-Button (Wait-Until 'interface counter finding' { Find-Element 'Show evidence for /proc/net/dev fallback' $button })
    $captureName = 'Review packet capture on eth0'
    $capture = Wait-Until 'the non-loopback delta identifies both eth0 readings and preserves the sar error' {
        $action = Find-Element $captureName $button
        $labels = Get-NativeTextLabels
        if ($action -and $action.Current.IsEnabled -and (Test-InterfaceEvidence $labels) -and
            ($labels -contains "Fallback stdout${dot}Two /proc/net/dev snapshots about 2 seconds apart") -and
            ($labels -match 'sar: command not found')) { $action }
    }
    # Check both paths without running an install command or starting a capture.
    $missing = Join-Path $fixture 'missing-diagnostic-tool'
    [IO.File]::WriteAllText($missing, 'tcpdump')
    Invoke-Button $capture
    $copyTcpdump = 'Copy tcpdump install command'
    $null = Wait-Until 'missing tcpdump offers installation help and blocks review' {
        $review = Find-Element 'Review packet capture' $button
        $review -and !$review.Current.IsEnabled -and (Find-Element $copyTcpdump $button).Current.IsEnabled -and
            ((Get-NativeTextLabels) -split '\r?\n') -ccontains 'apt-get install tcpdump'
    }
    [IO.File]::WriteAllText($missing, 'mpstat sar strace')
    Invoke-Button (Wait-Until 'retry discovery' { Find-Element 'List capture interfaces' $button })
    $null = Wait-Until 'fresh discovery confirms the measured interface and clears the install offer' {
        $device = Find-Element 'Linux network interface' ([System.Windows.Automation.ControlType]::Edit)
        $device -and $device.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'eth0' -and
            (Find-Element 'Capture interfaces' ([System.Windows.Automation.ControlType]::ComboBox)) -and
            (Find-Element 'Review packet capture' $button).Current.IsEnabled -and !(Find-Element $copyTcpdump $button)
    }
    Invoke-Button (Wait-Until 'return from capture draft' { Find-Element 'Go back in active view' $button })
    $null = Wait-Until 'Back restores both eth0 readings and the capture action' {
        (Test-InterfaceEvidence (Get-NativeTextLabels)) -and (Find-Element $captureName $button)
    }
    $null = Select-NativeComboItem 'Triage resources' 'CPU' -Close
    Invoke-Button (Wait-Until 'CPU interval finding' { Find-Element 'Show evidence for /proc/stat fallback' $button })
    $null = Wait-Until 'both aggregate and busiest CPU readings have their own numbered evidence rows' {
        $labels = Get-NativeTextLabels
        ($labels -ccontains "mpstat${dot}2 pairs") -and
        ($labels -ccontains "Evidence${dot}mpstat") -and
            ($labels -ccontains "Before${dot}Line 1") -and ($labels -ccontains "After${dot}Line 3") -and
            (Test-TriageReading $cpuColumns 'cpu 1 0 0 1 0 0 0 0 0 0' -Wrapped) -and (Test-TriageReading $cpuColumns 'cpu 4 0 0 2 0 0 0 0 0 0' -Wrapped) -and
            ($labels -ccontains "Before${dot}Line 2") -and ($labels -ccontains "After${dot}Line 4") -and
            (Test-TriageReading $cpuColumns 'cpu0 1 0 0 1 0 0 0 0 0 0' -Wrapped) -and (Test-TriageReading $cpuColumns 'cpu0 4 0 0 2 0 0 0 0 0 0' -Wrapped)
    }
    $process = "Profile worker${dot}PID 42${dot}125.0% interval CPU"
    Invoke-Button (Wait-Until 'process interval finding' { Find-Element 'Show evidence for /proc/PID/stat fallback' $button })
    $null = Wait-Until 'measured process and source line' {
        $link = Find-Element $inspect $button
        $link -and $link.Current.IsEnabled -and (Find-Element $process $button) -and
            (Test-TriageReading 'PID Start_ticks User_1 System_1 User_2 System_2 Command' '42 7 80 10 300 40 worker' -Wrapped) -and
            (Find-Element "Evidence${dot}pidstat output line 2") -and !(Find-Element "Evidence${dot}mpstat")
    }
    $null = Select-NativeComboItem 'Triage samples' "mpstat${dot}Utility missing${dot}/proc/stat" -Close
    $null = Wait-Until 'both CPU snapshots appear alongside the original mpstat failure' {
        $labels = Get-NativeTextLabels
        ($labels -contains $mpstatEvidence) -and
        ($labels -contains "Utility missing${dot}Exit 127") -and
        ($labels -match 'mpstat: command not found') -and
        ($labels -match '(?s)cpu0 1 0 0 1 0 0 0 0 0 0.*cpu0 4 0 0 2 0 0 0 0 0 0')
    }
    # Preview only. The selected check is mpstat, so neither snapshot can rely on being selected.
    Invoke-Button (Wait-Until 'review all checks' { Find-Element ('Review report with OpenRouter' + [char]0x2026) $button })
    $null = Wait-Until 'analysis distinguishes both snapshots and both utility errors' {
        $field = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
        if (!$field -or !$field.Current.IsEnabled) { return }
        $text = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
        $text.Contains("uptime line 1: /proc/loadavg fallback") -and
            $text.Contains("free line 2: /proc/meminfo fallback") -and
            $text.Contains($loadLabel) -and $text.Contains($memoryLabel) -and
            $text.Contains('1: 1.25 0.75 0.50 2/120 188') -and
            $text.Contains('2: MemAvailable: 49152 kB') -and $text.Contains('4: SwapFree: 6144 kB') -and
            $text.Contains('uptime stderr excerpt') -and $text.Contains('1: uptime: command not found') -and
            $text.Contains('free stderr excerpt') -and $text.Contains('1: free: command not found')
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $check = Wait-InstallCheck
    if (Test-Path -LiteralPath $inventory) {
        throw 'Collecting triage or selecting mpstat requested the tool inventory without approval'
    }
    Invoke-Button $check
    # Check the controls without touching the clipboard or the SSH prompt.
    $null = Wait-Until 'only the package for the selected utility is suggested' {
        $copy = Find-Element $sysstat $button
        $copy -and $copy.Current.IsEnabled -and (Find-Element $insert $button) -and
            !(Find-Element $strace $button)
    }
    # Any new probe overwrites the marker and now reports mpstat as installed.
    # sar still needs sysstat, so the selected utility must control the advice.
    [IO.File]::WriteAllText((Join-Path $fixture 'missing-diagnostic-tool'), 'sar strace')
    [IO.File]::WriteAllText($inventory, 'awaiting recheck')
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Assert-ToolIsolation 'local pane'
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $sibling = (Control @('open-ssh-shell','--pane',"$remote",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$sibling",'--timeout','15')
    Wait-Focus $sibling
    $null = Wait-Until 'a sibling shell shares the tool check but not the process actions' {
        $copy = Find-Element $sysstat $button
        $insertion = Find-Element $insert $button
        $inspection = Find-Element $inspect $button
        $profileButton = Find-Element $process $button
        $syscalls = Find-Element 'Trace syscalls for PID 42' $button
        $copy -and $copy.Current.IsEnabled -and $insertion -and $insertion.Current.IsEnabled -and
            $inspection -and !$inspection.Current.IsEnabled -and
            $profileButton -and !$profileButton.Current.IsEnabled -and
            $syscalls -and !$syscalls.Current.IsEnabled -and !(Find-Element $strace $button)
    }
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    Assert-ToolIsolation 'separate login to the same host'
    $null = Control @('focus-pane','--pane',"$sibling")
    Wait-Focus $sibling
    $check = Wait-InstallCheck
    if ([IO.File]::ReadAllText($inventory) -cne 'awaiting recheck') {
        throw 'Switching shells triggered an unrequested tool inventory probe'
    }
    Invoke-Button $check
    $available = 'mpstat is available now. Run triage again to collect fresh readings.'
    $null = Wait-Until 'rechecking mpstat clears stale advice while preserving the old reading' {
        (Find-Element $available) -and !(Find-Element $insert $button) -and
            !(Find-Element $sysstat $button) -and !(Find-Element $strace $button) -and
            (Find-Element "Utility missing${dot}Exit 127") -and
            ([IO.File]::ReadAllText($inventory) -split '\s+' -contains 'mpstat')
    }
    Invoke-Button (Wait-TriageReturnLink)
    Wait-Focus $remote
    $null = Wait-Until 'returning to the original shell keeps mpstat selected and restores live process actions' {
        $inspection = Find-Element $inspect $button
        $inspection -and $inspection.Current.IsEnabled -and (Find-Element $available) -and
            (Find-Element $mpstatEvidence) -and !(Find-Element $returnLink) -and
            !(Find-Element $sysstat $button) -and !(Find-Element $insert $button)
    }
    # A matching name and PID are insufficient when the new process also
    # predates the local request. Check the recorded kernel start time.
    Invoke-Button (Wait-Until 'verify process before starting a trace' { Find-Element 'Trace syscalls for PID 42' $button })
    $null = Wait-Until 'a recycled process cannot be traced from the old reading' {
        (Find-Element 'PID 42 belongs to a different process. Select a current process in SSH Health.') -and
            !(Find-Element 'Review syscall capture' $button)
    }
    Invoke-Button (Wait-Until 'open profile from the measured process' { Find-Element $process $button })
    # The fixture recognizes a two-second preview for PID 42. Review is
    # enabled even before WinUI delivers the duration edit.
    $editType = [System.Windows.Automation.ControlType]::Edit
    $valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
    Invoke-Button (Wait-Until 'review two seconds for the original PID 42' {
        try {
            $target = Find-Element 'Linux process ID' $editType
            $duration = Find-Element 'Duration in seconds' $editType
            if (!$target -or !$duration -or !$duration.Current.IsEnabled -or
                $target.GetCurrentPattern($valuePattern).Current.Value -cne '42') { return }
            $seconds = $duration.GetCurrentPattern($valuePattern)
            if ($seconds.Current.Value -cne '2') {
                $seconds.SetValue('2')
                return
            }
            $review = Find-Element 'Review CPU profile' $button
            if ($review -and $review.Current.IsEnabled) { $review }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    })
    $null = Wait-Until 'a recycled process cannot be profiled from the old reading' {
        (Find-Element 'The original PID now belongs to a different process. Enter the PID you want to profile.') -and
            !(Find-Element 'Record CPU profile' $button)
    }
    Invoke-Button (Wait-Until 'back to the original report' { Find-Element 'Go back in active view' $button })
    Invoke-Button (Wait-Until 'verify the measured process before inspecting it' { Find-Element $inspect $button })
    $null = Wait-Until 'a recycled PID is rejected before requesting details' {
        (Find-Element 'PID 42 belongs to a different process. Select a current process in SSH Health.') -and
            !(Find-Element 'Inspect process memory' $button) -and
            @((Get-Content -LiteralPath $trace) -match '^process-probe ').Count -eq 2
    }
    if ((Get-Content -LiteralPath $trace) -match '^process-details ') {
        throw 'The inspector requested details for a replacement process'
    }
    # The original worker is now visible. Only its start tick differs from the rejected sample.
    $sample = Join-Path $fixture 'health-process-sample'
    $rows = [IO.File]::ReadAllText($sample)
    [IO.File]::WriteAllText($sample, $rows.Replace("process-linked`t42`t1`t800`t", "process-linked`t42`t1`t7`t"))
    Invoke-Button (Wait-Until 'inspect the matching worker' { Find-Element $inspect $button })
    $null = Wait-Until 'the verified worker opens directly in SSH Health' {
        (Find-Element '/usr/bin/worker') -and (Find-Element '/work area') -and
            (Find-Element 'Inspect process memory' $button) -and
            @((Get-Content -LiteralPath $trace) -match '^process-details ').Count -eq 1
    }
    Invoke-Button (Wait-Until 'return from live process inspection' { Find-Element 'Back to Linux triage' $button })
    $null = Wait-Until 'the same report and selected mpstat sample return without another collection' {
        (Find-Element $process $button) -and (Find-Element $inspect $button) -and
            (Find-Element $mpstatEvidence) -and
            !(Find-Element 'Run triage' $button) -and !(Find-Element 'Inspect process memory' $button)
    }
    Wait-Focus $remote
    # A sibling still owns the transport after the source shell is closed.
    $probes = @((Get-Content -LiteralPath $trace) -match '^probe ').Count
    [IO.File]::WriteAllText($inventory, 'no further checks')
    $null = Control @('focus-pane','--pane',"$sibling")
    Wait-Focus $sibling
    $null = Wait-TriageReturnLink
    $null = Control @('close-pane','--pane',"$remote")
    Wait-Focus $sibling
    $null = Wait-Until 'closing the source leaves the report readable without a live process target' {
        $inspection = Find-Element $inspect $button
        $inspection -and !$inspection.Current.IsEnabled -and !(Find-Element $returnLink) -and
            (Find-Element 'The shell that collected this report is no longer connected.') -and
            (Find-Element $mpstatEvidence) -and (Find-Element "Utility missing${dot}Exit 127")
    }
    if (@((Get-Content -LiteralPath $trace) -match '^probe ').Count -ne $probes -or
        [IO.File]::ReadAllText($inventory) -cne 'no further checks') {
        throw 'Leaving or closing the source shell triggered an unexpected SSH probe'
    }
} catch {
    # Preserve the failed step even if shutting down the fixture also fails.
    Write-Host $_.ScriptStackTrace
    Write-Host $_.Exception.Message
    try {
        Get-NativeTextLabels | Where-Object { $_ -match 'exceeded its .*deadline|timed out|discovery failed' } |
            Select-Object -First 3 | ForEach-Object { Write-Host $_ }
    } catch { Write-Host 'Fixture status unavailable' }
    throw
} finally {
    Close-FixtureApp $app
}
