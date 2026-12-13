param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

function Reject-Directory([uint64]$Generation, [string]$Reason, [string[]]$Options = @('--current-directory')) {
    $reply = & $Cli --pid $app.Id open-ssh-shell --pane $ssh.id --connection-generation $Generation @Options | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $reply.ok -or $reply.error -notlike $Reason) {
        throw "Expected $Reason for generation $Generation, got $($reply.error)"
    }
}
function Check-Directory($Child, [string]$Directory) {
    Wait-Text $Child.pane 'workspace-command-started'
    $entry = Sessions | Where-Object id -eq $Child.pane
    if ($Child.directory -cne $Directory -or $entry.ssh_transport_id -ne $ssh.ssh_transport_id -or
        $Child.active -or $entry.active) { throw "Unexpected directory or login for pane $($Child.pane)" }
    Wait-Focus $local
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','144','--rows','32') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Until 'SSH source' { Sessions | Where-Object ssh_transport_id -gt 0 }
    Wait-Text $ssh.id 'ready'
    $generation = (Control @('wait-ssh-connected','--pane',"$($ssh.id)",'--timeout','15')).connection_generation
    $local = (Control @('split-pane','--pane',"$($ssh.id)",'--profile','Palette PowerShell','--axis','columns','--activate')).pane
    Wait-Text $local 'PS '
    $null = Control @('zoom-pane','--pane',"$local",'--on')
    Wait-Focus $local
    $command = @('open-ssh-shell','--pane',"$($ssh.id)",'--connection-generation',"$generation")
    Reject-Directory $generation '*directory*'
    $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','report-history')
    Wait-Text $ssh.id 'history-reported'
    $history = Control @('list-commands','--pane',"$($ssh.id)")
    $build = $history.commands | Where-Object command -eq 'build-release'
    $missing = $history.commands | Where-Object command -eq 'no-folder'
    $other = $history.commands | Where-Object command -eq 'other-host'
    if (!$build.id -or !$missing.id -or !$other.id -or $history.connection_generation -ne $generation) {
        throw "Missing command history: $($history | ConvertTo-Json -Depth 4)"
    }
    foreach ($id in @($missing.id, $other.id, ($history.latest_id + 1))) {
        Reject-Directory $generation "*Command $id*directory*" @('--command-directory',"$id")
    }
    Reject-Directory ($generation + 1) '*connection changed*' @('--command-directory',"$($build.id)")
    $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','report-foreign')
    Wait-Text $ssh.id 'foreign-reported'
    Reject-Directory $generation '*directory*'
    if (@(Sessions).Count -ne 2) { throw 'Missing or foreign report created a pane' }

    $literal = "/srv/Pilot's `$project #" + [char]0x96ea
    $tab = Control ($command + @('--directory',$literal))
    Check-Directory $tab $literal
    if ($tab.tab_id -eq $ssh.tab_id) { throw 'Expected a new tab' }
    $null = Control @('send-text','--pane',"$($ssh.id)",'--no-paste','report-current')
    Wait-Text $ssh.id 'current-reported'
    Reject-Directory ($generation + 1) '*connection changed*'
    $split = Control ($command + @('--axis','rows','--current-directory'))
    Check-Directory $split "/srv/Pilot's Work"
    $fromCommand = Control ($command + @('--command-directory',"$($build.id)"))
    Check-Directory $fromCommand "/srv/Build's Folder;#"
    if ($fromCommand.source_command_id -ne $build.id -or $fromCommand.tab_id -eq $ssh.tab_id) {
        throw 'The shell did not open in a separate tab for the selected command'
    }
    $layout = Control @('get-tab-layout','--pane',"$($ssh.id)")
    if ($split.tab_id -ne $ssh.tab_id -or !$layout.zoomed -or $layout.focused_pane -ne $local) {
        throw 'The background split disturbed the zoomed PowerShell pane'
    }

    [IO.File]::WriteAllText([IO.File]::ReadAllText((Join-Path $State 'refuse')), '')
    $refused = Control ($command + @('--directory','/srv/declined'))
    $null = Control @('wait-pane-exit','--pane',"$($refused.pane)",'--timeout','15')
    Send-Remote $ssh.id 'source-alive/'
    Send-Remote $tab.pane 'tab-alive/'
    Send-Remote $split.pane 'split-alive/'
    Send-Remote $fromCommand.pane 'history-alive/'
    Wait-Focus $local
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
