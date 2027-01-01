param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/directory-actions.ps1')

$keymap.shortcuts.compose_command = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$working = [IO.Directory]::CreateDirectory((Join-Path $fixture 'work area'))
[IO.File]::WriteAllText((Join-Path $working.FullName 'worker.txt'), 'working folder')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'argument.txt'
[IO.File]::WriteAllText((Join-Path $fixture 'process-details-mode'), 'many-arguments')
$shellAction = 'Open shell in working directory'
$shellMenu = 'Working directory shell options'
$filesAction = 'Open working directory in Files'
$executableAction = 'Show executable in Files'
$target = Join-Path $fixture 'process-executable-target'
$copyAll = 'Copy all arguments for shell'
$composeAll = 'Compose from process arguments'

function Assert-DisabledVectorActions {
    $null = Wait-Until 'unsafe or filtered arguments block full copy and composition' {
        $copy = Find-Element $copyAll $button
        $compose = Find-Element $composeAll $button
        $copy -and !$copy.Current.IsEnabled -and $compose -and !$compose.Current.IsEnabled
    }
}

function Test-ArgumentDraft([string]$Expected) {
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $screen = (Control @('get-text','--pane',"$source")).text
    # The previous copy contains exactly the desired command. Replace it so
    # an accidental second copy would be visible.
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before compose')
    Click $composeAll
    $editor = Wait-PickerEditor 'Command draft' 'compose from the inspected process'
    if ($editor.GetCurrentPattern($value).Current.Value -cne $Expected) {
        throw 'The draft did not preserve every quoted argument including argv[0]'
    }
    $null = Press-FocusedKey 27
    $null = Wait-Until 'the hidden draft blocks replacement but still permits copying' {
        $compose = Find-Element $composeAll $button
        !(Find-Element 'Command draft') -and $compose -and !$compose.Current.IsEnabled -and
            (Find-Element $copyAll $button).Current.IsEnabled
    }
    Wait-Focus $source
    Press-Key 0x7c # F13 reopens the retained draft in this pane.
    $editor = Wait-PickerEditor 'Command draft' 'resume the process arguments'
    $draft = $editor.GetCurrentPattern($value)
    if ($draft.Current.Value -cne $Expected) { throw 'Esc changed the process argument draft' }
    $draft.SetValue('')
    $null = Press-FocusedKey 27
    $null = Wait-Until 'clearing the draft enables composition again' {
        !(Find-Element 'Command draft') -and (Find-Element $composeAll $button).Current.IsEnabled
    }
    if ((Read-ClipboardFixture) -cne 'before compose' -or (Control @('get-text','--pane',"$source")).text -cne $screen) {
        throw 'Composing process arguments changed the clipboard or the SSH screen'
    }
}

function Set-ArgumentFilter([string]$Query) {
    $box = Wait-Until 'argument filter' {
        Find-Element 'Filter command arguments' ([System.Windows.Automation.ControlType]::Edit)
    }
    $box.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}

function Add-ArgumentPath([int]$Index, [string]$Expected) {
    $action = "Argument $Index actions"
    $pathScroll = @{scroll = $null}
    $revealPath = { Move-NativeControlIntoView (Find-Element $action $button) $pathScroll -HalfPage }
    $choice = Get-NativeMenuAction $action 'Add path to command draft' -VisibleItem -Reveal $revealPath
    $null = Wait-Until 'the path can also be revealed in Files' {
        Find-Element 'Show path in SSH Files' ([System.Windows.Automation.ControlType]::MenuItem) -Visible
    }
    Invoke-Button $choice
    $editor = Wait-PickerEditor 'Command draft' "add the path from argument $Index"
    if ($editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $Expected) {
        throw "Argument $Index did not add just its resolved path as one shell argument"
    }
}

function Test-ArgumentCopy([int]$Index, [string]$Action, [string]$Expected) {
    $argumentButton = "Copy argument $Index"
    $argumentScroll = @{scroll = $null}
    $reveal = { Move-NativeControlIntoView (Find-Element $argumentButton $button) $argumentScroll -HalfPage }
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before copy')
    $choice = Get-NativeMenuAction $argumentButton $Action -Reveal $reveal -VisibleItem
    if ($Index -eq 3) {
        # Cross a dashboard timer tick with the menu open.
        Start-Sleep -Milliseconds 1150
        if ($choice.Current.IsOffscreen -or !$choice.Current.IsEnabled) { throw 'Argument menu closed during a sample' }
    }
    Invoke-Button $choice
    $null = Wait-Until "clipboard value for argument $Index" { (Read-ClipboardFixture) -ceq $Expected }
    if ($argumentScroll.scroll -and $argumentScroll.scroll.Current.VerticallyScrollable) {
        $argumentScroll.scroll.SetScrollPercent(-1,0)
    }
}

function Test-InspectorShell([string]$Executable, [string]$Back, [string]$Marker) {
    $null = Wait-Until "verified directory for $Executable" {
        (Find-Element $Executable) -and (Find-Element '/work area') -and
            (Find-Element $filesAction $button) -and (Find-Element $shellAction $button).Current.IsEnabled
    }
    # WinUI calls a partially clipped icon visible. Reset any offset left by
    # the previous argument page before checking both rows at the window DPI.
    $scroll = Find-NativeVerticalScroll (Find-Element $shellAction $button)
    if ($scroll -and $scroll.Current.VerticalScrollPercent -gt 0) {
        $scroll.SetScrollPercent(-1, 0)
    }
    $dpi = Assert-ProcessToolRow
    $null = Wait-Until 'destination caret fits beside the one-click split' {
        $main = Find-Element $shellAction $button -Visible
        $caret = Find-Element $shellMenu $button -Visible
        if (!$main -or !$caret) { return }
        $a = $main.Current.BoundingRectangle
        $b = $caret.Current.BoundingRectangle
        $b.Left -ge $a.Right -and [Math]::Abs($b.Top - $a.Top) -le 2 -and
            [Math]::Abs($b.Width - 20 * $dpi / 96) -le 2 -and [Math]::Abs($b.Height - $a.Height) -le 2
    }
    # Both inspectors include argv[0]. Only the ordinary worker has a final empty argument.
    $name = $Executable.Split('/')[-1]
    $expected = "'$name' '--label' 'two words'"
    $count = 3
    if ($name -ceq 'worker') {
        $expected += " ''"
        $count = 4
    }
    $feedback = "Copied $count arguments for a POSIX shell"
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before full copy')
    Click $copyAll
    $null = Wait-Until "complete quoted arguments for $Executable" {
        (Read-ClipboardFixture) -ceq $expected -and (Find-Element $feedback)
    }
    Test-ArgumentDraft $expected
    Test-ArgumentCopy 2 'Copy value' 'two words'
    $null = Wait-Until "argument copy feedback for $Executable" {
        (Find-Element 'Copied argument 2') -and !(Find-Element $feedback)
    }
    [IO.File]::WriteAllText($target, $Executable)
    Click $executableAction
    $null = Wait-Until "SFTP selects $Executable without previewing it" {
        $actions = Find-Element 'Selected entry actions' $button
        (Find-Element '/usr/bin') -and (Find-Element $name $button) -and
            $actions -and $actions.Current.IsEnabled -and !(Find-Element $Back $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until "Back restores $Executable to its inspector" {
        (Find-Element $Executable) -and (Find-Element $Back $button) -and
            (Find-Element $executableAction $button -Visible) -and !(Find-Element 'Close files' $button)
    }
    Click $filesAction
    $null = Wait-Until "the working folder for $Executable" {
        (Find-Element '/work area') -and (Find-Element 'worker.txt' $button) -and (Find-Element 'Close files' $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until "Back shows the original directory button for $Executable" {
        (Find-Element $filesAction $button -Visible) -and (Find-Element $Back $button) -and
            !(Find-Element 'Close files' $button)
    }
    $original = Sessions | Where-Object active
    Click $shellAction
    $child = Wait-DirectoryChild $original 2 'right'
    Wait-Text $child.id 'workspace-command-started'
    Wait-Focus $child.id
    Send-Remote $child.id $Marker
    $null = Wait-Until "same inspector on the new shell for $Executable" {
        (Find-Element $Executable) -and (Find-Element $Back $button) -and
            (Find-Element $shellAction $button).Current.IsEnabled -and !(Find-Element 'Close files' $button) -and
            !(Find-Element 'Copied argument 2')
    }
    $null = Control @('close-pane','--pane',"$($child.id)")
    Wait-Focus $original.id
    $mode, $label = if ($Marker -eq 'process-live') { 'tab','New tab' } else { 'below','Split below source pane' }
    $scroll = @{scroll = $null}
    $reveal = { Move-NativeControlIntoView (Find-Element $shellMenu $button) $scroll -HalfPage }
    $choice = Get-NativeMenuAction $shellMenu $label -Reveal $reveal -VisibleItem
    Start-Sleep -Milliseconds 1150
    if ($choice.Current.IsOffscreen -or !$choice.Current.IsEnabled) { throw 'Shell menu closed during a sample' }
    Invoke-Button $choice
    $child = Wait-DirectoryChild $original 2 $mode
    Wait-Text $child.id 'workspace-command-started'
    Wait-Focus $child.id
    Send-Remote $child.id "$Marker-$mode"
    $null = Wait-Until "same inspection after opening $mode" {
        (Find-Element $Executable) -and (Find-Element $Back $button) -and (Find-Element $shellMenu $button)
    }
    $null = Control @('close-pane','--pane',"$($child.id)")
    Wait-Focus $original.id
    Click $Back
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','150','--rows','24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $source = (Sessions).id
    Wait-Text $source 'ready'
    # The shell reports another folder. No new shell should use it.
    $null = Control @('send-text','--pane',"$source",'--no-paste','report-current')
    Wait-Text $source 'current-reported'
    Run-Palette 'SSH Health'
    Click 'Processes'
    Click 'Inspect PID 42'
    $null = Wait-Until 'a working directory in another filesystem cannot be opened' {
        (Find-Element '/work area') -and !(Find-Element $filesAction $button) -and
            !(Find-Element $shellAction $button) -and !(Find-Element $shellMenu $button)
    }
    $null = Wait-Until 'argument page preserves word boundaries and empty values' {
        (Find-Element 'Page 1 of 2') -and (Find-Element 'two words') -and
        (Find-Element 'Empty argument') -and !(Find-Element 'Copy argument 8' $button)
    }
    Assert-DisabledVectorActions # The newline and invalid UTF-8 are on page two.
    Test-ArgumentCopy 3 'Copy for shell' "''"

    # An unsafe argv still contains individually usable paths. The absolute
    # --log value is independent of the process's inaccessible working folder.
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $edit = [System.Windows.Automation.ControlType]::Edit
    $screen = (Control @('get-text','--pane',"$source")).text
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before path draft')
    Set-ArgumentFilter '#12'
    $null = Wait-Until 'only the named log option matches' {
        (Find-Element 'Argument 12 actions' $button) -and !(Find-Element 'Copy argument 0' $button)
    }
    Assert-DisabledVectorActions
    $logDraft = "ls -ld -- '/var/log/my worker.log'"
    Add-ArgumentPath 12 $logDraft
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Esc restores the filtered log argument in SSH Health' {
        $filter = Find-Element 'Filter command arguments' $edit
        !(Find-Element 'Command draft' $edit) -and (Find-Element 'Argument 12 actions' $button) -and
            $filter -and $filter.GetCurrentPattern($value).Current.Value -ceq '#12'
    }

    Set-ArgumentFilter 'cfg'
    $null = Wait-Until 'fuzzy match across argument pages' {
        (Find-Element 'Argument 11 actions' $button) -and !(Find-Element 'Copy argument 0' $button) -and
        !(Find-Element 'Next arguments' $button)
    }
    Add-ArgumentPath 11 "$logDraft /usr/bin/worker"
    Click 'Undo paths'
    $restored = Wait-Until 'undo removes only the config path and restores the retained log draft' {
        $field = Find-Element 'Command draft' $edit
        if ($field -and $field.GetCurrentPattern($value).Current.Value -ceq $logDraft) { $field }
    }
    $restored.GetCurrentPattern($value).SetValue('')
    $null = Press-FocusedKey 27
    $null = Wait-Until 'return to the config option without opening Files' {
        !(Find-Element 'Command draft' $edit) -and (Find-Element 'Argument 11 actions' $button) -and
            !(Find-Element 'Close files' $button)
    }
    if ((Read-ClipboardFixture) -cne 'before path draft' -or (Control @('get-text','--pane',"$source")).text -cne $screen) {
        throw 'Drafting argument paths changed the clipboard or SSH screen'
    }

    Set-ArgumentFilter '#8'
    $null = Wait-Until 'original index selected from the second page' {
        (Find-Element 'Copy argument 8' $button) -and !(Find-Element 'Argument 11 actions' $button)
    }
    Assert-DisabledVectorActions # The filter shows only a printable value.
    Test-ArgumentCopy 8 'Copy value' 'it''s $literal'
    Set-ArgumentFilter '#99'
    $null = Wait-Until 'empty filtered list has no old copy actions' {
        (Find-Element 'No matching arguments') -and !(Find-Element 'Copy argument 8' $button)
    }
    Set-ArgumentFilter ''
    $null = Wait-Until 'clearing the argument filter restores page one' {
        (Find-Element 'Page 1 of 2') -and (Find-Element 'Copy argument 0' $button)
    }
    Click 'Next arguments'
    $null = Wait-Until 'later arguments retain indices and forbid unsafe copies' {
        (Find-Element 'Page 2 of 2') -and (Find-Element 'Copy argument 8' $button) -and
        (Find-Element 'Copy argument 9' $button) -and !(Find-Element 'Copy argument 9' $button).Current.IsEnabled -and
        (Find-Element 'Copy argument 10' $button) -and !(Find-Element 'Copy argument 10' $button).Current.IsEnabled
    }
    Test-ArgumentCopy 8 'Copy for shell' ("'it'\''s " + '$literal' + "'")
    $pathScroll = @{scroll = $null}
    $revealPath = { Move-NativeControlIntoView (Find-Element 'Argument 11 actions' $button) $pathScroll -HalfPage }
    Invoke-Button (Get-NativeMenuAction 'Argument 11 actions' 'Show path in SSH Files' -VisibleItem -Reveal $revealPath)
    $null = Wait-Until 'a named option selects its path without starting a preview' {
        (Find-Element '/usr/bin') -and (Find-Element 'worker' $button) -and
            (Find-Element 'Selected entry actions' $button).Current.IsEnabled -and
            !(Find-Element 'Close preview' $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back restores the same argument page' {
        (Find-Element 'Page 2 of 2') -and (Find-Element 'Argument 11 actions' $button -Visible) -and
            (Find-Element 'Back to processes' $button) -and !(Find-Element 'Close files' $button)
    }
    foreach ($choice in 'Preview file', 'Open as log') {
        $pathScroll = @{scroll = $null}
        $revealPath = { Move-NativeControlIntoView (Find-Element 'Argument 12 actions' $button) $pathScroll -HalfPage }
        Invoke-Button (Get-NativeMenuAction 'Argument 12 actions' $choice -VisibleItem -Reveal $revealPath)
        $isLog = $choice -eq 'Open as log'
        $viewer = if ($isLog) { 'Log lines' } else { 'File contents' }
        $close = if ($isLog) { 'Close log' } else { 'Close preview' }
        $null = Wait-Until "the named argument opens in $viewer" {
            $document = Read-NativeDocumentText (Find-Element $viewer)
            $document -and $document.Contains('argument log fixture') -and
                (!$isLog -or (Find-Element 'Follow log' $button))
        }
        Click $close
        $null = Wait-Until 'the named document returns to its directory' {
            (Find-Element 'my worker.log' $button) -and !(Find-Element $close $button)
        }
        Click 'Go back in active view'
        $null = Wait-Until 'the inspected PID retains the argument page after viewing the file' {
            (Find-Element 'Page 2 of 2') -and (Find-Element 'Argument 12 actions' $button -Visible) -and
                (Find-Element 'Back to processes' $button) -and !(Find-Element 'Close files' $button)
        }
    }
    # The process cwd is in another mount namespace. An absolute log path
    # names a folder in the SSH login even when the worker cwd is unavailable.
    $original = Sessions | Where-Object active
    $pathScroll = @{scroll = $null}
    Invoke-Button (Get-NativeMenuAction 'Argument 12 actions' 'Split below source pane' -Submenu 'Shell in containing folder' -VisibleItem -Reveal $revealPath)
    $logShell = Wait-DirectoryChild $original 2 'below'
    Wait-Text $logShell.id 'workspace-command-started'
    Wait-Focus $logShell.id
    Send-Remote $logShell.id 'argument-live'
    $null = Wait-Until 'keep the process and argument page in the log folder split' {
        (Find-Element 'Page 2 of 2') -and (Find-Element 'Argument 12 actions' $button) -and
            !(Find-Element 'Close files' $button)
    }
    $null = Control @('close-pane','--pane',"$($logShell.id)")
    Wait-Focus $original.id
    [IO.File]::WriteAllText($target, '/usr/bin/different')
    Click $executableAction
    $null = Wait-Until 'a changed executable cannot select a different binary' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('The executable changed') }) -and
            (Find-Element 'Back to processes' $button) -and !(Find-Element 'Close files' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'process-details-mode'), 'same-directory')
    Click 'Refresh process details'
    $null = Wait-Until 'refresh discards the previous argument page and copy status' {
        (Find-Element 'Copy argument 0' $button) -and !(Find-Element 'Copy argument 8' $button) -and
        !(Find-Element 'Copied argument 8 for a POSIX shell')
    }
    Test-InspectorShell '/usr/bin/worker' 'Back to processes' 'process-live'

    Click 'Systemd services'
    Click 'Inspect service worker@demo.service'
    Click 'Inspect main process'
    $null = Wait-Until 'a changed service invocation cannot launch a shell' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('The service main process changed') }) -and
            !(Find-Element $filesAction $button) -and !(Find-Element $shellAction $button) -and
            !(Find-Element $shellMenu $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'service-main-process-mode'), 'ok')
    Click 'Refresh main process'
    Test-InspectorShell '/usr/bin/service-worker' 'Back to service details' 'service-live'
    Wait-Focus $source
    Send-Remote $source 'parent-live'
    if ((Control @('get-text','--pane',"$source")).text.Contains('workspace-command-started')) {
        throw 'A split replaced the original shell'
    }
} finally {
    Close-FixtureApp $app
}
