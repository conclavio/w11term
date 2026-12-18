[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/forward-http.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$destinationPort = [int][IO.File]::ReadAllText((Join-Path $State 'target-port'))
$trace = Join-Path $fixture 'pcap-review-trace'
$edit = [System.Windows.Automation.ControlType]::Edit
$combo = [System.Windows.Automation.ControlType]::ComboBox
$selection = [System.Windows.Automation.SelectionPattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$save = 'Capture and save' + [char]0x2026
$review = 'Review packet capture'
$pinned = 'SSH Health interface lo ' + [char]0xb7 + ' Linux index 1'

function Return-CaptureSource([string]$Pane) {
    $label = "Return to packet capture source pane $Pane"
    $prior = [IO.File]::ReadAllText($trace)
    Invoke-Button (Wait-Until 'a link to the original SSH connection' {
        $link = Find-Element $label
        if ($link -and $link.Current.IsEnabled) { $link }
    })
    Wait-Focus $Pane
    $null = Wait-Until 'source link disappears back on the original pane' {
        !(Find-Element $label)
    }
    if ([IO.File]::ReadAllText($trace) -cne $prior) {
        throw 'Focusing the original pane repeated a packet review'
    }
}

function Click-Capture([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) {
            $reveal = $null
            if (!$scroll.tried -and $item.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$reveal)) {
                $scroll.tried = $true
                $reveal.ScrollIntoView()
            } else {
                Move-NativeControlIntoView $item $scroll
            }
        }
        else { $item }
    })
}

function Wait-ForwardDraft([string]$WindowsPort) {
    $local = if ($WindowsPort) { "127.0.0.1:$WindowsPort" } else { '127.0.0.1 (automatic port)' }
    $preview = "Windows $local " + [char]0x2192 + " remote 127.0.0.1:$destinationPort"
    $null = Wait-Until "editable route preview '$preview'" {
        $remote = Find-Element 'Remote localhost port' $edit
        $field = Find-Element 'Windows local port' $edit
        $remote -and $remote.GetCurrentPattern($value).Current.Value -ceq "$destinationPort" -and
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq $WindowsPort -and
            (Find-Element $preview) -and (Find-Element 'Start forwarding' $button).Current.IsEnabled
    }
}

function Test-SaveListenerForward([int]$Port) {
    $tab = [System.Windows.Automation.ControlType]::TabItem
    $select = [System.Windows.Automation.SelectionItemPattern]::Pattern
    $pair = "Windows $Port " + [char]0x2192 + " remote $destinationPort"
    $name = 'Health listener'
    $original = [IO.File]::ReadAllText($profiles)
    Click-Capture 'Save forward to profile'
    $field = Wait-Until "profile editor opens Saved local forwards with $pair" {
        $editor = Find-Element 'Edit palette-ssh' $tab
        if ($editor -and $editor.GetCurrentPattern($select).Current.IsSelected -and
            (Get-NativeExpander 'Saved local forwards').Current.ExpandCollapseState -eq 'Expanded') {
            Find-Element "Saved forward name: $pair" $edit
        }
    }
    $null = Wait-CheckBox "Start on connect: $pair" 'Off'
    $inputName = $field.GetCurrentPattern($value)
    if ($inputName.Current.Value -cne '') { throw 'A new forward should have no name by default' }
    $inputName.SetValue($name)
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Staging the listener saved the profile' }
    Click-Capture 'Save profile changes'
    $null = Wait-Until 'the profile save completed' { Find-Element 'Changes saved.' }
    $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'.local_forwards
    if ($saved.Count -ne 1 -or $saved[0].local_port -ne $Port -or $saved[0].remote_port -ne $destinationPort -or
        $saved[0].name -cne $name -or $saved[0].start_on_connect) {
        throw "Expected one manual preset for $pair, got $($saved | ConvertTo-Json -Compress)"
    }
    $manager = Wait-Until 'the existing forwarding tab' { Find-Element 'Local port forwards' $tab }
    $manager.GetCurrentPattern($select).Select()
    $null = Wait-Until 'the saved listener still offers Stop without a duplicate save action' {
        (Find-Element "Stop forwarding port $Port" $button) -and !(Find-Element 'Save forward to profile' $button)
    }
}

function Test-ListenerForward {
    $sourceRoutes = @('list-local-forwards','--pane',"$sourcePane",'--connection-generation',"$sourceGeneration")
    $otherRoutes = @('list-local-forwards','--pane',"$other",'--connection-generation',"$otherGeneration")
    $loopback = [Net.IPAddress]::Loopback
    $ports = Join-Path $State 'client-ports'
    $token = [IO.File]::ReadAllText((Join-Path $State 'token'))
    $handles = Join-Path $fixture 'process-handles-trace'
    $priorHandles = [IO.File]::ReadAllText($handles)
    $before = [IO.File]::ReadAllText($trace)
    $action = 'Forward port for FD 9'
    foreach ($fd in 7,8,10) {
        if (Find-Element "Forward port for FD $fd" $button) { throw "Ineligible FD $fd offered forwarding" }
    }
    Click-Capture $action
    Wait-ForwardDraft ''
    (Find-Element 'Windows local port' $edit).GetCurrentPattern($value).SetValue('12345')
    Wait-ForwardDraft '12345'
    Click-Capture 'Back to SSH Health'
    Wait-Focus $sourcePane
    Click-Capture $action
    Wait-ForwardDraft ''
    Click-Capture 'Restore previous ports'
    Wait-ForwardDraft '12345'
    (Find-Element 'Windows local port' $edit).GetCurrentPattern($value).SetValue('')
    Wait-ForwardDraft ''
    if (@((Control $sourceRoutes).forwards).Count -or @((Control $otherRoutes).forwards).Count) {
        throw 'Opening or restoring a Health draft started forwarding'
    }
    Click-Capture 'Start forwarding'
    $listener = Wait-Until 'Windows assigned a port on the original SSH connection' {
        $routes = (Control $sourceRoutes).forwards
        if ($routes.Count -eq 1 -and $routes[0].remote_address -ceq "127.0.0.1:$destinationPort") {
            $assigned = $routes[0].local_port
            if ($assigned -gt 0 -and $routes[0].local_address -ceq "127.0.0.1:$assigned") { $routes[0] }
        }
    }
    if (@((Control $otherRoutes).forwards).Count) { throw 'Another login inherited the Health forward' }
    $port = $listener.local_port
    $held = Open-Client $port
    Test-SaveListenerForward $port
    Confirm-HttpEcho $held
    $routes = (Control $sourceRoutes).forwards
    if ($routes.Count -ne 1 -or $routes[0].id -ne $listener.id -or $routes[0].stopping -or
        @((Control $otherRoutes).forwards).Count) {
        throw 'Saving the profile changed the running listener or started another forward'
    }
    Click-Capture "Stop forwarding port $port"
    $null = Wait-Until 'Stop removes the Health listener' { !(Find-Element "Stop forwarding port $port" $button) }
    Expect-Closed $held
    Expect-Refused $port
    Click-Capture 'Go back in active view'
    Wait-Focus $sourcePane
    $null = Wait-Until 'toolbar Back restores the same listener in SSH Health' { Find-Element $action $button }
    if ([IO.File]::ReadAllText($handles) -cne $priorHandles) { throw 'Forwarding reloaded the handle snapshot' }
    if ([IO.File]::ReadAllText($trace) -cne $before) { throw 'Forwarding triggered packet review' }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $sourcePane = (Control @('list')).sessions[0].id
    $sourceGeneration = (Control @('wait-ssh-connected','--pane',"$sourcePane",'--timeout','15')).connection_generation
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $otherGeneration = (Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')).connection_generation
    $null = Control @('focus-pane','--pane',"$sourcePane")
    Wait-Focus $sourcePane
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Set-NativeExpansion 'Network' $true
    $null = Wait-Until 'Network offers capture for literal interface names' {
        (Find-Element '4 interfaces') -and (Find-Element 'Capture packets on lo' $button) -and
            (Find-Element 'Capture packets on eth0' $button) -and
            !(Find-Element 'Capture packets on any' $button) -and
            !(Find-Element 'Capture packets on 42' $button)
    }
    Click-Capture 'Capture packets on lo'
    $null = Wait-Until 'the selected interface prefills a fresh draft' {
        $field = Find-Element 'Linux network interface' $edit
        $reviewButton = Find-Element $review $button
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'lo' -and
            $reviewButton -and $reviewButton.Current.IsEnabled -and !(Find-Element $save $button)
    }
    if ((Get-Item -LiteralPath $trace).Length -ne 0) { throw 'Opening the draft inspected the host' }
    Click-Capture 'Go back in active view'
    $null = Wait-Until 'Back restores the expanded Network section' {
        (Find-Element 'Capture packets on lo' $button) -and (Find-Element 'Capture packets on eth0' $button)
    }
    Click-Capture 'Capture packets on lo'
    $null = Wait-Until 'the original interface is ready again' { Find-Element $review $button }

    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    $null = Wait-Until 'a different SSH connection cannot review the prefilled interface' {
        $reviewButton = Find-Element $review $button
        $reviewButton -and !$reviewButton.Current.IsEnabled -and
            (Find-Element "Return to packet capture source pane $sourcePane")
    }
    Click-Capture 'List capture interfaces'
    $null = Wait-Until 'discovery on another connection leaves its interface picker unselected' {
        $picker = Find-Element 'Capture interfaces' $combo
        $reviewButton = Find-Element $review $button
        $picker -and $picker.GetCurrentPattern($selection).Current.GetSelection().Count -eq 0 -and
            $reviewButton -and !$reviewButton.Current.IsEnabled
    }
    Return-CaptureSource $sourcePane
    Click-Capture $review
    $null = Wait-Until 'the explicit review permits saving on its source connection' {
        $saveButton = Find-Element $save $button
        $saveButton -and $saveButton.Current.IsEnabled -and (Find-Element $pinned)
    }
    $field = Wait-Until 'editable capture filter' { Find-Element 'Capture filter (optional)' $edit }
    $field.GetCurrentPattern($value).SetValue('udp and dst port 4321')
    $null = Wait-Until 'editing only the filter invalidates the review' {
        $reviewButton = Find-Element $review $button
        $reviewButton -and $reviewButton.Current.IsEnabled -and !(Find-Element $save $button)
    }
    Click-Capture $review
    $null = Wait-Until 'the filtered review keeps the original Health interface index' {
        $saveButton = Find-Element $save $button
        $saveButton -and $saveButton.Current.IsEnabled -and (Find-Element $pinned)
    }

    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    $null = Wait-Until 'the other connection cannot use the reviewed plan' {
        $saveButton = Find-Element $save $button
        $saveButton -and !$saveButton.Current.IsEnabled
    }
    Return-CaptureSource $sourcePane
    $null = Wait-Until 'the same filtered review is ready after returning' {
        $filter = Find-Element 'Capture filter (optional)' $edit
        $filter -and $filter.GetCurrentPattern($value).Current.Value -ceq 'udp and dst port 4321' -and
            (Find-Element $save $button).Current.IsEnabled -and (Find-Element $pinned)
    }
    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    $field = Wait-Until 'editable interface field' { Find-Element 'Linux network interface' $edit }
    $field.GetCurrentPattern($value).SetValue('eth0')
    $null = Wait-Until 'deliberately selecting a new interface clears the previous plan' {
        $reviewButton = Find-Element $review $button
        $reviewButton -and $reviewButton.Current.IsEnabled -and !(Find-Element $save $button)
    }
    Click-Capture $review
    $null = Wait-Until 'a new plan is reviewed on the current connection' {
        $saveButton = Find-Element $save $button
        $saveButton -and $saveButton.Current.IsEnabled -and !(Find-Element $pinned)
    }
    $null = Control @('focus-pane','--pane',"$sourcePane")
    Wait-Focus $sourcePane
    $null = Wait-Until 'the first connection cannot save the new reviewed plan' {
        $saveButton = Find-Element $save $button
        $saveButton -and !$saveButton.Current.IsEnabled
    }
    Return-CaptureSource $other
    $null = Wait-Until 'the manual review belongs to the other connection' {
        (Find-Element $save $button).Current.IsEnabled
    }
    $null = Control @('focus-pane','--pane',"$sourcePane")
    Wait-Focus $sourcePane
    Click-Capture 'Close packet capture'
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-Capture 'Processes'
    Click-Capture 'Inspect PID 42'
    [IO.File]::WriteAllText((Join-Path $fixture 'profile-start-ticks'), '7')
    Click-Capture 'Profile this process'
    $duration = Wait-Until 'CPU profile draft for PID 42' {
        if (Find-Element 'Linux process ID: 42') { Find-Element 'Duration in seconds' $edit }
    }
    $duration.GetCurrentPattern($value).SetValue('2')
    Click-Capture 'Review CPU profile'
    $record = 'Record CPU profile'
    $cpuLink = "Return to CPU profile source pane $sourcePane"
    $null = Wait-Until 'the CPU profile review is ready on the original login' {
        $item = Find-Element $record $button
        $item -and $item.Current.IsEnabled -and (Find-Element ('PID 42 ' + [char]0xb7 + ' worker'))
    }
    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    Invoke-Button (Wait-Until 'the second login can return to the review but cannot record' {
        $item = Find-Element $record $button
        if ($item -and !$item.Current.IsEnabled) { Find-Element $cpuLink }
    })
    Wait-Focus $sourcePane
    $null = Wait-Until 'returning restores the reviewed CPU profile on its source' {
        $item = Find-Element $record $button
        $item -and $item.Current.IsEnabled -and !(Find-Element $cpuLink)
    }
    Click-Capture 'Go back in active view'
    $null = Wait-Until 'Back leaves review and keeps the two-second PID 42 draft' {
        $field = Find-Element 'Duration in seconds' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '2' -and
            (Find-Element 'Linux process ID: 42') -and !(Find-Element $record $button)
    }
    Click-Capture 'Go back in active view'
    $null = Wait-Until 'Back restores the original worker inspection in Health' {
        (Find-Element '/usr/bin/worker') -and (Find-Element 'Open files and handles' $button) -and
            !(Find-Element 'Review CPU profile' $button)
    }
    if ([IO.File]::Exists((Join-Path $fixture 'profile-captured'))) { throw 'CPU review started recording' }
    Click-Capture 'Open files and handles'
    $null = Wait-Until 'connected sockets and specific listeners offer capture, unresolved or wildcard sockets do not' {
        (Find-Element 'Prepare packet capture for FD 7' $button) -and
            (Find-Element 'socket:[91]') -and !(Find-Element 'Prepare packet capture for FD 8' $button) -and
            (Find-Element 'All peers on this address and port') -and (Find-Element 'Prepare packet capture for FD 9' $button) -and
            (Find-Element 'socket:[93]') -and !(Find-Element 'Prepare packet capture for FD 10' $button)
    }
    Test-ListenerForward
    $before = (Get-Item -LiteralPath $trace).Length
    Click-Capture 'Prepare packet capture for FD 9'
    $listener = "ip and tcp and ((src host 127.0.0.1 and src port $destinationPort) or (dst host 127.0.0.1 and dst port $destinationPort))"
    $null = Wait-Until 'listener matches either direction and keeps the port on the local address' {
        $filter = Find-Element 'Capture filter (optional)' $edit
        $filter -and $filter.GetCurrentPattern($value).Current.Value -ceq $listener -and
            (Find-Element $review $button).Current.IsEnabled -and !(Find-Element $save $button)
    }
    if ((Get-Item -LiteralPath $trace).Length -ne $before) { throw 'Preparing the listener triggered review' }
    Click-Capture $review
    $null = Wait-Until 'listener reviewed and waiting for a destination' { (Find-Element $save $button).Current.IsEnabled }
    Click-Capture 'Go back in active view'
    $null = Wait-Until 'return to the listener draft' { (Find-Element $review $button).Current.IsEnabled -and !(Find-Element $save $button) }
    Click-Capture 'Go back in active view'
    $null = Wait-Until 'return to the same listener' { Find-Element 'Prepare packet capture for FD 9' $button }
    if (Test-Path -LiteralPath (Join-Path $fixture 'pcap-started')) { throw 'Review started a capture' }
    $before = (Get-Item -LiteralPath $trace).Length
    Click-Capture 'Prepare packet capture for FD 7'
    $expected = 'ip and tcp and ((src host 127.0.0.1 and src port 8080 and dst host 192.0.2.1 and dst port 49153) or (src host 192.0.2.1 and src port 49153 and dst host 127.0.0.1 and dst port 8080))'
    $null = Wait-Until 'socket prefills an exact bidirectional filter without starting a review' {
        $filter = Find-Element 'Capture filter (optional)' $edit
        $device = Find-Element 'Linux network interface' $edit
        $filter -and $filter.GetCurrentPattern($value).Current.Value -ceq $expected -and
            $device -and $device.GetCurrentPattern($value).Current.Value -ceq 'any' -and
            !(Find-Element $save $button)
    }
    if ((Get-Item -LiteralPath $trace).Length -ne $before) { throw 'Preparing the socket triggered a review' }
    $handles = Join-Path $fixture 'process-handles-trace'
    $priorHandles = [IO.File]::ReadAllText($handles)
    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    Return-CaptureSource $sourcePane
    $null = Wait-Until 'the original unreviewed socket filter survives the round trip' {
        $filter = Find-Element 'Capture filter (optional)' $edit
        $filter -and $filter.GetCurrentPattern($value).Current.Value -ceq $expected -and
            (Find-Element $review $button).Current.IsEnabled -and !(Find-Element $save $button)
    }
    Click-Capture 'Go back in active view'
    $null = Wait-Until 'Back restores the socket list on the inspected process' {
        (Find-Element 'Prepare packet capture for FD 7' $button) -and (Find-Element 'socket:[91]')
    }
    if ([IO.File]::ReadAllText($handles) -cne $priorHandles) { throw 'Back reloaded the inspected sockets' }
    Click-Capture 'Prepare packet capture for FD 7'
    $null = Wait-Until 'the same socket is ready for review' {
        $filter = Find-Element 'Capture filter (optional)' $edit
        $filter -and $filter.GetCurrentPattern($value).Current.Value -ceq $expected
    }
    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    $field = Find-Element 'Linux network interface' $edit
    $field.GetCurrentPattern($value).SetValue('lo')
    $null = Wait-Until 'editing the interface cannot unpin a socket draft' {
        $reviewButton = Find-Element $review $button
        $reviewButton -and !$reviewButton.Current.IsEnabled -and
            (Find-Element "Return to packet capture source pane $sourcePane")
    }
    Return-CaptureSource $sourcePane
    Click-Capture $review
    $null = Wait-Until 'the socket draft must pass explicit review' {
        $saveButton = Find-Element $save $button
        $saveButton -and $saveButton.Current.IsEnabled -and !(Find-Element $pinned)
    }
    Click-Capture $save
    $dialog = Wait-Until 'destination for the reviewed capture' { Find-OwnedDialog 'Save packet capture' }
    $null = Get-ExportSuggestion $dialog 'packet-capture.pcap'
    $null = Wait-Until 'cancel the suggested capture destination' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel keeps the capture ready to save' {
        !(Find-OwnedDialog 'Save packet capture') -and (Find-Element $save $button).Current.IsEnabled
    }
    if (Test-Path -LiteralPath (Join-Path $fixture 'pcap-started')) {
        throw 'Preparing, reviewing or canceling started a capture'
    }
    Click-Capture $save
    $destination = Join-Path $State 'socket.pcap'
    $dialog = Wait-Until 'destination for the socket capture' { Find-OwnedDialog 'Save packet capture' }
    $null = Wait-Until 'enter the socket capture path' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $destination, 'packet-capture.pcap')
    }
    $null = Wait-Until 'save the socket capture' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the socket capture finishes without reopening the file' {
        [IO.File]::Exists($destination) -and (Find-Element 'Saved packet capture') -and
            (Find-Element ('Save capture report' + [char]0x2026) $button)
    }
    $dot = ' ' + [char]0xb7 + ' '
    Set-NativeExpansion 'Packet timeline' $true
    $null = Wait-Until 'the saved timeline has the one captured frame' {
        Find-Element "Selected${dot}1 packet${dot}54 captured bytes"
    }
    Set-NativeExpansion 'Packet timeline' $false
    Set-NativeExpansion 'TCP and UDP conversations' $true
    $null = Wait-Until 'the fresh capture contains the selected socket pair' {
        (Find-Element "TCP${dot}127.0.0.1:8080 $([char]0x2194) 192.0.2.1:49153") -and
            (Find-Element "Packets 1${dot}Captured bytes 54") -and (Find-Element 'Saved packet capture')
    }
    Set-NativeExpansion 'TCP and UDP conversations' $false
    Click-Capture 'Start a new capture'
    $null = Wait-Until 'starting a new capture clears the socket draft' {
        $filter = Find-Element 'Capture filter (optional)' $edit
        $filter -and $filter.GetCurrentPattern($value).Current.Value -ceq '' -and
            !(Find-Element $save $button) -and !(Find-Element 'Start a new capture' $button)
    }
    Click-Capture 'List capture interfaces'
    $null = Wait-Until 'the suggested interface belongs to the source session' {
        $device = Find-Element 'Linux network interface' $edit
        $device -and $device.GetCurrentPattern($value).Current.Value -ceq 'eth0'
    }
    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    $linkName = "Return to packet capture source pane $sourcePane"
    $null = Wait-Until 'suggested interface links to the original session' { Find-Element $linkName }
    $null = Control @('close-pane','--pane',"$sourcePane")
    $null = Wait-Until 'closing the source removes the link without rebinding to the same host' {
        !(Find-Element $linkName) -and
            (Find-Element 'The original SSH session ended. Choose an interface on the current connection.') -and
            !(Find-Element $review $button).Current.IsEnabled
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
