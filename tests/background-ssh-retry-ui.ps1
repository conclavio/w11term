param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/cursor-cell.ps1')
. (Join-Path $PSScriptRoot 'support/tab-context.ps1')
$keymap.interaction = @{tabSidebar=$true; restoreWindowOnTabSwitch=$false}
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer-root'))
$drop = Join-Path $peer 'drop-shell-before-ready'
$hold = Join-Path $peer 'withhold-shell-reply'

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    'palette-ssh','--cols','110','--rows','26') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Wait-Until 'initial SSH shell' { Sessions | Where-Object label -eq 'palette-ssh' }).id
    Wait-Text $remote 'ready'
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern).Resize(1130 * $scale, 520 * $scale)
    Send-Remote $remote 'before-drop/'
    Run-Palette 'Notify on SSH disconnect: Off'
    $generation = (Sessions | Where-Object id -eq $remote).connection_generation
    $sibling = (Control @('split-pane','--pane',"$remote",'--profile','Palette PowerShell','--axis','columns')).pane
    Wait-Text $sibling 'PS '
    Wait-Focus $remote
    $other = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $other
    Wait-Text $other 'PS '
    Show-CursorWindow
    Invoke-Button (Wait-Until 'expand background tab' { Find-Element 'Show 2 panes in tab 1' $button -Visible })
    $row = "Sidebar pane $remote $([char]0xb7) palette-ssh"
    # The header sees the palette setting. The pane row must see the
    # header's change without needing to visit the tab or reopen the sidebar.
    Invoke-Button (Open-Context 'palette-ssh' 'Notify on SSH disconnect: On')
    Wait-Focus $other
    Invoke-Button (Open-Context $row 'Notify on SSH disconnect: Off' -SidebarButton)
    Wait-Focus $other
    [IO.File]::WriteAllText($drop,'')
    [IO.File]::Delete((Join-Path $peer 'keep-first-connection'))
    # The third wait gives the native context menu enough time to open.
    $pending = Wait-Until 'retry delay with its own token' {
        $p = Sessions | Where-Object id -eq $remote
        if ($p.ssh_retry_token -and $p.ssh_connection.attempt -eq 3) { $p }
    }
    [IO.File]::WriteAllText($hold,'')
    [IO.File]::Delete($drop)
    Invoke-Button (Open-Context 'palette-ssh' 'Retry SSH now')
    $null = Wait-Until 'the exact delay was skipped by request' {
        (Control @('events','--pane',"$remote")).journal.events | Where-Object {
            $_.kind -ceq 'ssh-retry-wait' -and $_.data.retry_token -eq $pending.ssh_retry_token -and $_.data.requested
        }
    }
    $null = Wait-Until 'SSH is waiting for the shell reply' { Test-Path -LiteralPath (Join-Path $peer 'shell-reply-withheld') }
    Wait-Focus $other
    $stop = Open-Context $row 'Stop SSH attempt' -SidebarButton
    if (Find-Element 'Retry SSH now' ([System.Windows.Automation.ControlType]::MenuItem) -Visible) {
        throw 'Expired retry offer remained available during login'
    }
    Invoke-Button $stop
    $stopped = Control @('wait-pane-exit','--pane',"$remote",'--timeout','15')
    if (!$stopped.restart_token -or $stopped.ssh_connection.phase -cne 'stopped') { throw 'Menu did not stop the pending SSH login' }
    Wait-Focus $other
    $null = Wait-Until 'one disconnect alert despite repeated retries and a stop' {
        Find-Element 'Attention inbox, 1 unread' $button
    }
    [IO.File]::Delete($hold)
    Invoke-Button (Open-Context $row 'Restart exited pane' -SidebarButton)
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--after-generation',"$generation",'--timeout','15')
    Wait-Focus $other
    Send-Remote $remote 'after-restart/'
    Type-Line "Write-Output ('still-' + 'local')"
    Wait-Text $other 'still-local'
    Check-History $remote 'before-drop/' 'still-local'
    $alerts = @((Control @('events','--pane',"$remote")).journal.events | Where-Object {
        $_.kind -ceq 'ssh-connection' -and $_.data.alert
    })
    if (($alerts.data.alert -join ',') -cne 'disconnected,restored') { throw 'Expected a single outage and recovery' }
    $inbox = Wait-Until 'one additional alert after the successful restart' {
        Find-Element 'Attention inbox, 2 unread' $button -Visible
    }
    Wait-Focus $other
    Invoke-Button $inbox
    $prefix = @('Unread','palette-ssh',"Pane $remote",'') -join " $([char]0xb7) "
    $null = Wait-Until 'the SSH pane owns the disconnect alert' {
        Find-Element ($prefix + 'SSH disconnected') $button -Visible
    }
    Invoke-Button (Wait-Until 'visit the recovered pane' {
        Find-Element ($prefix + 'SSH connection restored') $button -Visible
    })
    Wait-Focus $remote
    Run-Palette 'Notify on SSH disconnect: On'
} finally {
    Close-FixtureApp $app
}
