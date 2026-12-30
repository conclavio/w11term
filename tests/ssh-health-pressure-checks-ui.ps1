param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$review = 'Review pressure checks in SSH scratchpad'
$readings = "cat /proc/pressure/cpu`ncat /proc/pressure/memory`ncat /proc/pressure/io"
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Set-NativeExpansion 'Pressure stalls' $true
    Click $review
    $null = Wait-Until 'both pressure checks appear in review' {
        ((Read-AnalysisField 'Scratchpad command') -replace '\r\n?',"`n") -ceq $readings -and
            (Read-AnalysisField 'Scratchpad command 2').Contains('sleep 2')
    }
    Click 'Cancel'
    $null = Wait-Until 'canceled review is gone' { !(Find-Element 'Scratchpad command' $edit) }
    Click 'Go back in active view'
    Wait-Focus $pane
    Click $review
    $null = Wait-Until 'the interval returns with the current resources' {
        (Read-AnalysisField 'Scratchpad command 2').Contains('for resource in cpu memory io;') -and
            (Find-Element 'Run 2 together' $button)
    }
    if ([IO.File]::ReadAllText((Join-Path $fixture 'scratchpad-exec')).Length) {
        throw 'An unapproved pressure check ran'
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'approve-pressure'), '')
    Click 'Run 2 together'
    Click 'Include local summaries only'
    $null = Wait-Until 'local summaries include rolling averages and measured time without raw counters' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('Pressure stalls (10 s, 1 min, 5 min)') -and $text.Contains('1.25% / 0.75% / 0.50%') -and
            $text.Contains('Stall time over 2.25 s') -and $text.Contains('12.345 ms') -and
            $text.Contains('Memory full') -and $text.Contains('I/O full') -and $text.Contains('0.987 ms') -and
            $text -notmatch 'CPU full|/proc/|total=|uptime=|sleep 2' -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove scratchpad results'
    Click 'Go back in active view'
    Wait-Focus $pane
    $null = Wait-Until 'pressure remains expanded' { Find-Element $review $button }
} finally {
    Close-FixtureApp $app
}
