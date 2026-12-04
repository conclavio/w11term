[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/forward-http.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$automatic = [int][IO.File]::ReadAllText((Join-Path $State 'automatic-port'))
$manual = [int][IO.File]::ReadAllText((Join-Path $State 'manual-port'))
$occupied = [int][IO.File]::ReadAllText((Join-Path $State 'occupied-port'))
$remote = [int][IO.File]::ReadAllText((Join-Path $State 'target-port'))
$gate = [IO.File]::ReadAllText((Join-Path $State 'disconnect-gate'))
$token = [IO.File]::ReadAllText((Join-Path $State 'token'))
$ports = Join-Path $State 'client-ports'
$loopback = [Net.IPAddress]::Loopback
$button = [System.Windows.Automation.ControlType]::Button
$text = [System.Windows.Automation.ControlType]::Text
$arrow = [char]0x2192
$overview = 'Active port forwards'

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $element = Find-Element $Name $button
        if ($element -and $element.Current.IsEnabled) { $element }
    })
}

function Wait-ForAutomaticForward {
    $null = Wait-Until 'a listener and the occupied-port error in the background' {
        $stop = Find-Element "Stop forwarding port $automatic" $button -Visible
        $owner = Find-Element "Focus pane $pane for port $automatic" $button -Visible
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $type = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $text)
        $errorLabel = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $type) |
            Where-Object { $_.Current.Name -like "*Could not start Windows $occupied*127.0.0.1:$occupied*" }
        $stop -and $stop.Current.IsEnabled -and $owner -and $errorLabel
    }
}

$arguments = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '110', '--rows', '32')
$app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $demo = (Control @('list')).sessions[0].id
    Run-Palette 'Settings'
    Click 'Edit profile palette-ssh'
    Set-NativeExpansion 'Saved local forwards' $true
    $checkbox = "Start on connect: Windows $automatic $arrow remote $remote"
    (Wait-CheckBox $checkbox 'Off').Toggle()
    $null = Wait-CheckBox $checkbox 'On'
    $null = Wait-CheckBox "Start on connect: Windows $manual $arrow remote $remote" 'Off'
    Click 'Save profile changes'
    $null = Wait-Until 'profile changes were saved' { Find-Element 'Changes saved.' $text }
    $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'.local_forwards
    if (!(($saved | Where-Object local_port -eq $automatic).start_on_connect) -or
        ($saved | Where-Object local_port -eq $manual).start_on_connect) {
        throw 'The saved profile did not preserve the individual forward settings'
    }
    Expect-Refused $automatic
    Expect-Refused $manual

    $null = Control @('focus-pane','--pane',"$demo")
    Wait-Focus $demo
    $pane = (Control @('open','--profile','palette-ssh')).pane
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','ready')
    $generation = ((Control @('list')).sessions | Where-Object id -eq $pane).connection_generation
    Wait-Focus $demo
    Run-Palette $overview
    Wait-ForAutomaticForward
    $reported = Control @('list-local-forwards','--pane',"$pane",'--connection-generation',"$generation")
    if (@($reported.forwards).Count -ne 1 -or $reported.forwards[0].local_port -ne $automatic -or
        @($reported.automatic_errors).Count -ne 1 -or $reported.automatic_errors[0].local_port -ne $occupied -or
        $reported.automatic_errors[0].error -notlike "*Could not listen on 127.0.0.1:$occupied*") {
        throw "The CLI inventory missed the automatic listener or its port conflict: $($reported | ConvertTo-Json -Compress -Depth 4)"
    }
    $first = Open-Client $automatic
    Confirm-HttpEcho $first
    Expect-Refused $manual

    [IO.File]::Delete($gate)
    Expect-Closed $first
    $null = Wait-Until 'the same SSH pane reconnects in the background' {
        $session = (Control @('list')).sessions | Where-Object id -eq $pane
        $session -and $session.connection_generation -gt $generation -and !$session.active
    }
    Wait-ForAutomaticForward
    $second = Open-Client $automatic
    Confirm-HttpEcho $second
    Expect-Refused $manual

    Click "Stop forwarding port $automatic"
    Expect-Closed $second
    $null = Wait-Until 'the stopped listener is removed' {
        !(Find-Element "Stop forwarding port $automatic" $button)
    }
    Start-Sleep -Milliseconds 600
    Expect-Refused $automatic
    Expect-Refused $manual
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
