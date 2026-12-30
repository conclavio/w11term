[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$dot = " $([char]0xb7) "
$arm = 'Notify on next terminal output'

function Write-RemoteLine([string]$Line) {
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("notification-fixture:$Line" + [Environment]::NewLine))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$wire)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10',$Line)
}
function Read-Alerts {
    $journal = (Control @('events','--pane',"$remote",'--since','0','--timeout','0')).journal
    if ($journal.lost) { throw 'Alert fixture lost journal events' }
    $journal.events | Where-Object kind -in @('pane-output','pane-quiet')
}
function Send-ProgramReport([string]$Report) {
    $message = "notification-fixture:$([char]27)]7501;$Report$([char]7)"
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($message))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$wire)
}
function Visit-Alert([string]$Label) {
    $inbox = Wait-Until "new alert for $Label" { Find-Element 'Attention inbox, 1 unread' $button } 25
    Wait-Focus $local
    Invoke-Button $inbox
    $name = @('Unread','palette-ssh',"Pane $remote",$Label) -join $dot
    Invoke-Button (Wait-Until $name { Find-Element $name $button -Visible })
    Wait-Focus $remote
    $null = Wait-Until 'inbox acknowledged' { Find-Element 'Attention inbox, 0 unread' $button }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = ((Control @('list')).sessions | Where-Object active).id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
    Run-Palette $arm
    Run-Palette 'Cancel output notification'
    $null = Wait-Until 'canceled output watch disappears from list' {
        $row = (Control @('list')).sessions | Where-Object id -eq $remote
        $row -and !$row.PSObject.Properties['notifications']
    }
    Write-RemoteLine 'cancelled-output'
    if (@(Read-Alerts).Count) { throw 'Cancelled watch still fired' }

    Run-Palette $arm
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    $listed = (Control @('list')).sessions | Where-Object id -eq $remote
    $inspected = Control @('inspect','--pane',"$remote")
    foreach ($report in @($listed, $inspected)) {
        if ($report.notifications.one_shot.output -cne 'next-output' -or $report.notifications.automatic) {
            throw 'The background pane should be watching for its next output'
        }
    }
    Wait-Focus $local
    Write-RemoteLine 'private-marker'
    Write-RemoteLine 'another-output'
    Visit-Alert 'New terminal output'

    # Find snapshots the query and keeps watching after the UI is closed.
    $edit = [System.Windows.Automation.ControlType]::Edit
    Run-Palette 'Find in scrollback    Ctrl+Shift+F'
    $field = Wait-Until 'local Find' { Find-Element 'Find in scrollback' $edit }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('PRIVATE-marker')
    Invoke-Button (Wait-Until 'valid Find watch' {
        $bell = Find-Element 'Notify on next matching line' $button
        if ($bell -and $bell.Current.IsEnabled) { $bell }
    })
    $null = Wait-Until 'armed Find watch' { Find-Element 'Cancel matching line notification' $button }
    Invoke-Button (Find-Element 'Close find (Escape)' $button)
    $null = Wait-Until 'closed Find before palette' { !(Find-Element 'Find in scrollback' $edit) }
    Run-Palette 'Notify after 5 minutes without output'
    Run-Palette 'Cancel matching line notification'
    Write-RemoteLine 'private-marker-cancelled'
    Run-Palette 'Cancel output notification'
    Run-Palette 'Find in scrollback    Ctrl+Shift+F'
    $field = Wait-Until 'reopened Find' { Find-Element 'Find in scrollback' $edit }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('PRIVATE-marker')
    Invoke-Button (Wait-Until 'rearm from Find after palette cancellation' {
        $bell = Find-Element 'Notify on next matching line' $button
        if ($bell -and $bell.Current.IsEnabled) { $bell }
    })
    $null = Wait-Until 'armed Find watch again' { Find-Element 'Cancel matching line notification' $button }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('unrelated')
    Invoke-Button (Find-Element 'Close find (Escape)' $button)
    $null = Wait-Until 'closed Find' { !(Find-Element 'Find in scrollback' $edit) }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Write-RemoteLine 'unrelated'
    $null = Wait-Until 'older results and edits ignored' { Find-Element 'Attention inbox, 0 unread' $button }
    Open-PickerQuery 'is:watched'
    $null = Wait-Until 'SSH watch listed without PowerShell or the query' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('palette-ssh') -and
            $rows[0].Contains('Matching line') -and $rows[0] -notmatch 'private-marker'
    }
    $listed = (Control @('list')).sessions | Where-Object id -eq $remote
    $inspected = Control @('inspect','--pane',"$remote")
    foreach ($report in @($listed, $inspected)) {
        if ($report.notifications.one_shot.matching_line -ne $true -or
            ($report.notifications | ConvertTo-Json -Depth 5 -Compress) -match 'private-marker|unrelated') {
            throw 'A matching line watch must be visible without disclosing its query'
        }
    }
    Write-RemoteLine 'private-marker-one'
    $null = Wait-Until 'one-shot watch removed from the open picker' {
        @(Get-PickerRows).Count -eq 0 -and (Find-Element 'No matching panes')
    }
    if ((Control @('inspect','--pane',"$remote")).PSObject.Properties['notifications']) {
        throw 'The one-shot rule must disappear when the match arrives'
    }
    Press-Key 27
    $null = Wait-Until 'picker dismissed' { !(Find-Element 'Find pane' $edit) }
    Wait-Focus $local
    Write-RemoteLine 'private-marker-two'
    $filler = "notification-fixture:" + ("later`r`n" * 160) + "tail-finished`r`n"
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($filler))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$wire)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','tail-finished')
    if ((Control @('get-text','--pane',"$remote")).text.Contains('private-marker-one')) {
        throw 'Fixture did not move the match into history'
    }
    Visit-Alert 'Matching terminal line'
    $null = Wait-Until 'original matching SSH line in the visible viewport' {
        $doc = Find-Element ("Terminal" + $dot + 'palette-ssh')
        if ($doc) {
            $visible = $doc.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $visible.Contains('private-marker-one') -and !$visible.Contains('tail-finished')
        }
    }
    if (!(Control @('get-text','--pane',"$remote")).text.Contains('tail-finished')) {
        throw 'Visiting the match disturbed the live screen'
    }
    $matchesFound = @((Control @('events','--pane',"$remote",'--since','0','--timeout','0')).journal.events | Where-Object kind -ceq 'pane-match')
    if ($matchesFound.Count -ne 1 -or $matchesFound[0].data.connection -lt 1 -or
        ($matchesFound[0].data.PSObject.Properties.Name -join ',') -cne 'connection') {
        throw 'Match watch should send only the connection number once'
    }

    Run-Palette 'Notify after 10 seconds without output'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Write-RemoteLine 'last-output'
    Visit-Alert 'No terminal output for 10 seconds'
    Write-RemoteLine 'after-quiet'
    $events = @(Read-Alerts)
    if ($events.Count -ne 2 -or $events[0].kind -cne 'pane-output' -or $events[1].kind -cne 'pane-quiet' -or
        $events[0].data.connection -lt 1 -or $events[0].data.connection -ne $events[1].data.connection -or
        $events[1].data.seconds -ne 10 -or ($events[0].data.PSObject.Properties.Name -join ',') -cne 'connection' -or
        (($events[1].data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'connection,seconds') {
        throw "Unexpected output events: $($events | ConvertTo-Json -Depth 5 -Compress)"
    }

    Run-Palette 'Notify when a program needs input'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Open-PickerQuery 'is:watched program'
    $null = Wait-Until 'SSH pane watched for a program input request' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Program input')
    }
    Send-ProgramReport 'state=working:progress=32'
    Send-ProgramReport 'state=blocked:kind=permission:msg=Q29udGludWU/'
    $null = Wait-Until 'input request consumes the watch' {
        @(Get-PickerRows).Count -eq 0 -and (Find-Element 'No matching panes')
    }
    Press-Key 27
    $null = Wait-Until 'watch picker closed' { !(Find-Element 'Find pane' $edit) }
    Visit-Alert 'Program needs approval'
    Run-Palette 'Notify when a program finishes'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Send-ProgramReport 'state=working:progress=80'
    Send-ProgramReport 'state=done'
    Visit-Alert 'Program finished'
    $programs = @((Control @('events','--pane',"$remote",'--since','0','--timeout','0')).journal.events |
        Where-Object kind -ceq 'pane-program')
    if ($programs.Count -ne 2 -or $programs[0].data.status -cne 'needs-approval' -or $programs[1].data.status -cne 'done') {
        throw 'Expected one program input and one completion event'
    }
    foreach ($program in $programs) {
        if ($program.data.connection -ne $events[0].data.connection -or
            (($program.data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'connection,status') {
            throw 'Program watch exposed unexpected fields or changed connections'
        }
    }

    # A burst is one alert. The watch stays attached to this SSH connection.
    Run-Palette 'Find in scrollback    Ctrl+Shift+F'
    $field = Wait-PickerEditor 'Find in scrollback' 'set repeating line alert'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('fresh-alert-')
    $null = Wait-Until 'new query with no hits' { Find-Element 'No matches' }
    Invoke-NativeMenuAction 'Repeat matching line notifications' 'At most once every 10 seconds'
    $null = Wait-Until 'repeat watch armed' { Find-Element 'Cancel matching line notification' $button }
    Invoke-Button (Find-Element 'Close find (Escape)' $button)
    $null = Wait-Until 'closed repeating Find' { !(Find-Element 'Find in scrollback' $edit) }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("notification-fixture:" + ("fresh-alert-hit`r`n" * 30)))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$wire)
    $null = Wait-Until 'one alert from the burst' { Find-Element 'Attention inbox, 1 unread' $button }
    Open-PickerQuery 'notify:match'
    $null = Wait-Until 'repeat stays visible without disclosing the pattern' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('palette-ssh') -and
            $rows[0].Contains('Matching line') -and $rows[0].Contains('10s') -and $rows[0] -notmatch 'fresh-alert'
    }
    Press-Key 27
    $null = Wait-Until 'repeat picker dismissed' { !(Find-Element 'Find pane' $edit) }
    Visit-Alert 'Matching terminal line'
    $report = Control @('inspect','--pane',"$remote")
    if ($report.notifications.automatic.matching_line_seconds -ne 10 -or $report.notifications.one_shot -or
        ($report.notifications | ConvertTo-Json -Depth 5 -Compress) -match 'fresh-alert') {
        throw 'Expected an automatic, query-free 10 second match rule'
    }
    Run-Palette 'Cancel matching line notification'
    $null = Wait-Until 'recurring rule removed' {
        !(Control @('inspect','--pane',"$remote")).notifications.automatic.matching_line_seconds
    }
    $entries = @((Control @('events','--pane',"$remote",'--since','0','--timeout','0')).journal.events | Where-Object kind -ceq 'pane-match')
    if ($entries.Count -ne 2 -or ($entries[-1].data.PSObject.Properties.Name -join ',') -cne 'connection') {
        throw 'Expected the earlier one-shot and exactly one query-free alert for the burst'
    }

    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Run-Palette $arm
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("Write-Output ('local-' + 'witness')`r"))
    $null = Control @('send-text','--pane',"$local",'--no-paste','--base64',$wire)
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','local-witness')
    $localEvents = (Control @('events','--pane',"$local",'--since','0','--timeout','0')).journal.events
    if (@($localEvents | Where-Object kind -ceq 'pane-output').Count -ne 1 -or @(Read-Alerts).Count -ne 2) {
        throw 'PowerShell output did not stay with its own watch'
    }

    # Scope alerts include panes that do not have a match yet.
    Run-Palette ('Find in all panes' + [char]0x2026)
    $all = Wait-PickerEditor 'Find in all panes' 'watch all terminal panes'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $all.GetCurrentPattern($value).SetValue('ticket-438')
    $null = Wait-Until 'no existing ticket hits' { Find-Element 'No matching panes' }
    Invoke-NativeMenuAction 'Watch matching lines in search scope' 'Notify once in each of 2 panes'
    $null = Wait-Until 'two confirmations even without search hits' {
        Find-Element ('Line alerts set in 2 panes' + $dot + 'No matching panes')
    }
    Wait-Focus $local
    $all = Wait-PickerEditor 'Find in all panes' 'keep scoped Find open'
    if ($all.GetCurrentPattern($value).Current.Value -cne 'ticket-438') { throw 'Changed the query after arming' }
    $all.GetCurrentPattern($value).SetValue('new-pattern')
    $null = Wait-Until 'another search cannot replace an armed pattern' {
        (Find-Element 'No matching panes') -and !(Find-Element 'Watch matching lines in search scope' $button).Current.IsEnabled
    }
    Press-Key 27
    $null = Wait-Until 'back to PowerShell' { !(Find-Element 'Find in all panes' $edit) }
    Write-RemoteLine 'ticket-438-on-ssh'
    $null = Wait-Until 'one-shot consumed on SSH only' {
        $rows = (Control @('list')).sessions
        !($rows | Where-Object id -eq $remote).notifications.one_shot.matching_line -and
            ($rows | Where-Object id -eq $local).notifications.one_shot.matching_line
    }
    Wait-Focus $local
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("Write-Output ('ticket-' + '438-local')`r"))
    $null = Control @('send-text','--pane',"$local",'--no-paste','--base64',$wire)
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','ticket-438-local')
    $hits = @((Control @('events','--pane',"$local",'--since','0','--timeout','0')).journal.events | Where-Object kind -ceq 'pane-match')
    if ($hits.Count -ne 1 -or (Control @('inspect','--pane',"$local")).notifications.one_shot.matching_line) {
        throw 'Expected independent one-shot watches on both shells'
    }

    # Stop a background watch through a filtered row without visiting the pane.
    function Arm-Both {
        Run-Palette ('Find in all panes' + [char]0x2026)
        $field = Wait-PickerEditor 'Find in all panes' 'arm both shells'
        $field.GetCurrentPattern($value).SetValue('unprinted-incident')
        $null = Wait-Until 'empty pattern results' { Find-Element 'No matching panes' }
        Invoke-NativeMenuAction 'Watch matching lines in search scope' 'At most once a minute' 'Repeat in 2 panes'
        $null = Wait-Until 'two repeating alerts' { Find-Element ('Line alerts set in 2 panes' + $dot + 'No matching panes') }
        Press-Key 27
        $null = Wait-Until 'closed search' { !(Find-Element 'Find in all panes' $edit) }
    }
    Arm-Both
    Run-Palette 'Manage matching line alerts'
    $field = Wait-PickerEditor 'Find pane' 'manage line alerts'
    $null = Wait-Until 'both line watches listed' { @(Get-PickerRows).Count -eq 2 }
    $field.GetCurrentPattern($value).SetValue('is:line-watch palette-ssh')
    $null = Wait-Until 'one filtered line watch' {
        @(Get-PickerRows).Count -eq 1 -and !(Find-Element 'Manage filtered line alerts' $button)
    }
    Invoke-Button (Wait-Until 'stop background SSH alert' {
        Find-Element "Stop matching line alerts in pane $remote" $button -Visible
    })
    $null = Wait-Until 'background line watch cleared' { Find-Element 'No matching line alerts' }
    Wait-Focus $local
    if ((Control @('inspect','--pane',"$local")).notifications.automatic.matching_line_seconds -ne 60) {
        throw 'Filtered action affected a different pane'
    }
    Press-Key 27
    $null = Wait-Until 'close line-watch filter' { !(Find-Element 'Find pane' $edit) }
    Run-Palette 'Cancel matching line notification'
    $null = Wait-Until 'PowerShell alert cleared' { !(Control @('inspect','--pane',"$local")).notifications.automatic.matching_line_seconds }

    Run-Palette 'Notify after 5 minutes without output'
    Arm-Both
    Run-Palette 'Manage matching line alerts'
    $null = Wait-PickerEditor 'Find pane' 'stop filtered watches'
    Invoke-NativeMenuAction 'Manage filtered line alerts' 'Stop line alerts in 2 panes'
    $null = Wait-Until 'all line watches cleared' { Find-Element 'No matching line alerts' }
    Wait-Focus $local
    $current = (Control @('inspect','--pane',"$local")).notifications
    if ($current.automatic.matching_line_seconds -or $current.one_shot.quiet_seconds -ne 300) {
        throw 'Stopping line alerts changed an unrelated quiet timer'
    }
    Press-Key 27
    $null = Wait-Until 'closed alert picker' { !(Find-Element 'Find pane' $edit) }
    Run-Palette 'Cancel output notification'
} finally {
    Close-FixtureApp $app
}
