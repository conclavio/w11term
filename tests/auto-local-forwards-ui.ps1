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
$edit = [System.Windows.Automation.ControlType]::Edit
$text = [System.Windows.Automation.ControlType]::Text
$arrow = [char]0x2192
$dot = [char]0xb7
$overview = 'Active port forwards'
$forwardName = 'Dev dashboard'
$pair = "Windows $automatic $arrow remote $remote"

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $element = Find-Element $Name $button
        if ($element -and $element.Current.IsEnabled) { $element }
    })
}

function Expect-ControlFailure([string[]]$Command, [string]$ErrorPattern) {
    $reply = & $Cli --pid $app.Id @Command | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $reply.ok -or $reply.error -notlike $ErrorPattern) {
        throw "Expected '$ErrorPattern' for $Command. Got $($reply | ConvertTo-Json -Compress)"
    }
}

function Wait-ForAutomaticForward([uint64]$OwnerPane) {
    $null = Wait-Until 'a listener and the occupied-port error in the background' {
        $stop = Find-Element "Stop forwarding port $automatic" $button -Visible
        $owner = Find-Element "Focus pane $OwnerPane for port $automatic" $button -Visible
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $type = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $text)
        $errorLabel = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $type) |
            Where-Object { $_.Current.Name -like "*Could not start Windows $occupied*127.0.0.1:$occupied*" }
        $stop -and $stop.Current.IsEnabled -and $owner -and $errorLabel -and
            (Find-Element $forwardName $text -Visible)
    }
}

function Confirm-ForwardOwner($Expected, $Observed) {
    if ($Observed.pane -ne $Expected.pane -or
        $Observed.connection_generation -ne $Expected.connection_generation -or
        $Observed.forward.id -ne $Expected.forward.id -or $Observed.forward.stopping) {
        throw "The saved forward owner or listener changed: $($Observed | ConvertTo-Json -Depth 4 -Compress)"
    }
}

$arguments = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '110', '--rows', '32')
$app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $demoSession = (Control @('list')).sessions[0]
    $demo = $demoSession.id
    $originalWindow = $demoSession.window_id
    Run-Palette 'Settings'
    Click 'Edit profile palette-ssh'
    Set-NativeExpansion 'Saved local forwards' $true
    $field = Wait-Until 'the saved forward name field' { Find-Element "Saved forward name: $pair" $edit }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $value.SetValue(" $forwardName ")
    $checkbox = "Start on connect: $pair"
    (Wait-CheckBox $checkbox 'Off').Toggle()
    $null = Wait-CheckBox $checkbox 'On'
    # Choosing a different destination for one Windows port leaves both
    # presets available and other Windows ports unchanged.
    $alternative = if ($remote -eq 8080) { 8081 } else { 8080 }
    $secondPair = "Windows $automatic $arrow remote $alternative"
    $fieldPattern = [System.Windows.Automation.ValuePattern]::Pattern
    (Find-Element 'Saved forward Windows port' $edit).GetCurrentPattern($fieldPattern).SetValue("$automatic")
    (Find-Element 'Saved forward remote port' $edit).GetCurrentPattern($fieldPattern).SetValue("$alternative")
    Click 'Add saved forward'
    $switch = "Start on connect instead of remote ${remote}: $secondPair"
    (Wait-CheckBox $switch 'Off').Toggle()
    $null = Wait-CheckBox "Start on connect: $secondPair" 'On'
    $null = Wait-CheckBox "Start on connect: Windows $occupied $arrow remote $remote" 'On'
    (Wait-CheckBox "Start on connect instead of remote ${alternative}: $pair" 'Off').Toggle()
    $null = Wait-CheckBox $checkbox 'On'
    $null = Wait-CheckBox $switch 'Off'
    $null = Wait-CheckBox "Start on connect: Windows $manual $arrow remote $remote" 'Off'
    Click 'Save profile changes'
    $null = Wait-Until 'profile changes were saved' { Find-Element 'Changes saved.' $text }
    $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'.local_forwards
    $auto = $saved | Where-Object { $_.local_port -eq $automatic -and $_.remote_port -eq $remote }
    $extra = @($saved | Where-Object { $_.local_port -eq $automatic -and $_.remote_port -eq $alternative })
    if (!$auto.start_on_connect -or $auto.name -cne $forwardName -or
        $extra.Count -ne 1 -or $extra[0].start_on_connect -or
        ($saved | Where-Object local_port -eq $manual).start_on_connect) {
        throw 'The saved profile did not preserve the individual forward settings'
    }
    Expect-Refused $automatic
    Expect-Refused $manual

    $null = Control @('focus-pane','--pane',"$demo")
    Wait-Focus $demo
    $pane = (Control @('open','--profile','palette-ssh')).pane
    $generation = (Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')).connection_generation
    $wait = @('wait-local-forward','--pane',"$pane",'--name',$forwardName,'--timeout','10')
    $startNamed = @('start-local-forward','--pane',"$pane",'--name',$forwardName)
    $started = Control ($wait + @('--connection-generation',"$generation"))
    if ($started.pane -ne $pane -or $started.connection_generation -ne $generation -or
        $started.forward.local_address -cne "127.0.0.1:$automatic" -or
        $started.forward.name -cne $forwardName -or $started.forward.stopping) {
        throw "Invalid forward readiness reply: $($started | ConvertTo-Json -Depth 3 -Compress)"
    }
    $reused = Control ($startNamed + @('--connection-generation',"$generation"))
    if ($reused.forward.id -ne $started.forward.id) {
        throw 'Starting a saved forward again should reuse its listener'
    }
    Expect-ControlFailure @('start-local-forward','--pane',"$pane",'--name','Unknown forward') '*No saved forward named*'
    Expect-ControlFailure @('wait-local-forward','--pane',"$pane",'--local-port',"$occupied",'--timeout','10') "*Could not listen on 127.0.0.1:$occupied*"
    Wait-Focus $demo
    Run-Palette $overview
    Wait-ForAutomaticForward $pane
    $reported = Control @('list-local-forwards','--pane',"$pane",'--connection-generation',"$generation")
    if (@($reported.forwards).Count -ne 1 -or $reported.forwards[0].local_port -ne $automatic -or
        $reported.forwards[0].name -cne $forwardName -or
        @($reported.automatic_errors).Count -ne 1 -or $reported.automatic_errors[0].local_port -ne $occupied -or
        $reported.automatic_errors[0].error -notlike "*Could not listen on 127.0.0.1:$occupied*") {
        throw "The CLI inventory missed the automatic listener or its port conflict: $($reported | ConvertTo-Json -Compress -Depth 4)"
    }
    $first = Open-Client $automatic
    Confirm-HttpEcho $first
    Expect-Refused $manual

    [IO.File]::Delete($gate)
    Expect-Closed $first
    $reconnected = Control @('wait-ssh-connected','--pane',"$pane",'--after-generation',"$generation",'--timeout','15')
    $restored = Control ($wait + @('--connection-generation',"$($reconnected.connection_generation)"))
    $session = (Control @('list')).sessions | Where-Object id -eq $pane
    if ($restored.connection_generation -le $generation -or $restored.forward.id -eq $started.forward.id -or
        $restored.forward.name -cne $forwardName -or $session.active) {
        throw 'The replacement listener did not belong to a fresh SSH connection in the background'
    }
    Wait-ForAutomaticForward $pane
    $second = Open-Client $automatic
    Confirm-HttpEcho $second
    Expect-Refused $manual

    $standby = (Control @('open','--profile','palette-ssh','--window',"$originalWindow")).pane
    $standbyGeneration = (Control @('wait-ssh-connected','--pane',"$standby",'--timeout','15')).connection_generation
    $standbyScope = @('--pane',"$standby",'--connection-generation',"$standbyGeneration")
    $waitNamed = @('--name',$forwardName,'--timeout','10')
    Confirm-ForwardOwner $restored (Control (@('wait-local-forward') + $standbyScope + $waitNamed))
    Confirm-ForwardOwner $restored (Control (@('start-local-forward') + $standbyScope + @('--name',$forwardName)))
    Expect-ControlFailure (@('wait-local-forward') + $standbyScope + @('--local-port',"$occupied",'--timeout','10')) "*Could not listen on 127.0.0.1:$occupied*"
    $standbyInventory = Control (@('list-local-forwards') + $standbyScope)
    if (@($standbyInventory.forwards).Count -ne 0 -or
        @($standbyInventory.automatic_errors | Where-Object local_port -eq $automatic).Count -ne 0) {
        throw 'The second pane claimed the same profile listener or reported it as a port conflict'
    }

    $moved = Control @('move-tab','--pane',"$pane",'--new-window')
    if ($moved.window_id -eq $originalWindow -or ($moved.panes -join ',') -cne "$pane") {
        throw 'Moving the forward owner did not preserve its pane in a new window'
    }
    $null = Wait-Until 'the same SSH connection is published in the destination window' {
        $owner = (Control @('list')).sessions | Where-Object id -eq $pane
        $owner.window_id -eq $moved.window_id -and $owner.connection_generation -eq $restored.connection_generation
    }
    Confirm-ForwardOwner $restored (Control (@('wait-local-forward') + $standbyScope + $waitNamed))
    Confirm-ForwardOwner $restored (Control ($wait + @('--connection-generation',"$($restored.connection_generation)")))
    Confirm-HttpEcho $second

    # The pane control leaves closing a window's last tab to the window controls.
    $null = Control @('open','--profile','Palette PowerShell','--window',"$($moved.window_id)")
    $null = Control @('close-pane','--pane',"$pane")
    Expect-Closed $second
    $handoff = Control (@('wait-local-forward') + $standbyScope + $waitNamed)
    if ($handoff.pane -ne $standby -or $handoff.connection_generation -ne $standbyGeneration -or
        $handoff.forward.id -eq $restored.forward.id -or $handoff.forward.local_port -ne $automatic -or
        $handoff.forward.remote_port -ne $remote) {
        throw 'Closing the owner did not hand the saved forward to the existing SSH connection'
    }
    $handoffClient = Open-Client $automatic
    Confirm-HttpEcho $handoffClient

    $observer = (Control @('open','--profile','palette-ssh','--window',"$originalWindow")).pane
    $observerGeneration = (Control @('wait-ssh-connected','--pane',"$observer",'--timeout','15')).connection_generation
    $observerScope = @('--pane',"$observer",'--connection-generation',"$observerGeneration")
    Confirm-ForwardOwner $handoff (Control (@('wait-local-forward') + $observerScope + $waitNamed))
    $null = Control @('focus-pane','--pane',"$demo")
    Wait-Focus $demo
    Run-Palette $overview
    Wait-ForAutomaticForward $standby
    Click "Stop forwarding port $automatic"
    Expect-Closed $handoffClient
    $null = Wait-Until 'the stopped listener is removed' {
        !(Find-Element "Stop forwarding port $automatic" $button)
    }
    Expect-ControlFailure (@('wait-local-forward') + $observerScope + @('--name',$forwardName,'--timeout','1')) '*Timed out waiting for local forward*'
    Expect-Refused $automatic
    Expect-Refused $manual

    $wrong = (Control (@('start-local-forward') + $standbyScope + @('--local-port',"$automatic",'--remote-port','1'))).forward
    Expect-ControlFailure (@('wait-local-forward') + $standbyScope + @('--name',$forwardName,'--timeout','1')) '*Timed out waiting for local forward*'
    $null = Control (@('stop-local-forward') + $standbyScope + @('--forward',"$($wrong.id)"))
    $manualStart = Control (@('start-local-forward') + $standbyScope + @('--name',$forwardName))
    if ($manualStart.forward.id -eq $handoff.forward.id -or $manualStart.forward.local_port -ne $automatic -or
        $manualStart.forward.remote_port -ne $remote -or $manualStart.forward.name -cne $forwardName) {
        throw 'Starting by name did not open the saved port pair'
    }
    $third = Open-Client $automatic
    Confirm-HttpEcho $third
    $null = Control (@('stop-local-forward') + $standbyScope + @('--forward',"$($manualStart.forward.id)"))
    Expect-Closed $third
    Expect-Refused $automatic

    $null = Control @('focus-pane','--pane',"$standby")
    Wait-Focus $standby
    Run-Palette ('Forward a local port' + [char]0x2026)
    Invoke-Button (Get-NativeMenuAction ('Use saved forward' + [char]0x2026) "$forwardName $dot $pair")
    $null = Wait-Until 'the named preset fills both ports' {
        $localField = Find-Element 'Windows local port' $edit
        $remoteField = Find-Element 'Remote localhost port' $edit
        $localField -and $remoteField -and
            $localField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq "$automatic" -and
            $remoteField.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq "$remote"
    }
    Expect-Refused $automatic

    # Retry must use the failed pair, even with a different draft in the panel.
    $retry = "Retry Windows $occupied to remote $remote in pane $standby"
    Click $retry
    $null = Wait-Until 'retry reports a continuing conflict on the correct port' {
        (Get-NativeTextLabels) -like "Retry failed for Windows $occupied*127.0.0.1:$occupied*"
    }
    if ((Find-Element 'Windows local port' $edit).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ne "$automatic") {
        throw 'Retry replaced the manual port draft'
    }
    [IO.File]::WriteAllText((Join-Path $State 'release-port'), '')
    $null = Wait-Until 'other application released the port' { Test-Path -LiteralPath (Join-Path $State 'port-released') }
    Run-Palette $overview
    $null = Wait-Until 'the overview reports this pane and its failed port' {
        (Get-NativeTextLabels) -like "*Pane $standby *Retry failed for Windows $occupied*"
    }
    Click $retry
    $null = Wait-Until 'the same standby pane owns the recovered listener' {
        (Find-Element "Focus pane $standby for port $occupied" $button) -and !(Find-Element $retry $button)
    }
    $recovered = Control (@('list-local-forwards') + $standbyScope)
    if (@($recovered.automatic_errors).Count -ne 0 -or @($recovered.forwards).Count -ne 1 -or
        $recovered.forwards[0].local_port -ne $occupied -or $recovered.forwards[0].remote_port -ne $remote) {
        throw "Retry changed another forward or left a stale error: $($recovered | ConvertTo-Json -Depth 4 -Compress)"
    }
    $recoveredClient = Open-Client $occupied
    Confirm-HttpEcho $recoveredClient
    Click "Stop forwarding port $occupied"
    Expect-Closed $recoveredClient
    Expect-Refused $automatic
    Expect-Refused $manual
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
