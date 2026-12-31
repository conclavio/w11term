param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-docker.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'live-log-trace'
$output = Join-Path $fixture 'docker-compose-follow-output'
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Wait-Filter([string]$Label, [string]$Query, [string]$Summary) {
    $null = Wait-Until "'$Label' shows '$Query' with $Summary" {
        $field = Find-Element $Label
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Query -and (Find-Element $Summary)
    }
}

function Wait-ProjectLog([switch]$AfterClose) {
    $expected = if ($AfterClose) { 3 } else { 2 }
    Wait-Filter 'Find in compose project logs' 'follow' "$expected matching live lines"
    $null = Wait-Until "$expected filtered entries from both live sources" {
        $text = Read-DisplayedHealthLog $window
        $text -and $text.Contains('[web] follow gateway') -and $text.Contains('[web-shadow] follow worker stderr') -and
            (!$AfterClose -or $text.Contains('[web] follow after close')) -and
            !$text.Contains('unrelated line') -and (Find-Element 'Following 2 of 2 containers')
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
    Wait-Filter 'Filter Docker containers' 'nginx restarting' '1 of 5 containers'
    Click-Docker 'Compose projects'
    $null = Wait-Until 'both Compose projects' { Find-Element '2 of 2 projects' }
    (Find-Element 'Filter Compose projects').GetCurrentPattern($value).SetValue('worker')
    Wait-Filter 'Filter Compose projects' 'worker' '1 of 2 projects'
    Click-Docker 'Open Compose project edge-prod'
    $null = Wait-Until 'both project containers' { Find-Element '2 of 2 containers' }
    (Find-Element 'Filter project containers').GetCurrentPattern($value).SetValue('web')
    Wait-Filter 'Filter project containers' 'web' '2 of 2 containers'
    Click-Docker 'Project logs'
    $null = Wait-Until 'recent logs for both project containers' {
        $text = Read-DisplayedHealthLog $window
        $text -and $text.Contains('[web] gateway begin') -and $text.Contains('[web-shadow] worker saved')
    }
    $match = 'Match 1 of 1 ' + [char]0xb7 + ' line 2'
    (Find-Element 'Find in compose project logs').GetCurrentPattern($value).SetValue('web-shadow')
    Click-Docker 'Find'
    Wait-Filter 'Find in compose project logs' 'web-shadow' $match
    Set-NativeExpansion 'Project log sources' $true
    Click-Docker 'Open container logs for web-shadow'
    $null = Wait-Until 'single replica at the selected nanosecond' {
        $text = Read-DisplayedHealthLog $window
        $text -and $text.Contains('worker details') -and !$text.Contains('[web]') -and
            (Find-Element 'Showing line 2') -and !(Find-Element 'Pause follow' $button)
    }
    Click-Docker 'Back to Compose project logs'
    Wait-Filter 'Find in compose project logs' 'web-shadow' $match
    $null = Wait-Until 'the original merged snapshot is still open' {
        $text = Read-DisplayedHealthLog $window
        $text -and $text.Contains('[web] gateway begin') -and $text.Contains('[web-shadow] worker saved')
    }
    Click-Docker 'Follow log'
    $null = Wait-Until 'both live sources' { Find-Element 'Following 2 of 2 containers' }
    (Find-Element 'Find in compose project logs').GetCurrentPattern($value).SetValue('follow')
    Click-Docker 'Show only matching live lines'
    Wait-ProjectLog

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-ProjectLog
    $null = Control @('close-pane','--pane',"$first")
    $null = Wait-Until 'only the sibling shell remains' {
        $remaining = @(Sessions)
        $remaining.Count -eq 1 -and $remaining[0].id -eq $peer
    }
    [IO.File]::AppendAllText($output, '2026-07-01T00:04:01.000000003Z unrelated line' + [Environment]::NewLine +
        '2026-07-01T00:04:02.000000004Z follow after close' + [Environment]::NewLine)
    Wait-ProjectLog -AfterClose

    # Pause at the last visible live match before switching to one source.
    Set-NativeExpansion 'Project log sources' $true
    Click-Docker 'Open container logs for web'
    $null = Wait-Until 'the live jump reads just the gateway without following it' {
        $text = Read-DisplayedHealthLog $window
        $text -and $text.Contains('gateway details') -and (Find-Element 'Showing line 1') -and
            !(Find-Element 'Pause follow' $button)
    }
    Click-Docker 'Back to Compose project logs'
    Wait-Filter 'Find in compose project logs' 'follow' 'Live follow paused'
    $null = Wait-Until 'Back restores the last matching entry without restarting follow' {
        $text = Read-DisplayedHealthLog $window
        $text -and $text.Contains('[web] follow after close') -and
            (Find-Element 'Showing line 4') -and (Find-Element 'Follow log' $button)
    }

    # Back must reload the roster while restoring each level's independent filter.
    $list = Join-Path $fixture 'docker-list'
    [IO.File]::WriteAllText($list, [IO.File]::ReadAllText($list).Replace('web-shadow', 'web-renamed'))
    Click-Docker 'Back to project containers'
    foreach ($entry in (Read-LiveLogTrace $trace | Where-Object { $_ -like 'project-follow *' })) {
        Wait-LiveLogClose $trace $entry.Split(' ')[1]
    }
    Wait-Filter 'Filter project containers' 'web' '2 of 2 containers'
    $null = Wait-Until 'a fresh container list after leaving live project logs' { Find-Element 'Logs for web-renamed' $button }
    Click-Docker 'Back to Compose projects'
    Wait-Filter 'Filter Compose projects' 'worker' '1 of 2 projects'
    Click-Docker 'Back to containers'
    Wait-Filter 'Filter Docker containers' 'nginx restarting' '1 of 5 containers'
} finally {
    Close-FixtureApp $app
}
