param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-docker.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$mode = Join-Path $fixture 'docker-ranking-mode'
$trace = Join-Path $fixture 'docker-ranking-trace'
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$initial = "CPU 218.75%${dot}Memory 32MiB / 64MiB (50.00%)"
$updated = "CPU 128.50%${dot}Memory 64MiB / 128MiB (50.00%)"
$worker = "CPU 23.75%${dot}Memory 1.25GiB / 4GiB (31.25%)"

function Wait-Ranking([string]$Action, [string]$Reading) {
    $null = Wait-Until "$Action with the original memory order" {
        $labels = @(Get-NativeTextLabels)
        $firstRow = [Array]::IndexOf($labels, $worker)
        $secondRow = [Array]::IndexOf($labels, $Reading)
        $firstRow -ge 0 -and $secondRow -gt $firstRow -and (Find-Element $Action $button)
    }
}

function Wait-FilteredList {
    $null = Wait-Until 'the two web containers and their filter' {
        $field = Find-Element 'Filter Docker containers'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'web' -and
            (Find-Element '2 of 5 containers')
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Run-Palette 'SSH Health'
    Click-Docker 'Docker containers'
    $null = Wait-Until 'initial Docker list' { Find-Element '5 of 5 containers' }
    (Find-Element 'Filter Docker containers').GetCurrentPattern($value).SetValue('web')
    Wait-FilteredList
    Click-Docker 'Compare Docker usage'
    $null = Wait-Until 'initial usage for both containers' { (Find-Element $initial) -and (Find-Element $worker) }
    Select-NativeComboItem 'Sort Docker usage' 'Memory used' -Close
    Wait-Ranking 'Start live Docker comparison' $initial

    [IO.File]::WriteAllText($mode, 'hold')
    Click-Docker 'Start live Docker comparison'
    $held = Wait-Until 'a pending comparison on the first shell' {
        $entry = Read-LiveLogTrace $trace | Where-Object { $_ -like '* hold *' } | Select-Object -First 1
        if ($entry) { $entry.Split(' ')[0] }
    }
    [IO.File]::WriteAllText($mode, 'live')
    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    $null = Wait-Until 'the old comparison channel closes' {
        Read-LiveLogTrace (Join-Path $fixture 'health-trace') | Where-Object { $_ -ceq "close $held" }
    }
    Wait-Ranking 'Pause live Docker comparison' $updated
    Click-Docker 'Pause live Docker comparison'
    Wait-Ranking 'Start live Docker comparison' $updated
    $pausedCount = @(Read-LiveLogTrace $trace).Count
    [IO.File]::WriteAllText($mode, 'ok')

    Click-Docker 'Inspect container web'
    $identity = 'ID ' + [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    # The selected ID appears before the SSH inspection finishes. Only a
    # completed inspection can be carried across to the other shell.
    $null = Wait-Until 'the selected container details' {
        (Find-Element $identity) -and (Find-Element 'Start live usage' $button)
    }
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    $null = Wait-Until 'the same container details on the first shell' {
        (Find-Element $identity) -and (Find-Element 'Start live usage' $button) -and
            (Find-Element 'Back to Docker usage' $button)
    }
    Click-Docker 'Back to Docker usage'
    Wait-Ranking 'Start live Docker comparison' $updated
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    Wait-Ranking 'Start live Docker comparison' $updated
    if (@(Read-LiveLogTrace $trace).Count -ne $pausedCount) { throw 'Switching shells restarted the paused comparison' }
    Click-Docker 'Back to containers'
    Wait-FilteredList

    Click-Docker 'Compare Docker usage'
    $null = Wait-Until 'a new comparison' { (Find-Element $initial) -and (Find-Element $worker) }
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    $null = Wait-Until 'a separate login has its own unfiltered list' {
        (Find-Element '5 of 5 containers') -and !(Find-Element 'Sort Docker usage') -and !(Find-Element $initial)
    }
} finally {
    Close-FixtureApp $app
}
