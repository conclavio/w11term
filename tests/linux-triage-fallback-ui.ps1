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
    Invoke-Button (Wait-Until 'review discloses the paired /proc reads before collection' {
        $run = Find-Element 'Run triage' $button
        if ($run -and $run.Current.IsEnabled -and
            (Find-Element 'If vmstat, mpstat, iostat or sar is missing, triage reads the corresponding /proc counters twice, about 2 seconds apart.')) { $run }
    })
    $null = Wait-Until 'fallback evidence is separate from successful utility checks' {
        (Find-Element '8 of 10 checks complete') -and
        (Find-Element "Paired /proc samples${dot}1") -and
        (Find-Element 'Show evidence for /proc/stat fallback' $button)
    }
    $null = Select-NativeComboItem 'Triage samples' "mpstat${dot}Utility missing${dot}/proc/stat" -Close
    $null = Wait-Until 'both CPU snapshots appear alongside the original mpstat failure' {
        $labels = Get-NativeTextLabels
        ($labels -contains "Fallback stdout${dot}Two /proc/stat snapshots about 2 seconds apart") -and
        ($labels -contains "Utility missing${dot}Exit 127") -and
        ($labels -match 'mpstat: command not found') -and
        ($labels -match '(?s)cpu0 1 0 0 1 0 0 0 0 0 0.*cpu0 4 0 0 2 0 0 0 0 0 0')
    }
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
} finally {
    Close-FixtureApp $app
}
