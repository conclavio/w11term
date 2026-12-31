[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = Join-Path $State 'picker'
$env:W11TERM_TEST_HOLD_SFTP_READ = '1'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_TEST_EXPLORER_TRACE = Join-Path $State 'closed-transfer-explorer.json'
$profiles = Join-Path $State 'profiles.json'
$alphaRoot = [IO.File]::ReadAllText((Join-Path $State 'alpha-root'))
$betaRoot = [IO.File]::ReadAllText((Join-Path $State 'beta-root'))
$alphaGate = Join-Path $alphaRoot 'hold-transfer-read'
$betaGate = Join-Path $betaRoot 'hold-transfer-read'
$button = [System.Windows.Automation.ControlType]::Button
$text = [System.Windows.Automation.ControlType]::Text
$ellipsis = [char]0x2026
$dot = ' ' + [char]0xb7 + ' '
$empty = 'No active SFTP transfers in this window'

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Choose-Folder([string]$Name) {
    $dialog = Wait-Until 'owned download destination folder picker' {
        Find-OwnedDialog 'Choose a download destination folder'
    }
    Select-DialogItem $dialog $Name
    $null = Wait-Until 'accept selected folder' { [FixtureDialog]::ClickButton($dialog, 1) }
}
function Wait-BlockedRead([IO.BinaryReader]$Trace) {
    Wait-Until 'second SFTP read held on the wire' {
        $wire = [Text.Encoding]::UTF8.GetString((Read-PeerTrace $Trace))
        $entry = [regex]::Match($wire, '(?m)^READ ([1-9][0-9]*)\r?$')
        if ($entry.Success) { [int]$entry.Groups[1].Value }
    }
}
function Pane-ByLabel([string]$Label) {
    ((Control @('list')).sessions | Where-Object label -eq $Label).id
}
function Transfer-Result([uint64]$Pane, [string]$Id) {
    $events = (Control @('events','--pane',"$Pane",'--since','0','--timeout','0')).journal.events
    $events | Where-Object { $_.kind -ceq 'sftp-transfer' -and $_.data.transfer_id -ceq $Id }
}
function Reject-TransferId([string]$Id) {
    $reply = & $Cli --pid $app.Id sftp cancel-transfer $Id | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $reply.ok -or $reply.error -notmatch 'no longer active') {
        throw "Expected stale transfer ID to fail, got $($reply | ConvertTo-Json -Compress)"
    }
}

$alphaTrace = $null
$betaTrace = $null
$waiting = $null
$waitPath = Join-Path $State 'wait-alpha.json'
# A local folder with the same name as beta's existing regular file.
$collision = Join-Path $State 'picker\payload'
$null = [IO.Directory]::CreateDirectory($collision)
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','first-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $alphaTrace = Open-PeerTraceReader (Join-Path $alphaRoot 'transfer-trace')
    $betaTrace = Open-PeerTraceReader (Join-Path $betaRoot 'transfer-trace')
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $alpha = Wait-Until 'first SSH pane' { Pane-ByLabel 'first-ssh' }
    $null = Control @('wait-for-text','--pane',"$alpha",'--timeout','15','src/trace.rs')

    Run-Palette 'SFTP transfers'
    $null = Wait-Until 'empty transfer tab' { Find-Element $empty $text }
    Press-Key 0x77
    Wait-Focus $alpha
    Run-Palette 'Open files here'
    $null = Wait-Until 'first SSH directory' { Find-Element 'bulk-alpha' $button }
    Click "Select entries$ellipsis"
    foreach ($name in 'bulk-alpha','queued-alpha') {
        $mark = "Mark $name"
        (Wait-CheckBox $mark ([System.Windows.Automation.ToggleState]::Off)).Toggle()
        $null = Wait-CheckBox $mark ([System.Windows.Automation.ToggleState]::On)
    }
    Click 'Download marked items'
    Choose-Folder 'alpha'
    $alphaBytes = Wait-BlockedRead $alphaTrace
    Run-Palette 'SFTP files'

    $profile = (([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles).'second-ssh'
    Run-Palette "New tab with second-ssh    $($profile.user)@$($profile.host):$($profile.port)"
    $beta = Wait-Until 'second SSH pane' { Pane-ByLabel 'second-ssh' }
    Wait-Focus $beta
    $null = Control @('wait-for-text','--pane',"$beta",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Click 'beta folder/'
    Click "Download folder$ellipsis"
    Choose-Folder 'beta'
    $betaBytes = Wait-BlockedRead $betaTrace

    Run-Palette 'SFTP transfers'
    $alphaCancel = "Cancel transfer for Pane $alpha"
    $betaCancel = "Cancel transfer for Pane $beta"
    $alphaSize = (Get-Item -LiteralPath (Join-Path $alphaRoot 'shell directory/bulk-alpha')).Length
    $null = Wait-Until 'both transfers and their byte progress' {
        (Find-Element $alphaCancel $button) -and (Find-Element $betaCancel $button) -and
            (Find-Element "Downloading /shell directory/bulk-alpha$($dot)Item 1 of 2" $text) -and
            (Find-Element 'Downloading folder /shell directory/beta folder' $text) -and
            (Find-Element "$alphaBytes / $alphaSize bytes" $text) -and
            (Find-Element "$betaBytes bytes" $text)
    }
    $rows = @((Control @('sftp','list-transfers')).transfers)
    $first = @($rows | Where-Object pane -eq $alpha)
    $second = @($rows | Where-Object pane -eq $beta)
    $filtered = @((Control @('sftp','list-transfers','--pane',"$beta")).transfers)
    if ($rows.Count -ne 2 -or $first.Count -ne 1 -or $second.Count -ne 1 -or
        $filtered.Count -ne 1 -or $filtered[0].transfer_id -cne $second[0].transfer_id -or
        $first[0].transfer_id -ceq $second[0].transfer_id -or
        $first[0].operation -cne 'download-file' -or $first[0].state -cne 'running' -or
        $first[0].batch.item -ne 1 -or $first[0].batch.total -ne 2 -or
        $first[0].progress.bytes -ne $alphaBytes -or $first[0].progress.total -ne $alphaSize -or
        $second[0].operation -cne 'download-folder' -or $second[0].progress.bytes -ne $betaBytes) {
        throw "Unexpected transfer snapshots: $($rows | ConvertTo-Json -Depth 5 -Compress)"
    }
    $firstId = $first[0].transfer_id
    $secondId = $second[0].transfer_id
    $timedOut = & $Cli --pid $app.Id sftp wait-transfer $firstId --timeout 1 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $timedOut.ok -or $timedOut.error -notmatch 'still active') {
        throw "Expected the blocked transfer to outlast the wait: $($timedOut | ConvertTo-Json -Compress)"
    }
    $waiting = Start-Process -FilePath $Cli -ArgumentList @('--pid',"$($app.Id)",'sftp','wait-transfer',$firstId,'--timeout','30') -WindowStyle Hidden -PassThru -RedirectStandardOutput $waitPath
    $null = $waiting.Handle
    $parts = $firstId.Split(':')
    Reject-TransferId ('{0}:{1}:{2}' -f $parts[0], ([uint64]$parts[1] + 1), $parts[2])
    $cancel = Control @('sftp','cancel-transfer',$firstId)
    if ($cancel.transfer_id -cne $firstId -or $cancel.state -cne 'cancelling') {
        throw 'Expected cancellation of the exact first transfer'
    }
    $repeated = Control @('sftp','cancel-transfer',$firstId)
    if ($repeated.state -cne 'already-cancelling') { throw 'Repeated cancellation was not acknowledged' }
    $null = Wait-Until 'cancellation remains on the transfers tab' {
        $alphaRow = Find-Element $alphaCancel $button
        $betaRow = Find-Element $betaCancel $button
        $alphaRow -and !$alphaRow.Current.IsEnabled -and $betaRow -and $betaRow.Current.IsEnabled
    }
    [IO.File]::Delete($alphaGate)
    $null = Wait-Until 'only the unrelated transfer remains' {
        !(Find-Element $alphaCancel $button) -and (Find-Element $betaCancel $button)
    }
    $cancelled = @(Transfer-Result $alpha $firstId)
    if ($cancelled.Count -ne 1 -or !$cancelled[0].data.background -or
        $cancelled[0].data.outcome -cne 'cancelled' -or
        $cancelled[0].data.message -notmatch 'Cancelled download.*0 of 2 items completed') {
        throw 'The pane journal did not report the cancelled batch by ID'
    }
    $null = Wait-Until 'cancelled result shown below the active transfer' {
        (Find-Element 'Recent transfers' $text) -and
            (Find-Element "Cancelled$dot$($cancelled[0].data.message)" $text) -and
            (Find-Element $betaCancel $button)
    }
    if (Find-Element "Open download folder for transfer $firstId" $button) {
        throw 'A cancelled batch without saved items offered an Explorer action in history'
    }
    Set-NativeExpansion "Transfer item details for $firstId" $true
    $alphaLocal = Join-Path $State 'picker\alpha\bulk-alpha'
    $null = Wait-Until 'cancelled item paths and the skipped queue count' {
        (Find-Element "Remote${dot}/shell directory/bulk-alpha" $text) -and
            (Test-TransferDestination $alphaLocal) -and
            (Find-Element '1 item did not start' $text)
    }
    if (Find-Element "Remote${dot}/shell directory/queued-alpha" $text) {
        throw 'A queued item was shown as attempted'
    }
    if (Find-Element "Show remote entry for item 1 of transfer $firstId" $button) {
        throw 'A cancelled transfer offered a completed-item shortcut'
    }
    if (!$waiting.WaitForExit(15000)) { throw 'The named-pipe waiter did not return' }
    $waitReply = [IO.File]::ReadAllText($waitPath) | ConvertFrom-Json
    if ($waiting.ExitCode -ne 0 -or !$waitReply.ok -or
        $waitReply.result.transfer.transfer_id -cne $firstId -or
        $waitReply.result.transfer.outcome -cne 'cancelled' -or
        $waitReply.result.sequence -ne $cancelled[0].sequence) {
        throw "Wrong cancellation result from wait-transfer (exit $($waiting.ExitCode), expected ID $firstId and sequence $($cancelled[0].sequence)): $($waitReply | ConvertTo-Json -Depth 5 -Compress)"
    }
    Reject-TransferId $firstId

    # Inspect the attempted download while beta is still transferring. The
    # cancelled batch must not restart, and no queued file may be opened.
    Click "Show remote source for transfer $firstId"
    Wait-Focus $alpha
    $null = Wait-Until 'cancelled download selected in the first drawer' {
        $actions = Find-Element 'Selected entry actions' $button
        (Find-Element '/shell directory' $text) -and $actions -and $actions.Current.IsEnabled
    }
    Invoke-SftpEntryAction "Properties$ellipsis"
    $null = Wait-Until 'the attempted remote file is selected rather than the skipped item' {
        $field = Find-Element 'File properties'
        if ($field -and $field.Current.AutomationId -eq 'sftp-properties-text') {
            $properties = $field.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
            $properties.DocumentRange.GetText(-1) -cmatch '(?m)^Path  /shell directory/bulk-alpha(?:\r|\n|$)'
        }
    }
    Click 'Close properties'
    $null = Wait-Until 'source properties closed' { !(Find-Element 'Close properties' $button) }
    $active = @((Control @('sftp','list-transfers')).transfers)
    $wire = [Text.Encoding]::UTF8.GetString((Read-PeerTrace $alphaTrace))
    if ($active.Count -ne 1 -or $active[0].transfer_id -cne $secondId -or
        $active[0].state -cne 'running' -or $active[0].progress.bytes -ne $betaBytes -or
        [regex]::Matches($wire, 'OPEN /shell directory/bulk-alpha').Count -ne 1 -or
        $wire.Contains('OPEN /shell directory/queued-alpha')) {
        throw 'Inspecting a stopped item restarted the batch or disturbed the second transfer'
    }
    Run-PaletteAfterDialog 'SFTP transfers'
    Click "Open SFTP drawer for Pane $beta"
    Wait-Focus $beta
    $null = Wait-Until 'second transfer is visible in the originating drawer' { Find-Element 'Cancel transfer' $button }
    [IO.File]::Delete($betaGate)
    $finished = Wait-Until 'foreground completion in the transfer journal' { Transfer-Result $beta $secondId }
    if ($finished.data.background -or $finished.data.outcome -cne 'completed' -or
        $finished.data.message -notmatch 'Downloaded /shell directory/beta folder') {
        throw 'The pane journal did not report the foreground folder download'
    }
    $retained = Control @('sftp','wait-transfer',$secondId,'--timeout','1')
    if ($retained.sequence -ne $finished.sequence -or $retained.transfer.outcome -cne 'completed') {
        throw 'A late waiter did not receive the retained foreground result'
    }
    Run-Palette 'SFTP transfers'
    $null = Wait-Until 'no active transfers and both results remain' {
        (Find-Element $empty $text) -and
            (Find-Element "Completed$dot$($finished.data.message)" $text) -and
            (Find-Element "Cancelled$dot$($cancelled[0].data.message)" $text) -and
            (Find-Element "Show download in File Explorer for transfer $secondId" $button)
    }
    if (@((Control @('sftp','list-transfers')).transfers).Count -ne 0) {
        throw 'The control pipe still lists an ended transfer'
    }
    Set-NativeExpansion "Transfer item details for $secondId" $true
    $betaLocal = Join-Path $State 'picker\beta\beta folder'
    $null = Wait-Until 'completed folder details replace the expanded cancelled batch' {
        (Find-Element "Remote${dot}/shell directory/beta folder" $text) -and
            (Test-TransferDestination $betaLocal) -and
            !(Find-Element '1 item did not start' $text)
    }
    $remoteAction = "Show remote entry for item 1 of transfer $secondId"
    Click $remoteAction
    Wait-Focus $beta
    $null = Wait-Until 'transferred folder selected in its original SSH drawer' {
        $open = Find-Element 'Open folder' $button
        (Find-Element '/shell directory' $text) -and $open -and $open.Current.IsEnabled
    }
    Click 'Open folder'
    $null = Wait-Until 'the selected entry was the transferred folder' {
        (Find-Element '/shell directory/beta folder' $text) -and (Find-Element 'payload' $button)
    }

    # A failed upload may have no new entry to select. Browse away before
    # inspecting so that merely focusing the old drawer cannot pass this check.
    Invoke-SftpFolderAction "Upload folder$ellipsis"
    $dialog = Wait-Until 'owned upload folder picker' { Find-OwnedDialog 'Choose a folder to upload' }
    Select-DialogItem $dialog 'payload'
    $null = Wait-Until 'accept colliding upload folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    $failureEvent = Wait-Until 'upload blocked by existing remote file' {
        $events = (Control @('events','--pane',"$beta",'--since',"$($finished.sequence)",'--timeout','0')).journal.events
        $events | Where-Object { $_.kind -ceq 'sftp-transfer' -and $_.data.outcome -ceq 'failed' }
    }
    if ($failureEvent.data.message -notmatch 'Could not upload folder /shell directory/beta folder/payload.*already exists') {
        throw "Unexpected upload failure: $($failureEvent.data.message)"
    }
    $failedId = $failureEvent.data.transfer_id
    $inspectAction = "Inspect destination folder for transfer $failedId"
    Click 'Up'
    $null = Wait-Until 'left the upload destination' { Find-Element 'beta folder/' $button }
    Run-Palette 'SFTP transfers'
    Set-NativeExpansion "Transfer item details for $failedId" $true
    Click $inspectAction
    Wait-Focus $beta
    $null = Wait-Until 'failed upload opens its parent without selecting the colliding file' {
        $actions = Find-Element 'Selected entry actions' $button
        (Find-Element '/shell directory/beta folder' $text) -and (Find-Element 'payload' $button) -and
            $actions -and !$actions.Current.IsEnabled
    }

    $null = Control @('send-text','--pane',"$beta",'--no-paste','--base64','BA==')
    Run-Palette 'SFTP transfers'
    $null = Wait-Until 'failed upload cannot inspect a disconnected transport' {
        $inspect = Find-Element $inspectAction $button
        $inspect -and !$inspect.Current.IsEnabled
    }
    Set-NativeExpansion "Transfer item details for $secondId" $true
    $null = Wait-Until 'completed history cannot browse a disconnected transport' {
        $remote = Find-Element $remoteAction $button
        $remote -and !$remote.Current.IsEnabled -and
            (Find-Element "Show download in File Explorer for transfer $secondId" $button).Current.IsEnabled
    }
    $export = "Save recent transfers as JSON$ellipsis"
    $reportPath = Join-Path $State 'sftp-transfers.json'
    Click $export
    $dialog = Wait-Until 'owned transfer history save dialog' {
        Find-OwnedDialog 'Save recent SFTP transfers as JSON'
    }
    $suggested = Get-ExportSuggestion $dialog 'sftp-transfers.json'
    $null = Wait-Until 'cancel the export' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'export available after cancel' {
        $item = Find-Element $export $button
        $item -and $item.Current.IsEnabled
    }
    if ([IO.File]::Exists((Join-Path $State $suggested))) { throw 'Cancelled export created a history file' }
    $null = Control @('close-pane','--pane',"$beta")
    $closedCaption = "second-ssh${dot}Pane ${beta}${dot}$($profile.user)@$($profile.host):$($profile.port)${dot}Pane closed"
    $savedAction = "Show download in File Explorer for transfer $secondId"
    $null = Wait-Until 'closed pane still has its transfer result and local action' {
        $remote = Find-Element $remoteAction $button
        $local = Find-Element $savedAction $button
        (Find-Element $closedCaption $text) -and $remote -and !$remote.Current.IsEnabled -and
            $local -and $local.Current.IsEnabled
    }
    Click $export
    $dialog = Wait-Until 'owned transfer history save dialog reopens' {
        Find-OwnedDialog 'Save recent SFTP transfers as JSON'
    }
    Set-ExportFixtureName $dialog 'sftp-transfers.json'
    $null = Wait-Until 'confirm the export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the history report has been published' { [IO.File]::Exists($reportPath) }

    $report = [IO.File]::ReadAllText($reportPath) | ConvertFrom-Json
    if ($report.schema_version -ne 1 -or $report.transfers.Count -ne 3) {
        throw 'Export did not capture all three results exactly once'
    }
    $failed = $report.transfers[0]
    if ($failed.transfer_id -cne $failedId -or $failed.outcome -cne 'failed' -or $failed.saved_download -or
        $failed.details.stopped.remote -cne '/shell directory/beta folder/payload' -or
        ![FixtureDialog]::SameDestination($collision, $failed.details.stopped.local)) {
        throw 'The failed upload lost its original paths in the closed pane history'
    }
    $saved = $report.transfers[1]
    if ($saved.transfer_id -cne $secondId -or $saved.pane.id -ne $beta -or
        $saved.pane.label -cne 'second-ssh' -or $saved.ssh.host -cne $profile.host -or
        $saved.ssh.user -cne $profile.user -or $saved.ssh.port -ne $profile.port -or
        $saved.finished_unix_ms -ne $finished.timestamp_ms -or $saved.outcome -cne 'completed' -or
        $saved.saved_download.kind -cne 'folder' -or ![FixtureDialog]::SameDestination($betaLocal, $saved.saved_download.path) -or
        $saved.details.completed.Count -ne 1 -or
        $saved.details.completed[0].remote -cne '/shell directory/beta folder' -or
        $saved.details.completed[0].bytes_transferred -le 0) {
        throw "Unexpected completed transfer report: $($saved | ConvertTo-Json -Depth 8 -Compress)"
    }
    $stopped = $report.transfers[2]
    if ($stopped.transfer_id -cne $firstId -or $stopped.outcome -cne 'cancelled' -or !$stopped.background -or
        $stopped.finished_unix_ms -ne $cancelled[0].timestamp_ms -or $stopped.saved_download -or
        ![FixtureDialog]::SameDestination($alphaLocal, $stopped.details.stopped.local) -or
        $stopped.details.stopped.outcome -cne 'cancelled' -or $stopped.details.not_started -ne 1) {
        throw "Unexpected stopped transfer report: $($stopped | ConvertTo-Json -Depth 8 -Compress)"
    }
    Set-NativeExpansion "Transfer item details for $failedId" $true
    $null = Wait-Until 'closed pane cannot inspect the failed upload' {
        $inspect = Find-Element $inspectAction $button
        $inspect -and !$inspect.Current.IsEnabled
    }
    Click $savedAction
    # Shell32 may wait for an Explorer instance on a private CI desktop.
    # The fixture records the parsed item only after Shell32 returns.
    $trace = Wait-Until 'Explorer receives the file system path from the closed pane history' { Read-ExplorerTrace } -TimeoutSeconds 65
    if ($trace.action -cne 'select' -or
        ![FixtureDialog]::SameDestination($betaLocal, $trace.path)) {
        throw "Closed history sent the wrong Explorer action or path: $($trace | ConvertTo-Json -Compress)"
    }
} catch {
    $failure = $_
    $details = if ($window) {
        try { (Get-NativeTextLabels | Where-Object { $_ -match '^(Remote|Windows|Cancelled|Downloading|Failed) | did not start$| bytes$' }) -join ' | ' } catch { }
    }
    $alphaWire = if ($alphaTrace) { [Text.Encoding]::UTF8.GetString((Read-PeerTrace $alphaTrace)) }
    $betaWire = if ($betaTrace) { [Text.Encoding]::UTF8.GetString((Read-PeerTrace $betaTrace)) }
    throw "$failure at $($failure.ScriptStackTrace). Transfer details: [$details]. First peer: $alphaWire Second peer: $betaWire"
} finally {
    if ($waiting) {
        if (!$waiting.HasExited) { $waiting.Kill(); $waiting.WaitForExit() }
        $waiting.Dispose()
    }
    [IO.File]::Delete($alphaGate)
    [IO.File]::Delete($betaGate)
    if ($alphaTrace) { $alphaTrace.Dispose() }
    if ($betaTrace) { $betaTrace.Dispose() }
    Close-FixtureApp $app
}
