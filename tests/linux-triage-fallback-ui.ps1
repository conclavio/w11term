[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$dot = ' ' + [char]0xb7 + ' '
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$checkName = 'Check installation options'
$sysstat = 'Copy apt-get install sysstat'
$strace = 'Copy apt-get install strace'

function Wait-InstallCheck {
    Wait-Until 'on-demand installation help for the live mpstat sample' {
        $link = Find-Element $checkName
        if ($link -and $link.Current.IsEnabled) { $link }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $local = (Control @('list')).sessions[0].id
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'Linux performance triage'
    Invoke-Button (Wait-Until 'review distinguishes single and paired /proc reads before collection' {
        $run = Find-Element 'Run triage' $button
        if ($run -and $run.Current.IsEnabled -and
            (Find-Element 'If free or uptime is missing, triage reads /proc/meminfo or /proc/loadavg once. For missing vmstat, mpstat, pidstat, iostat or sar, it reads counters twice, about 2 seconds apart. Process readings include PIDs and names.')) { $run }
    })
    $null = Wait-Until 'fallback evidence is separate from successful utility checks' {
        (Find-Element '5 of 10 checks complete') -and
        (Find-Element "/proc fallbacks${dot}4") -and
        (Find-Element 'Show evidence for /proc/stat fallback' $button)
    }
    $loadLabel = "Snapshot from /proc/loadavg${dot}uptime unavailable"
    $memoryLabel = "Snapshot from /proc/meminfo${dot}free unavailable"
    Invoke-Button (Wait-Until 'load snapshot finding' { Find-Element 'Show evidence for /proc/loadavg fallback' $button })
    $null = Wait-Until 'load finding cites the original line alongside the failed uptime check' {
        (Find-Element $loadLabel) -and (Find-Element "Evidence${dot}uptime output line 1") -and
            (Find-Element '1.25 0.75 0.50 2/120 188') -and (Find-Element "Utility missing${dot}Exit 127") -and
            ((Get-NativeTextLabels) -match 'uptime: command not found')
    }
    $null = Select-NativeComboItem 'Triage resources' 'Memory' -Close
    Invoke-Button (Wait-Until 'memory snapshot finding' { Find-Element 'Show evidence for /proc/meminfo fallback' $button })
    $null = Wait-Until 'memory finding cites MemAvailable and keeps the free error' {
        (Find-Element $memoryLabel) -and (Find-Element "Evidence${dot}free output line 2") -and
            (Find-Element 'MemAvailable: 49152 kB') -and (Find-Element "Utility missing${dot}Exit 127") -and
            ((Get-NativeTextLabels) -match 'free: command not found')
    }
    $null = Select-NativeComboItem 'Triage resources' 'CPU' -Close
    $process = "Profile worker${dot}PID 42${dot}125.0% interval CPU"
    Invoke-Button (Wait-Until 'process interval finding' { Find-Element 'Show evidence for /proc/PID/stat fallback' $button })
    $null = Wait-Until 'measured process and source line' {
        (Find-Element $process $button) -and (Find-Element "Evidence${dot}pidstat output line 2")
    }
    $null = Select-NativeComboItem 'Triage samples' "mpstat${dot}Utility missing${dot}/proc/stat" -Close
    $null = Wait-Until 'both CPU snapshots appear alongside the original mpstat failure' {
        $labels = Get-NativeTextLabels
        ($labels -contains "Fallback stdout${dot}Two /proc/stat snapshots about 2 seconds apart") -and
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
    if (Test-Path -LiteralPath (Join-Path $fixture 'diagnostic-tool-inspection')) {
        throw 'Collecting triage or selecting mpstat requested the tool inventory without approval'
    }
    Invoke-Button $check
    # Verify copy actions by name without touching the clipboard.
    $null = Wait-Until 'only the package for the selected utility is suggested' {
        $copy = Find-Element $sysstat $button
        $copy -and $copy.Current.IsEnabled -and !(Find-Element $strace $button)
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'SSH installation help is unavailable on the local pane' {
        $link = Find-Element $checkName
        (!$link -or !$link.Current.IsEnabled) -and !(Find-Element $sysstat $button) -and
            !(Find-Element 'apt-get install sysstat')
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    # sar still needs sysstat. Only mpstat's availability should matter here.
    [IO.File]::WriteAllText((Join-Path $fixture 'missing-diagnostic-tool'), 'sar strace')
    Invoke-Button (Wait-InstallCheck)
    $null = Wait-Until 'rechecking mpstat clears stale advice while preserving the old reading' {
        (Find-Element 'mpstat is available now. Run triage again to collect fresh readings.') -and
            !(Find-Element $sysstat $button) -and !(Find-Element $strace $button) -and
            (Find-Element "Utility missing${dot}Exit 127")
    }
    # A matching name and PID are insufficient when the new process also
    # predates the local request. Check the recorded kernel start time.
    Invoke-Button (Wait-Until 'verify process before starting a trace' { Find-Element 'Trace syscalls for PID 42' $button })
    $null = Wait-Until 'a recycled process cannot be traced from the old reading' {
        (Find-Element 'PID 42 belongs to a different process. Select a current process in SSH Health.') -and
            !(Find-Element 'Review syscall capture' $button)
    }
    Invoke-Button (Wait-Until 'open profile from the measured process' { Find-Element $process $button })
    $duration = Wait-Until 'profile duration' { Find-Element 'Duration in seconds' ([System.Windows.Automation.ControlType]::Edit) }
    $duration.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('2')
    Invoke-Button (Wait-Until 'review profile' {
        $review = Find-Element 'Review CPU profile' $button
        if ($review -and $review.Current.IsEnabled) { $review }
    })
    $null = Wait-Until 'a recycled process cannot be profiled from the old reading' {
        (Find-Element 'The original PID now belongs to a different process. Enter the PID you want to profile.') -and
            !(Find-Element 'Record CPU profile' $button)
    }
} finally {
    Close-FixtureApp $app
}
