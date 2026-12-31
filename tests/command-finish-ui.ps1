[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'running-command.txt'
$profiles = Join-Path $State 'profiles.json'
$packets = Get-Content -Raw -LiteralPath (Join-Path $State 'commands.json') | ConvertFrom-Json
$arm = 'Notify when command finishes'
$cancel = 'Cancel command notification'
$dot = [char]0xb7
$buildCommand = 'build v' + [char]0x200b + 'isible literal=\u{200b}'
$buildPreview = 'build v\u{200b}isible literal=\\u{200b}'

function Send-PeerOutput([string]$Witness) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($packets.$Witness))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$encoded)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10',$Witness)
}
function Start-BackgroundCheck([string]$Name) {
    $pane = (Control @('open','--profile','Palette PowerShell')).pane
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','PS ')
    # The ordinary PowerShell fixture has no shell hook. Report input and output
    # boundaries explicitly, then keep the process busy until the pane is closed.
    $osc = [string][char]27 + ']133;'
    $bell = [char]7
    $markers = $osc + 'A' + $bell + 'job> ' + $osc + 'B' + $bell + $Name + [Environment]::NewLine +
        $osc + 'C;cmdline_url=' + $Name + $bell
    $data = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes($markers))
    $line = "[Console]::Write([Text.Encoding]::ASCII.GetString([Convert]::FromBase64String('$data'))); Start-Sleep 300" + [char]13
    $encoded = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes($line))
    $null = Control @('send-text','--pane',"$pane",'--no-paste','--base64',$encoded)
    $null = Wait-Until "running background command $Name" {
        (Control @('inspect','--pane',"$pane")).running_command.command -ceq $Name
    }
    return $pane
}
function Show-BackgroundChecks([string]$Filter) {
    $query.SetValue("is:$Filter watch-batch-")
    $flag = if ($Filter -eq 'watched') { "Watched $dot " } else { '' }
    $null = Wait-Until "both local commands in is:$Filter and no SSH build" {
        $rows = @(Get-PickerRows '^Pane \d+ .*    .* s$')
        $rows.Count -eq 2 -and ($rows -match "^Pane $one .* watch-batch-one    $flag\d+ s$") -and
            ($rows -match "^Pane $two .* watch-batch-two    $flag\d+ s$") -and
            (Find-Element $bulk -Visible)
    }
    Wait-Focus $local
}
function Assert-CompletionCodes([object[]]$Expected) {
    $journal = (Control @('events','--pane',"$remote",'--since',"$since",'--timeout','0')).journal
    $events = @($journal.events | Where-Object kind -ceq 'command-finished')
    if ($journal.lost -or $events.Count -ne $Expected.Count) {
        throw "Unexpected command completion journal: $($journal | ConvertTo-Json -Depth 5 -Compress)"
    }
    for ($i = 0; $i -lt $Expected.Count; $i++) {
        $data = $events[$i].data
        if (@($data.PSObject.Properties.Name | Where-Object { $_ -cnotin @('exit_code','duration_ms') }).Count -gt 0 -or
            $data.PSObject.Properties.Name -notcontains 'exit_code' -or
            ($null -ne $data.exit_code -and $data.exit_code -isnot [int] -and $data.exit_code -isnot [long]) -or
            $data.exit_code -ne $Expected[$i]) {
            throw "Unexpected completion payload: $($data | ConvertTo-Json -Compress)"
        }
    }
}
function Read-ActiveShellPid([string]$Tag) {
    $command = "'$Tag=' + " + '$PID'
    foreach ($c in $command.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    Press-Key 13
    $pattern = "$Tag=([0-9]+)"
    $text = (Control @('wait-for-text','--pane',"$local",'--regex','--timeout','15',$pattern)).text
    return [int]([regex]::Match($text, $pattern).Groups[1].Value)
}
function Visit-Notification([string]$Status) {
    Invoke-Button (Wait-Until 'one unread command notification' { Find-Element 'Attention inbox, 1 unread' })
    $name = "Unread $dot palette-ssh $dot Pane $remote $dot Command finished $dot $Status"
    Invoke-Button (Wait-Until $name { Find-Element $name })
    Wait-Focus $remote
    $null = Wait-Until 'command notification to be acknowledged' { Find-Element 'Attention inbox, 0 unread' }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $manifest = Get-ControlManifestPath $app.Id
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath $manifest }
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','command-started')
    $running = (Control @('inspect','--pane',"$remote")).running_command
    if ($running.command -cne $buildCommand) { throw 'The original running command was changed' }
    $since = (Control @('events','--pane',"$remote",'--since','0','--timeout','0')).journal.next
    Run-Palette ('Find running commands' + [char]0x2026)
    Wait-PickerEditor 'Search running commands' 'the active SSH command picker'
    $field = Find-Element 'Search running commands' ([System.Windows.Automation.ControlType]::Edit)
    $query = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $query.SetValue('cwd:here ssh:here build')
    $null = Wait-Until 'the running command started in this folder on this SSH login' {
        Find-Element 'Show recent command output'
    }
    # Derive boundaries from the live capture so startup time is irrelevant.
    $now = (Control @('inspect','--pane',"$remote")).running_command
    $floor = [int64]$now.elapsed_ms + 5000
    $query.SetValue("cwd:here ssh:here duration:>=${floor}ms build")
    $null = Wait-Until 'a short command is below the duration filter' {
        (Find-Element 'No matching running commands started in the current folder') -and
            !(Find-Element 'Notify when selected command finishes')
    }
    $null = Wait-Until 'the same command enters the time range without typing' {
        Find-Element 'Show recent command output'
    }
    $now = (Control @('inspect','--pane',"$remote")).running_command
    $ceiling = [int64]$now.elapsed_ms + 7000
    $query.SetValue("ssh:here duration:>=${floor}ms duration:<${ceiling}ms build")
    Press-Key 0x79 # F10
    $button = [System.Windows.Automation.ControlType]::Button
    $null = Wait-Until 'a command within the range can be reviewed' {
        $item = Find-Element 'Send Ctrl+C' $button
        $item -and $item.Current.IsEnabled
    }
    if (Find-Element 'Copy selected running command' $button) {
        throw 'Copy was offered while reviewing a possible interrupt'
    }
    $null = Wait-Until 'a command outside the range cannot be interrupted' {
        $item = Find-Element 'Send Ctrl+C' $button
        $item -and !$item.Current.IsEnabled
    }
    Press-Key 0x1b
    Wait-PickerEditor 'Search running commands' 'return from the expired interrupt review'
    $field = Find-Element 'Search running commands' ([System.Windows.Automation.ControlType]::Edit)
    $query = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $query.SetValue('cwd:here ssh:here duration:>=0ms build')
    $null = Wait-Until 'widening the time range restores the match' { Find-Element 'Show recent command output' }
    Send-PeerOutput 'changed-folder'
    $null = Wait-Until 'changing folder hides the running command and its actions' {
        (Find-Element 'No matching running commands started in the current folder') -and
            !(Find-Element 'Notify when selected command finishes')
    }
    $query.SetValue('ssh:here build')
    $null = Wait-Until 'the command still belongs to this login' { Find-Element 'Show recent command output' }
    $query.SetValue('ssh:here cwd:here duration:>=0ms bld ^test@')
    Press-Key 0x75
    $null = Wait-CheckBox 'Fuzzy running command search' On
    $null = Wait-Until 'fuzzy terms still require the start folder' {
        Find-Element 'No matching running commands started in the current folder'
    }
    Send-PeerOutput 'restored-folder'
    $null = Wait-Until 'restoring the folder restores the fuzzy match' {
        Find-Element 'Show recent command output'
    }
    Press-Key 0x75
    $null = Wait-CheckBox 'Fuzzy running command search' Off
    Press-Key 0x1b
    $null = Wait-Until 'close the scoped running command picker' { !(Find-Element 'Search running commands') }
    Wait-Focus $remote
    Run-Palette "New tab with Palette PowerShell $dot Local"
    $local = Wait-Until 'new PowerShell pane' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    $shellPid = Read-ActiveShellPid 'shell-before'

    Run-Palette ('Find running commands' + [char]0x2026)
    Wait-PickerEditor 'Search running commands' 'the background SSH command picker'
    $field = Find-Element 'Search running commands' ([System.Windows.Automation.ControlType]::Edit)
    $query = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $fuzzy = 'Fuzzy running command search'
    $null = Wait-CheckBox $fuzzy Off
    $query.SetValue('ssh:here build')
    $null = Wait-Until 'a local pane cannot match a different SSH login' {
        Find-Element 'No matching running commands on the current SSH connection'
    }
    $query.SetValue('bld ^palette-ssh$ ^test@ !archive')
    $null = Wait-Until 'an abbreviation without fuzzy search has no match' { Find-Element 'No matching running commands' }
    Press-Key 0x70 # F1 shows the running command search syntax.
    $null = Wait-Until 'visible running command search help' { Find-Element 'Running command search syntax' }
    Press-Key 0x70
    $null = Wait-Until 'closed running command search help' { !(Find-Element 'Running command search syntax') }
    Press-Key 0x75 # F6 enables fuzzy search.
    $null = Wait-CheckBox $fuzzy On
    $null = Wait-Until 'the abbreviation matches by exact profile and SSH user' { Find-Element 'Show recent command output' }
    $ssh = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
    $runningRow = "Pane $remote $dot $($ssh.user)@$($ssh.host):$($ssh.port) $dot palette-ssh $dot $buildPreview"
    $pattern = '^' + [regex]::Escape($runningRow) + '    [0-9]+ s$'
    $rowType = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $null = Wait-Until 'the running command row shows the pane and configured endpoint before the escaped command' {
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $rowType) |
            Where-Object { !$_.Current.IsOffscreen -and $_.Current.Name -cmatch $pattern } | Select-Object -First 1
    }
    $copyLabel = 'Copy selected running command'
    Invoke-Button (Wait-Until 'copy the background SSH command' {
        $item = Find-Element $copyLabel $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
    $null = Wait-Until 'copy preserves the exact original text and focus in the filtered picker' {
        [string]::Equals((Read-ClipboardFixture), $buildCommand, [StringComparison]::Ordinal) -and
            (Find-Element 'Copied command') -and $field.Current.HasKeyboardFocus -and
            $query.Current.Value -ceq 'bld ^palette-ssh$ ^test@ !archive'
    }
    $query.SetValue('bld ^palette-ssh$ !^test@')
    $null = Wait-Until 'no matching command disables copy and removes its confirmation' {
        $item = Find-Element $copyLabel $button
        (Find-Element 'No matching running commands') -and $item -and !$item.Current.IsEnabled -and
            !(Find-Element 'Copied command')
    }
    $query.SetValue('bld ^palette-ssh$ ^test@ !archive')
    $preview = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'recent-command-output')
    $null = Wait-Until 'output preview action' { Find-Element 'Show recent command output' }
    if (Find-Element 'Copied command') { throw 'The old copy notice returned with the result' }
    Press-Key 0x78 # F9 opens the running output preview
    $null = Wait-Until 'preview is open' { Find-Element 'Hide recent command output' }
    try {
        $null = Wait-Until 'recent SSH command output appears from the background pane' {
            $text = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $preview)
            # The live preview is a bounded tail. Earlier lines, including the
            # initial build marker, can scroll out as the grid size changes.
            $text -and ($text.Current.Name -split '\r?\n') -ccontains 'restored-folder'
        }
    } catch {
        $visible = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { "$($_.Current.AutomationId)=$($_.Current.Name)" } | Select-Object -First 45
        throw "$_ Controls: $($visible -join ', ')"
    }
    Send-PeerOutput 'preview-update'
    try {
        $null = Wait-Until 'new output appears in the same preview without changing panes' {
            $text = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $preview)
            if ($text) {
                $lines = $text.Current.Name -split '\r?\n'
                $lines -ccontains 'restored-folder' -and $lines[-1] -ceq 'preview-update'
            }
        }
    } catch {
        $text = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $preview)
        throw "$_ Current preview: $($text.Current.Name)"
    }
    Wait-Focus $local
    Invoke-Button (Wait-Until 'hide the running output preview' { Find-Element 'Hide recent command output' })
    $null = Wait-Until 'closing the preview removes the output text' {
        !$root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $preview)
    }
    (Wait-CheckBox $fuzzy On).Toggle()
    $null = Wait-Until 'returning to literal matching hides the abbreviation result' { Find-Element 'No matching running commands' }
    $query.SetValue('duration:>=0ms is:unwatched build')
    $armSelected = 'Notify when selected command finishes'
    $cancelSelected = 'Cancel selected command notification'
    Invoke-Button (Wait-Until 'arm the selected SSH command' { Find-Element $armSelected })
    $null = Wait-Until 'armed command leaves the unwatched list' { Find-Element 'No matching running commands' }
    $query.SetValue('is:watched duration:>=0ms build')
    $null = Wait-Until 'watched status beside elapsed time' {
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $rowType) |
            Where-Object { $_.Current.Name.StartsWith("$runningRow    Watched $dot ", [StringComparison]::Ordinal) } |
            Select-Object -First 1
    }
    Invoke-Button (Wait-Until 'cancel the selected SSH command notification' { Find-Element $cancelSelected })
    $null = Wait-Until 'disarmed command leaves the watched list' { Find-Element 'No matching running commands' }
    $query.SetValue('is:unwatched build')
    $null = Wait-Until 'can rearm the same SSH command' { Find-Element $armSelected }
    Press-Key 0x77 # F8 arms the highlighted command
    $null = Wait-Until 'F8 also updates the unwatched list' { Find-Element 'No matching running commands' }
    $query.SetValue('is:watched build')
    $null = Wait-Until 'the SSH notification is armed again' { Find-Element $cancelSelected }
    Press-Key 0x1b
    $null = Wait-Until 'close the notification picker' { !(Find-Element 'Search running commands') }
    Wait-Focus $local

    # Leave the SSH build watched while manipulating only the two matching jobs.
    $one = Start-BackgroundCheck 'watch-batch-one'
    $two = Start-BackgroundCheck 'watch-batch-two'
    Wait-Focus $local
    Run-Palette ('Find running commands' + [char]0x2026)
    $field = Wait-PickerEditor 'Search running commands' 'bulk notifications'
    $query = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $bulk = 'Matching command notifications'
    $armBoth = 'Notify when 2 commands finish'
    $cancelBoth = 'Cancel 2 command notifications'
    $menu = [System.Windows.Automation.ControlType]::MenuItem
    Show-BackgroundChecks 'unwatched'
    Invoke-Button (Find-Element $bulk -Visible)
    $null = Wait-Until 'open the matching notifications menu' { Find-Element $armBoth $menu -Visible }
    # A live elapsed-time refresh must leave this flyout usable without reopening it.
    $clock = "^Pane $one .* watch-batch-one    \d+ s$"
    $beforeTick = Wait-Until 'elapsed time with the menu open' { Get-PickerRows $clock }
    Invoke-Button (Wait-Until 'notify both jobs after the next running-command tick' {
        $row = Get-PickerRows $clock
        if ($row -and $row -cne $beforeTick) { Find-Element $armBoth $menu -Visible }
    })
    $null = Wait-Until 'bulk watch empties the unwatched results' { Find-Element 'No matching running commands' }
    Show-BackgroundChecks 'watched'
    Invoke-NativeFlyoutAction $bulk $cancelBoth $cancelBoth -VisibleItem
    $null = Wait-Until 'bulk cancel empties the watched results' { Find-Element 'No matching running commands' }
    Show-BackgroundChecks 'unwatched'
    $query.SetValue('is:watched build')
    $null = Wait-Until 'the unrelated SSH notification remains armed' {
        (Find-Element $cancelSelected) -and !(Find-Element $bulk)
    }
    Press-Key 0x1b
    $null = Wait-Until 'dismiss the bulk notification picker' { !(Find-Element 'Search running commands') }
    Wait-Focus $local
    foreach ($pane in @($one,$two)) { $null = Control @('close-pane','--pane',"$pane") }
    Wait-Focus $local

    Send-PeerOutput 'first-complete'
    $null = Wait-Until 'completion badge while PowerShell is active' { Find-Element 'Attention inbox, 1 unread' }
    Wait-Focus $local
    # A second command finishes before anyone even opens the first notification.
    Send-PeerOutput 'not-rearmed'
    Assert-CompletionCodes @(17)
    if ((Read-ActiveShellPid 'shell-during') -ne $shellPid) { throw 'The notification interrupted PowerShell' }
    $history = Control @('list-commands','--pane',"$remote")
    $first = $history.commands | Where-Object exit_code -eq 17
    if ($first.command -cne $buildCommand) { throw 'Completion did not preserve the original SSH command' }
    $owner = (Control @('list-windows')).windows[0].window_id
    $failures = (Control @('list-alerts','--window',"$owner",'--pane',"$remote",'--filter','exit:failed','--unread')).alerts
    if ($failures.Count -ne 1 -or $failures[0].exit_code -ne 17 -or $failures[0].PSObject.Properties['message']) {
        throw 'Expected exactly one failed command with its numeric exit code and no message text'
    }
    $alert = $failures[0]
    if ($alert.command_id -ne $first.id -or $alert.connection_generation -ne $history.connection_generation) {
        throw 'The alert did not retain the original command identity'
    }
    $linked = Control @('get-command','--pane',"$($alert.pane)",'--id',"$($alert.command_id)",
        '--connection-generation',"$($alert.connection_generation)")
    if ($linked.command -cne $buildCommand -or $linked.exit_code -ne 17 -or
        !$linked.output.Contains('preview-update') -or $linked.output.Contains('not-rearmed')) {
        throw 'The alert must retrieve the original failed command even after a later success'
    }
    Wait-Focus $local
    Run-Palette 'Find alert'
    $editor = Wait-PickerEditor 'Search alerts' 'search failed commands while PowerShell is active'
    $filter = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $filter.SetValue("is:unread exit:failed pane:$remote")
    $output = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'alert-command-output')
    $null = Wait-Until 'the linked command offers an output preview' { Find-Element 'Preview alert command output' }
    if ($root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $output)) { throw 'Command output should be hidden by default' }
    Press-Key 0x78
    $null = Wait-Until 'F9 shows the original failed command even after a later success' {
        $text = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $output)
        $text -and $text.Current.Name.Contains('preview-update') -and
            !$text.Current.Name.Contains('not-rearmed') -and (Find-Element "exit 17 $dot $buildPreview")
    }
    Wait-Focus $local
    $filter.SetValue("exit:0 pane:$remote")
    $null = Wait-Until 'a missing result clears the previous preview' {
        (Find-Element 'No matching alerts') -and !$root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $output)
    }
    $filter.SetValue("exit:17 pane:$remote")
    $null = Wait-Until 'preview follows the selected alert' { $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $output) }
    $selected = "Selected, $buildCommand $dot exit 17"
    Invoke-Button (Wait-Until 'open full command history from alert search' { Find-Element 'Open full command output' })
    $null = Wait-Until 'the full command is selected without marking the alert read' {
        (Find-Element $selected) -and (Find-Element 'Attention inbox, 1 unread')
    }
    Invoke-Button (Wait-Until 'return from history to Find alert' { Find-Element 'Go back in active view' })
    $editor = Wait-PickerEditor 'Search alerts' 'restore the original alert search'
    $filter = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $null = Wait-Until 'Back restores the same filter and preview' {
        $text = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $output)
        $filter.Current.Value -ceq "exit:17 pane:$remote" -and $text -and $text.Current.Name.Contains('preview-update')
    }
    Wait-Focus $local
    Invoke-Button (Wait-Until 'hide the alert preview' { Find-Element 'Hide alert command output' })
    $null = Wait-Until 'preview hidden again' { !$root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $output) }
    Press-Key 0x1b
    $null = Wait-Until 'exit alert search without acknowledgement' { !(Find-Element 'Search alerts') }
    Wait-Focus $local
    Invoke-Button (Wait-Until 'one unread command notification' { Find-Element 'Attention inbox, 1 unread' })
    $field = Wait-Until 'command inbox filter' { Find-Element 'Filter alerts' ([System.Windows.Automation.ControlType]::Edit) -Visible }
    $alertQuery = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $alertQuery.SetValue('exit:1')
    $null = Wait-Until 'an exact status excludes exit 17' { Find-Element 'No matching alerts' }
    $alertQuery.SetValue('is:unread exit:failed exit:17')
    $view = "View command $($first.id) for palette-ssh, pane $remote"
    $null = Wait-Until 'the failed command matches in the inbox' { Find-Element $view }
    $alertQuery.SetValue('exit:17')
    Invoke-Button (Wait-Until $view { Find-Element $view })
    $null = Wait-Until 'older failed command selected' { Find-Element $selected }
    $null = Wait-Until 'newer success shown beside the selected command' { Find-Element "build $dot exit 0" }
    $null = Wait-Until 'command notification acknowledged' { Find-Element 'Attention inbox, 0 unread' }
    Invoke-Button (Wait-Until 'return to the filtered inbox' { Find-Element 'Go back in active view' })
    $field = Wait-Until 'inbox restored' { Find-Element 'Filter alerts' ([System.Windows.Automation.ControlType]::Edit) -Visible }
    $alertQuery = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($alertQuery.Current.Value -cne 'exit:17') { throw 'Back lost the inbox filter' }
    Invoke-Button (Wait-Until 'reopen command after returning to the inbox' { Find-Element $view })
    Invoke-Button (Wait-Until 'return from command history' { Find-Element 'Return to pane' })
    Wait-Focus $remote

    Run-Palette $arm
    Invoke-Button (Wait-Until 'tab menu' { Find-Element 'Tab menu' })
    $submenu = Wait-Until 'Panes menu' { Find-Element 'Panes' ([System.Windows.Automation.ControlType]::MenuItem) }
    $submenu.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Expand-TabCategory 'Notifications'
    Invoke-Button (Wait-Until 'armed pane menu action' { Find-Element $cancel })
    Send-PeerOutput 'cancel-complete'
    Assert-CompletionCodes @(17)
    if (!(Find-Element 'Attention inbox, 0 unread')) { throw 'Canceled command produced an alert' }

    Run-Palette $arm
    Picker-Query 'Palette PowerShell'
    Press-Key 13
    Wait-Focus $local
    Send-PeerOutput 'next-complete'
    $null = Wait-Until 'rearmed notification badge' { Find-Element 'Attention inbox, 1 unread' }
    Assert-CompletionCodes @(17, $null)
    Wait-Focus $local
    $unknown = (Control @('list-alerts','--window',"$owner",'--pane',"$remote",'--filter','exit:unknown')).alerts
    if ($unknown.Count -ne 1 -or !$unknown[0].PSObject.Properties['exit_code'] -or $null -ne $unknown[0].exit_code) {
        throw 'Expected the command with an unavailable status to carry a null exit code'
    }
    if ((Read-ActiveShellPid 'shell-after') -ne $shellPid) { throw 'The second alert interrupted PowerShell' }
    Visit-Notification 'exit status unavailable'

    Run-Palette 'Notify for long commands: Off'
    Send-PeerOutput 'short-automatic-command'
    Assert-CompletionCodes @(17, $null)
    Run-Palette 'Notify for failed commands: Off'
    Send-PeerOutput 'long-command-started'
    $running = [Diagnostics.Stopwatch]::StartNew()
    # The manual notification case above already exercises Find pane and Enter.
    # The OSC start marker updates the tab menu's command actions. Target the
    # existing PowerShell pane directly while those WinUI items are changing.
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    # Wait for the measured threshold after the peer's start marker was committed.
    $remaining = 10000 - $running.ElapsedMilliseconds
    if ($remaining -gt 0) { Start-Sleep -Milliseconds $remaining }
    Send-PeerOutput 'long-command-finished'
    Assert-CompletionCodes @(17, $null, 23)
    $completion = (Control @('events','--pane',"$remote",'--since',"$since",'--timeout','0')).journal.events |
        Where-Object kind -CEQ 'command-finished' | Select-Object -Last 1
    if ($completion.data.duration_ms -lt 10000) { throw 'The automatic alert must report the elapsed time' }
    Wait-Focus $local
    if ((Read-ActiveShellPid 'shell-after-timed-command') -ne $shellPid) {
        throw 'The timed command alert interrupted the existing PowerShell session'
    }
    Visit-Notification 'exit code 23'
    Run-Palette 'Notify for long commands: On'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Send-PeerOutput 'failure-rule-success'
    Send-PeerOutput 'failure-rule-unknown'
    Assert-CompletionCodes @(17, $null, 23)
    Send-PeerOutput 'failure-rule-hit'
    Assert-CompletionCodes @(17, $null, 23, 42)
    Wait-Focus $local
    Visit-Notification 'exit code 42'
    Run-Palette 'Notify for failed commands: On'
    Send-PeerOutput 'failure-rule-disabled'
    Assert-CompletionCodes @(17, $null, 23, 42)

    foreach ($c in 'ssh-resumed'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','ssh-resumed')
} finally {
    Close-FixtureApp $app
}
