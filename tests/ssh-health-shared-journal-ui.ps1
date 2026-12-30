param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'live-log-trace'
$output = Join-Path $fixture 'live-log-output'
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Wait-JournalMarker([string]$Marker) {
    $null = Wait-Until "live journal retains the original entry and shows '$Marker'" {
        $text = Read-DisplayedHealthLog $window
        $text -and $text.Contains('before the split') -and $text.Contains($Marker) -and
            !$text.Contains('unrelated service') -and
            (Find-Element 'Pause follow' $button)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Run-Palette 'SSH Health'
    $null = Wait-ProfileControl 'Systemd services' $button -Invoke
    $null = Wait-Until 'the first service list' { Find-Element '4 of 4 services' }
    (Find-Element 'Filter systemd services').GetCurrentPattern($value).SetValue('overlay')
    $null = Wait-Until 'a filter specific to this login' { Find-Element '1 of 4 services' }
    $null = Wait-ProfileControl 'System journal' $button -Invoke
    $null = Wait-Until 'recent journal' { (Read-DisplayedHealthLog $window) -like '*recent journal entry*' }
    $null = Wait-ProfileControl 'Follow log' $button -Invoke
    $channel = Wait-LiveLogChannel $trace 1
    Wait-JournalMarker 'before the split'
    (Find-Element 'Find in system journal').GetCurrentPattern($value).SetValue('kernel:')
    $null = Wait-ProfileControl 'Show only matching live lines' $button -Invoke
    $null = Wait-Until 'the original line passes the live filter' { Find-Element '1 matching live line' }

    $sibling = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$sibling",'--timeout','15')
    Wait-Focus $sibling
    [IO.File]::AppendAllText($output, 'kernel: on the new split' + [Environment]::NewLine)
    Wait-JournalMarker 'on the new split'
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    [IO.File]::AppendAllText($output, 'kernel: back on the original pane' + [Environment]::NewLine)
    Wait-JournalMarker 'back on the original pane'

    $null = Control @('focus-pane','--pane',"$sibling")
    Wait-Focus $sibling
    Wait-JournalMarker 'back on the original pane'
    $null = Control @('close-pane','--pane',"$first")
    $null = Wait-Until 'only the sibling shell remains on the shared connection' {
        $remaining = @(Sessions)
        $remaining.Count -eq 1 -and $remaining[0].id -eq $sibling
    }
    Wait-Focus $sibling
    [IO.File]::AppendAllText($output, 'unrelated service' + [Environment]::NewLine +
        'kernel: after the original shell closed' + [Environment]::NewLine)
    Wait-JournalMarker 'after the original shell closed'
    $null = Wait-Until 'the transferred filter processed the new lines' { Find-Element '4 matching live lines' }

    $separate = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$separate",'--timeout','15')
    Wait-Focus $separate
    Wait-LiveLogClose $trace $channel
    $null = Wait-Until 'a separate login drops the journal and starts with all services' {
        $field = Find-Element 'Filter systemd services'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '' -and
            (Find-Element '4 of 4 services') -and !(Read-DisplayedHealthLog $window)
    }
} finally {
    Close-FixtureApp $app
}
