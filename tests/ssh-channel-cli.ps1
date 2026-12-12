param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

function Wait-Login([uint64]$Pane) {
    (Control @('wait-ssh-connected','--pane',"$Pane",'--timeout','15')).connection_generation
}
function Assert-Rejected([uint64]$Pane, [uint64]$Generation, [string]$Reason) {
    $reply = & $Cli --pid $app.Id open-ssh-shell --pane $Pane --connection-generation $Generation | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $reply.ok -or $reply.error -notlike $Reason) {
        throw "Unexpected rejection for pane $Pane with generation $Generation ($($reply.error))"
    }
}
function Assert-Child($Result, [uint64]$Source, [uint64]$Generation) {
    $null = Wait-Login $Result.pane
    $entry = Sessions | Where-Object id -eq $Result.pane
    if ($Result.source_pane -ne $Source -or $Result.source_connection_generation -ne $Generation -or
        $Result.pane -eq $Source -or $entry.tab_id -ne $Result.tab_id -or $Result.window_id -ne $ssh.window_id -or
        $entry.ssh_transport_id -ne $ssh.ssh_transport_id -or $entry.active -ne $Result.active) {
        throw "Unexpected shell result $($Result | ConvertTo-Json -Compress)"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','144','--rows','32') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Until 'connected SSH pane' { Sessions | Where-Object ssh_transport_id -gt 0 }
    $null = Control @('split-pane','--pane',"$($ssh.id)",'--profile','Palette PowerShell','--axis','columns','--activate')
    $local = Wait-Until 'PowerShell split' { Sessions | Where-Object label -eq 'Palette PowerShell' }
    Wait-Text $local.id 'PS '
    $generation = Wait-Login $ssh.id
    $null = Control @('zoom-pane','--pane',"$($local.id)",'--on')
    Wait-Focus $local.id
    Assert-Rejected $local.id 1 '*direct SSH shell*'
    Assert-Rejected $ssh.id ($generation + 1) '*connection changed*'
    if (@(Sessions).Count -ne 2) { throw 'A refused request created a shell' }

    $command = @('open-ssh-shell','--pane',"$($ssh.id)",'--connection-generation',"$generation")
    $tab = Control $command
    Assert-Child $tab $ssh.id $generation
    if ($tab.active -or $null -ne $tab.axis -or $tab.tab_id -eq $ssh.tab_id) { throw 'Expected a new background tab' }
    Wait-Focus $local.id
    $below = Control ($command + @('--axis','rows'))
    Assert-Child $below $ssh.id $generation
    $layout = Control @('get-tab-layout','--pane',"$($ssh.id)")
    if ($below.active -or $below.axis -ne 'rows' -or $below.tab_id -ne $ssh.tab_id -or
        !$layout.selected -or !$layout.zoomed -or $layout.focused_pane -ne $local.id) {
        throw 'Background split disturbed the zoomed PowerShell pane'
    }
    Wait-Focus $local.id
    $next = Wait-Login $tab.pane
    $right = Control @('open-ssh-shell','--pane',"$($tab.pane)",'--connection-generation',"$next",'--axis','columns','--activate')
    Wait-Focus $right.pane
    Assert-Child $right $tab.pane $next
    $nodes = (Control @('get-tab-layout','--pane',"$($tab.pane)")).layout
    if (!$right.active -or $right.axis -ne 'columns' -or $right.tab_id -ne $tab.tab_id -or
        $nodes.Count -ne 3 -or !($nodes | Where-Object {
            $_.axis -eq 'columns' -and $nodes[$_.first].pane -eq $tab.pane -and $nodes[$_.second].pane -eq $right.pane
        })) { throw 'Expected an activated split in the other tab' }
    $null = Control @('close-pane','--pane',"$($ssh.id)")
    Send-Remote $below.pane 'hidden-child/'
    Send-Remote $right.pane 'active-child/'
    Send-Remote $tab.pane 'tab-child/'
    if ((Control @('get-text','--pane',"$($tab.pane)")).text.Contains('active-child/')) {
        throw 'Input leaked into the neighboring shell'
    }
    Wait-Focus $right.pane
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
