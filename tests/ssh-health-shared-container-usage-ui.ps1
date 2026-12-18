param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-docker.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'docker-trace'
$mode = Join-Path $fixture 'docker-usage-mode'
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '

function Get-UsageRequests {
    Read-LiveLogTrace $trace | Where-Object { $_ -like '*docker container stats *' }
}

function Wait-ContainerUsage([string]$Action) {
    $null = Wait-Until "$Action with the original peak readings" {
        (Find-Element $Action $button) -and (Find-Element $peak) -and
            (Find-Element "CPU history${dot}Peak 218.75%") -and
            (Find-Element "Memory limit usage history${dot}Peak 12.50%")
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
    (Find-Element 'Filter Docker containers').GetCurrentPattern($value).SetValue('nginx restarting')
    $null = Wait-Until 'one filtered container' { Find-Element '1 of 5 containers' }
    Click-Docker 'Inspect container web'
    Click-Docker 'Start live usage'
    $peak = Wait-Until 'the initial CPU peak and its timestamp' {
        Get-NativeTextLabels | Where-Object { $_ -like "CPU peak${dot}218.75% at *" } | Select-Object -First 1
    }
    [IO.File]::WriteAllText($mode, 'hold')
    $held = Wait-Until 'automatic usage refresh' {
        $requests = @(Get-UsageRequests)
        if ($requests.Count -eq 2) { $requests[1].Split(' ')[0] }
    }

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    [IO.File]::WriteAllText($mode, 'ok')
    Wait-ContainerUsage 'Pause live usage'
    $null = Wait-Until 'original poll canceled and a lower reading sampled on the sibling' {
        (Read-LiveLogTrace (Join-Path $fixture 'health-trace') | Where-Object { $_ -ceq "close $held" }) -and
            (Get-NativeTextLabels | Where-Object { $_.Contains("CPU${dot}23.75%") })
    }
    Click-Docker 'Pause live usage'
    Wait-ContainerUsage 'Resume live usage'
    $count = @(Get-UsageRequests).Count
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-ContainerUsage 'Resume live usage'
    if (@(Get-UsageRequests).Count -ne $count) { throw 'Switching panes restarted a paused poll' }

    Click-Docker 'Back to containers'
    $null = Wait-Until 'a fresh list with the original filter' {
        $field = Find-Element 'Filter Docker containers'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'nginx restarting' -and
            (Find-Element '1 of 5 containers')
    }
    Click-Docker 'Inspect container web'
    $null = Wait-Until 'a new inspection with no monitor' { Find-Element 'Start live usage' $button }
    $separate = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$separate",'--timeout','15')
    Wait-Focus $separate
    $null = Wait-Until 'the independent login gets its own unfiltered container list' {
        (Find-Element '5 of 5 containers') -and !(Find-Element 'Start live usage' $button)
    }
} finally {
    Close-FixtureApp $app
}
