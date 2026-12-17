[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$dot = ' ' + [char]0xb7 + ' '

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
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
} finally {
    Close-FixtureApp $app
}
