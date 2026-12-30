param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'live-log-trace'
$output = Join-Path $fixture 'docker-activity-live-output'
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '

function Start-ActivityFollow([int]$Count) {
    $null = Wait-ProfileControl 'Follow Docker activity' $button -Invoke
    Wait-Until "activity follow channel $Count" {
        $opened = @(Read-LiveLogTrace $trace | Where-Object { $_ -like 'activity-follow * 1h' })
        if ($opened.Count -eq $Count) { $opened[-1].Split(' ')[1] }
    }
}

function Wait-Activity([string]$Count, [string]$Marker, [string]$Status = 'Following Docker activity') {
    $null = Wait-Until "$Status with $Count captured events including $Marker" {
        $field = Find-Element 'Filter Docker activity'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'edge-' -and
            (Find-Element $Status) -and (Find-Element "$Count captured events") -and
            (Find-Element "network${dot}edge-first") -and (Find-Element "network${dot}$Marker") -and
            !(Find-Element "network${dot}unrelated")
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Run-Palette 'SSH Health'
    $null = Wait-ProfileControl 'Docker containers' $button -Invoke
    $null = Wait-Until 'the full Docker list' { Find-Element '5 of 5 containers' }
    (Find-Element 'Filter Docker containers').GetCurrentPattern($value).SetValue('nginx restarting')
    $null = Wait-Until 'a container filter specific to this login' { Find-Element '1 of 5 containers' }
    $null = Wait-ProfileControl 'Docker activity' $button -Invoke
    $null = Wait-Until 'retained network activity' { Find-Element "network${dot}edge-first" }
    (Find-Element 'Filter Docker activity').GetCurrentPattern($value).SetValue('edge-')
    $channel = Start-ActivityFollow 1
    Wait-Activity '1 of 1' 'edge-first'

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    $event = '{"id":"edge-split","kind":"network","action":"connect","scope":"local","time":1782864310,"time_nano":1782864310000000000}'
    [IO.File]::AppendAllText($output, $event.Replace('edge-split','unrelated') + [Environment]::NewLine + $event + [Environment]::NewLine)
    Wait-Activity '2 of 3' 'edge-split'
    $null = Wait-ProfileControl 'Pause Docker activity' $button -Invoke
    Wait-LiveLogClose $trace $channel
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-Activity '2 of 3' 'edge-split' 'Docker activity paused'

    $resumed = Start-ActivityFollow 2
    Wait-Activity '2 of 3' 'edge-split'
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    Wait-Activity '2 of 3' 'edge-split'
    $null = Control @('close-pane','--pane',"$first")
    $null = Wait-Until 'only the sibling shell remains' {
        $remaining = @(Sessions)
        $remaining.Count -eq 1 -and $remaining[0].id -eq $peer
    }
    [IO.File]::AppendAllText($output, $event.Replace('edge-split','edge-after') + [Environment]::NewLine)
    Wait-Activity '3 of 4' 'edge-after'

    $separate = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$separate",'--timeout','15')
    Wait-Focus $separate
    Wait-LiveLogClose $trace $resumed
    $null = Wait-Until 'separate login drops activity and restores the unfiltered container list' {
        $field = Find-Element 'Filter Docker containers'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '' -and
            (Find-Element '5 of 5 containers') -and !(Find-Element 'Filter Docker activity')
    }
} finally {
    Close-FixtureApp $app
}
