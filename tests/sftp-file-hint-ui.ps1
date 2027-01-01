[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_CODE_TRACE = Join-Path $State 'code-trace'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-location'
$env:W11TERM_UI_SMOKE = '1'
$env:W11TERM_WORD_SELECTION_SMOKE = $State
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"keyboard_hints":"F8","command_palette":"F7"}}')
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$rustLocation = 'Source line 11 ' + [char]0xb7 + ' Column 1'
$textPattern = [System.Windows.Automation.TextPattern]::Pattern

function Select-FileHint([uint32]$Key, [string]$Expected) {
    Press-Key 0x77 # F8
    $null = Wait-Until 'keyboard hints' { (Get-NativeTextLabels) -like 'Type a hint label*' }
    Press-Key $Key
    try {
        $null = Wait-Until "file actions for $Expected" {
            (Get-NativeTextLabels) -like $Expected
        }
    } catch {
        $current = Control @('get-text','--pane',"$($pane.id)")
        $hint = (Get-NativeTextLabels) -like '*Esc cancel*'
        throw "$_ Expected grid $($viewport.cols)x$($viewport.rows), got $($current.cols)x$($current.rows). Hint: '$hint'"
    }
}

function Select-MarkedFileArguments {
    Select-FileHint 0x44 'Enter copy*Q copy argument*logs/check.log'
    # Mark D, C and A in reverse order, leaving the unmarked image focused.
    foreach ($key in 0x20,0x25,0x20,0x25,0x25,0x20,0x09) { Press-Key $key }
    $null = Wait-Until 'three shell arguments available while the unmarked image has focus' {
        (Get-NativeTextLabels) -like '*3 marked*Q copy arguments*F2 draft*src/chart.PNG'
    }
}

function Undo-HintedPaths([string]$Expected) {
    Invoke-Button (Wait-Until 'undo the most recent path batch' {
        $undo = Find-Element 'Undo paths' $button
        if ($undo -and $undo.Current.IsEnabled) { $undo }
    })
    Wait-Until 'undo restores the exact draft and leaves no older paths to undo' {
        $field = Find-Element 'Command draft' ([System.Windows.Automation.ControlType]::Edit)
        $undo = Find-Element 'Undo paths' $button
        if ($field -and (!$undo -or !$undo.Current.IsEnabled)) {
            if ($field.GetCurrentPattern($value).Current.Value -ceq $Expected) { $field }
        }
    }
}

function Invoke-PathClick([string]$Needle) {
    $request = Join-Path $State 'ctrl-click'
    $pending = "$request.tmp"
    [IO.File]::WriteAllText($pending, $Needle)
    [IO.File]::Move($pending, $request)
    $null = Wait-Until "Ctrl+click $Needle" { !(Test-Path -LiteralPath $request) }
}

function Close-FileDrawer {
    Invoke-Button (Wait-Until 'close the source folder' { Find-Element 'Close files' $button })
    $null = Wait-Until 'return to the SSH pane' { !(Find-Element 'Close files' $button) }
    # The drawer can leave the automation tree before the terminal publishes
    # its full-width frame. A resize dismisses any hints on the narrower grid.
    $null = Wait-Until 'the original SSH grid after closing Files' {
        $grid = Control @('get-text','--pane',"$($pane.id)")
        $grid.cols -eq $viewport.cols -and $grid.rows -eq $viewport.rows -and
            $grid.text.Contains('src/chart.PNG') -and $grid.text.Contains('src/task runner.py')
    }
}

function Check-Chart {
    $null = Wait-Until 'show the remote chart with its original dimensions' {
        $image = Find-Element 'Image preview of chart.PNG' ([System.Windows.Automation.ControlType]::Image) -Visible
        $image -and $image.Current.AutomationId -eq 'sftp-preview-image' -and
            $image.Current.BoundingRectangle.Width -gt 0 -and (Find-Element ('80 ' + [char]0xd7 + ' 40 pixels'))
    }
    Invoke-Button (Find-Element 'Close preview' $button)
    $null = Wait-Until 'close chart' { !(Find-Element 'Close preview' $button) }
    Close-FileDrawer
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','build complete')
    $viewport = Wait-Until 'measured viewport with all three diagnostics' {
        $grid = Control @('get-text','--pane',"$($pane.id)")
        if (($grid.cols -ne 80 -or $grid.rows -ne 24) -and $grid.text.Contains('src/trace.rs') -and
            $grid.text.Contains('src/chart.PNG') -and $grid.text.Contains('src/task runner.py')) { $grid }
    }
    $pane = (Control @('list')).sessions[0]
    # Mark the Python path and the image. Neither marking nor cancelling
    # should touch the private clipboard, open a file or start a transfer.
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before marks')
    Select-FileHint 0x43 'Enter copy*src/task runner.py'
    foreach ($key in 0x20,0x25,0x20) { Press-Key $key } # Space Left Space
    $null = Wait-Until 'two file hints marked' { (Get-NativeTextLabels) -like '*2 marked*' }
    Press-Key 0x1b
    $null = Wait-Until 'Escape dismisses the marked hint set' { !((Get-NativeTextLabels) -like '*2 marked*') }
    if ((Read-ClipboardFixture) -cne 'before marks') { throw 'Marking or Escape copied a path' }

    Select-FileHint 0x42 'Enter copy*src/chart.PNG'
    Press-Key 0x43 # C still copies just this image path after cancelling.
    $null = Wait-Until 'one unmarked hint copied after Escape' {
        (Read-ClipboardFixture) -ceq 'src/chart.PNG' -and !((Get-NativeTextLabels) -like 'Enter copy*src/chart.PNG')
    }

    # Mark C and B, unmark B, then mark A. Move back onto unmarked B
    # before copying to prove C uses the marked set in screen order.
    Select-FileHint 0x43 'Enter copy*src/task runner.py'
    foreach ($key in 0x20,0x25,0x20,0x20,0x25,0x20,0x09) { Press-Key $key }
    $null = Wait-Until 'two marks remain after toggling the image off' {
        (Get-NativeTextLabels) -like '*2 marked*'
    }
    Press-Key 0x43
    $null = Wait-Until 'copy marked paths without quotes or source positions' {
        (Read-ClipboardFixture) -ceq "src/trace.rs`r`nsrc/task runner.py" -and
            !((Get-NativeTextLabels) -like '*2 marked*')
    }
    if (Find-Element 'Close files' $button) { throw 'Copying hints opened Files' }

    # The shell moved to /shell directory/src after the build. Resolve both
    # diagnostics against the original command directory, retaining coordinates.
    Select-FileHint 0x41 'Enter copy*A copy location*src/trace.rs'
    Press-Key 0x41 # A selects the first hint, then copies its full location.
    $null = Wait-Until 'copy the Rust diagnostic with its original line and column' {
        (Read-ClipboardFixture) -ceq '/shell directory/src/trace.rs:11:1' -and
            !((Get-NativeTextLabels) -like 'Enter copy*src/trace.rs')
    }
    if (Find-Element 'Close files' $button) { throw 'Copying one location opened Files' }

    # Mark the Python traceback first and Rust second, leaving the image focused.
    Select-FileHint 0x43 'Enter copy*src/task runner.py'
    foreach ($key in 0x20,0x25,0x25,0x20,0x09) { Press-Key $key } # Space Left Left Space Tab
    $null = Wait-Until 'two marked locations with the unmarked image focused' {
        (Get-NativeTextLabels) -like '*2 marked*A copy locations*src/chart.PNG'
    }
    Press-Key 0x41
    $null = Wait-Until 'copy marked locations in screen order without the focused image' {
        (Read-ClipboardFixture) -ceq "/shell directory/src/trace.rs:11:1`r`n/shell directory/src/task runner.py:4" -and
            !((Get-NativeTextLabels) -like '*2 marked*')
    }
    if (Find-Element 'Close files' $button) { throw 'Copying marked locations opened Files' }

    # The echo fixture is now in /shell directory/src. Add an independent
    # command and a link after the existing three diagnostics (D and E).
    $osc = [string][char]27 + ']133;'
    $output = "${osc}A`a$ ${osc}B`atest`r`n${osc}C`alogs/check.log:5:9`r`n${osc}D;0`ahttps://example.test`r`n"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($output))
    $null = Control @('send-text','--pane',"$($pane.id)",'--no-paste','--base64',$encoded)
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','10','https://example.test')
    Select-MarkedFileArguments
    Press-Key 0x51 # Q
    $arguments = "'/shell directory/src/trace.rs' '/shell directory/src/task runner.py' '/shell directory/src/logs/check.log'"
    $null = Wait-Until 'one POSIX argument per file in screen order, using each command directory' {
        (Read-ClipboardFixture) -ceq $arguments -and !((Get-NativeTextLabels) -like '*3 marked*')
    }
    if (Find-Element 'Close files' $button) { throw 'Quoting file hints opened Files' }

    Select-FileHint 0x44 'Enter copy*logs/check.log'
    foreach ($key in 0x20,0x09,0x20,0x25) { Press-Key $key } # Mark D and E, then focus D
    $null = Wait-Until 'a file and URL marked' { (Get-NativeTextLabels) -like '*2 marked*logs/check.log' }
    Press-Key 0x51
    $null = Wait-Until 'the URL rejects the entire set' {
        (Get-NativeTextLabels) -like 'Copy failed: Hint e has no safe shell path*'
    }
    if ((Read-ClipboardFixture) -cne $arguments) { throw 'A mixed selection copied a partial argument list' }
    Press-Key 0x1b
    $null = Wait-Until 'close the copy error' { !((Get-NativeTextLabels) -like 'Copy failed:*') }

    # The fixture echoes input verbatim. Keep an editable prefix at the
    # prompt and check the wire so even an otherwise invisible Enter fails.
    $fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
    $reader = Open-PeerTraceReader (Join-Path $fixture 'keyboard-input.bin')
    try {
        $before = [Text.Encoding]::UTF8.GetString((Read-PeerTrace $reader))
        $prompt = "${osc}A`ahint> ${osc}B`a"
        $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($prompt))
        $null = Control @('send-text','--pane',"$($pane.id)",'--no-paste','--base64',$encoded)
        $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','10','hint>')
        foreach ($letter in 'cat '.ToCharArray()) { Post-Key 0x102 ([uint32]$letter) }
        $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','10','hint> cat')
        [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before insert')
        Select-FileHint 0x44 'Enter copy*I insert argument*logs/check.log'
        foreach ($key in 0x20,0x09,0x20,0x25) { Press-Key $key } # Mark D and E, then focus D
        $null = Wait-Until 'the marked set includes the URL' { (Get-NativeTextLabels) -like '*2 marked*logs/check.log' }
        if ((Get-NativeTextLabels) -like '*2 marked*F2 draft*') { throw 'A URL offered to draft partial arguments' }
        Press-Key 0x49 # I
        $null = Wait-Until 'a URL blocks insertion of the entire set' { (Get-NativeTextLabels) -like 'Insert failed:*' }
        if ((Read-ClipboardFixture) -cne 'before insert') { throw 'A rejected insertion changed the clipboard' }
        Press-Key 0x1b
        $null = Wait-Until 'close the insertion error' { !((Get-NativeTextLabels) -like 'Insert failed:*') }

        # Keep an independent editable prompt on SSH. F2 must touch neither
        # the prompt nor the clipboard, even when the draft already has text.
        Select-FileHint 0x42 'Enter copy*F2 draft*src/chart.PNG'
        Press-Key 0x71
        $editor = Wait-PickerEditor 'Command draft' 'inspect one hinted SSH file'
        $value = [System.Windows.Automation.ValuePattern]::Pattern
        $draft = $editor.GetCurrentPattern($value)
        $imageArg = "'/shell directory/src/chart.PNG'"
        if ($draft.Current.Value -cne "ls -ld -- $imageArg") { throw 'Wrong command for a single hinted file' }
        $null = Undo-HintedPaths ''
        $null = Press-FocusedKey 27
        $null = Wait-Until 'Esc closes the restored empty draft' { !(Find-Element 'Command draft') }

        Select-FileHint 0x42 'Enter copy*F2 draft*src/chart.PNG'
        Press-Key 0x71
        $editor = Wait-PickerEditor 'Command draft' 'draft the image path again'
        $null = Wait-Until 'appending a path offers undo again' { Find-Element 'Undo paths' $button }
        $edited = "stat -- $imageArg  " # Preserve both trailing spaces across append and undo.
        $editor.GetCurrentPattern($value).SetValue($edited)
        $null = Wait-Until 'a manual edit clears path undo' {
            $undo = Find-Element 'Undo paths' $button
            !$undo -or !$undo.Current.IsEnabled
        }
        $null = Press-FocusedKey 27
        $null = Wait-Until 'Esc hides the edited draft' { !(Find-Element 'Command draft') }

        Select-MarkedFileArguments
        Press-Key 0x71
        $editor = Wait-PickerEditor 'Command draft' 'append the same marked paths as Q'
        $draft = $editor.GetCurrentPattern($value)
        if ($draft.Current.Value -cne "$edited$arguments") {
            throw 'F2 lost the edited prefix, changed path order or appended the unmarked image again'
        }
        $null = Press-FocusedKey 27
        $null = Wait-Until 'Esc hides the appended paths' { !(Find-Element 'Command draft') }
        Run-Palette ('Compose command' + [char]0x2026)
        $null = Wait-PickerEditor 'Command draft' 'reopen the three marked arguments'
        $editor = Undo-HintedPaths $edited
        $editor.GetCurrentPattern($value).SetValue('')
        $null = Press-FocusedKey 27
        $null = Wait-Until 'Esc closes the cleared draft' { !(Find-Element 'Command draft') }
        if ((Read-ClipboardFixture) -cne 'before insert') { throw 'Drafting hinted paths changed the clipboard' }
        if ([Text.Encoding]::UTF8.GetString((Read-PeerTrace $reader)) -cne ($before + $prompt + 'cat ')) {
            throw 'Drafting hinted paths sent input to SSH'
        }

        Select-FileHint 0x44 'Enter copy*logs/check.log'
        foreach ($key in 0x20,0x25,0x25,0x25,0x20,0x09) { Press-Key $key } # D then A, focus B
        $null = Wait-Until 'two marked paths can be inserted' {
            (Get-NativeTextLabels) -like '*2 marked*I insert arguments*src/chart.PNG'
        }
        Press-Key 0x49
        $null = Wait-Until 'insertion returns to the same SSH input line' {
            !((Get-NativeTextLabels) -like '*2 marked*') -and
                (Control @('get-text','--pane',"$($pane.id)")).text.Contains("hint> cat '/shell directory/src/trace.rs'")
        }
        Post-Key 0x102 ([uint32][char]'x') # Typing continues directly after the final argument.
        $line = "cat '/shell directory/src/trace.rs' '/shell directory/src/logs/check.log'x"
        $expected = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($before + $prompt + $line))
        $null = Wait-Until 'only the two arguments reached SSH, with no partial insert or Enter' {
            [Convert]::ToBase64String((Read-PeerTrace $reader)) -ceq $expected
        }
        if ((Read-ClipboardFixture) -cne 'before insert') { throw 'Inserting paths changed the clipboard' }
    } finally { $reader.Dispose() }

    Invoke-PathClick 'src/other.rs'
    if (Find-Element 'Close files' $button) { throw 'A concealed suffix opened Files' }
    Invoke-PathClick 'src/chart.PNG'
    $null = Wait-Until 'Ctrl+click selects the image in its remote folder without opening it' {
        (Find-Element '/shell directory/src') -and (Find-Element 'chart.PNG' $button) -and
            (Find-Element 'Selected entry actions' $button).Current.IsEnabled -and !(Find-Element 'Close preview' $button)
    }
    Close-FileDrawer
    Invoke-PathClick 'trace.rs:11'
    $null = Wait-Until 'Ctrl+click previews the source line reported in the terminal' {
        (Find-Element $rustLocation) -and
            (Find-Element 'fn at_diagnostic() {}').Current.AutomationId -eq 'sftp-preview-match-line'
    }
    Invoke-Button (Find-Element 'Edit' $button)
    $launch = Wait-Until 'open the source in VS Code' {
        $open = Find-Element 'Open in VS Code' $button
        if ($open -and $open.Current.IsEnabled) { $open }
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_CODE_TRACE) { throw 'Ctrl+click launched the editor automatically' }
    Invoke-Button $launch
    $rustCopy = Wait-Until 'VS Code receives both original coordinates' {
        if (![IO.File]::Exists($env:W11TERM_TEST_CODE_TRACE)) { return }
        $arg = [IO.File]::ReadAllText($env:W11TERM_TEST_CODE_TRACE)
        if ($arg.EndsWith('trace.rs:11:1')) { $arg }
    }
    # Closing stashes the working copy and intentionally blocks editing a
    # second preview. Discard only this fixture's unchanged Rust draft.
    Invoke-Button (Wait-Until 'return from the Rust working copy' {
        if (Find-Element 'Review saved changes' $button) { Find-Element 'Back to editor' $button }
    })
    Invoke-Button (Wait-Until 'release the fixture draft' { Find-Element ('Discard draft' + [char]0x2026) $button })
    Invoke-Button (Wait-Until 'confirm release of the fixture draft' { Find-Element 'Discard draft' $button })
    $null = Wait-Until 'close clicked source' { !(Find-Element 'Close editor' $button) -and !(Find-Element 'Resume draft' $button) }
    Close-FileDrawer
    Select-FileHint 0x41 'Enter copy*R reveal in SFTP*P preview text*L open log at line 11*src/trace.rs'
    Press-Key 9 # Tab advances from the typed label to the image.
    $null = Wait-Until 'next hint has its own preview action' {
        (Get-NativeTextLabels) -like 'Enter copy*P preview image*src/chart.PNG'
    }
    Press-Key 0x25 # Left returns to the source diagnostic.
    $null = Wait-Until 'previous hint restores the source line' {
        (Get-NativeTextLabels) -like 'Enter copy*P preview text*L open log at line 11*src/trace.rs'
    }
    Press-Key 0x50 # P
    $null = Wait-Until 'highlight line eleven with surrounding source' {
        (Find-Element $rustLocation) -and
            (Find-Element 'fn at_diagnostic() {}').Current.AutomationId -eq 'sftp-preview-match-line' -and
            (Find-Element 'fn later() {}') -and (Find-Element 'Show full file' $button)
    }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $find = Wait-Until 'find in captured text' { Find-Element 'Find in preview' }
    $find.GetCurrentPattern($value).SetValue('FN ')
    $null = Wait-Until 'literal case-insensitive preview search' {
        (Get-NativeTextLabels) -like 'Match 1 of 2*Line 11'
    }
    $find.SetFocus()
    $null = Wait-Until 'preview query has focus' { $find.Current.HasKeyboardFocus }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'Enter selects the second match' {
        ((Get-NativeTextLabels) -like 'Match 2 of 2*Line 12') -and
            (Find-Element 'fn later() {}').Current.AutomationId -eq 'sftp-preview-match-line'
    }
    Invoke-Button (Find-Element 'Copy source location' $button)
    $null = Wait-Until 'copy the selected match with the full path and no file contents' {
        (Find-Element 'Copied location for line 12') -and
            (Read-ClipboardFixture) -ceq '/shell directory/src/trace.rs:12'
    }
    $find.GetCurrentPattern($value).SetValue(':2')
    $null = Wait-Until 'jump to a specific line' { Find-Element 'Source line 2' }
    $find.GetCurrentPattern($value).SetValue('not-present')
    $null = Wait-Until 'missing match has no stale copy action' {
        (Find-Element 'No matching lines') -and !(Find-Element 'Copy source location' $button)
    }
    $find.GetCurrentPattern($value).SetValue('')
    $null = Wait-Until 'clearing restores the original diagnostic' {
        (Find-Element $rustLocation) -and (Find-Element 'Show full file' $button)
    }
    Invoke-Button (Find-Element 'Copy source location' $button)
    $null = Wait-Until 'copy the original diagnostic line' {
        (Find-Element 'Copied location for line 11') -and
            (Read-ClipboardFixture) -ceq '/shell directory/src/trace.rs:11:1'
    }
    Invoke-Button (Find-Element 'Show full file' $button)
    $null = Wait-Until 'preview the source and offer editing' {
        $field = Find-Element 'File contents'
        if (!$field -or $field.Current.AutomationId -ne 'sftp-preview-text') { return }
        $text = $field.GetCurrentPattern($textPattern).DocumentRange.GetText(-1)
        $text.Contains('fn at_diagnostic() {}') -and $text.Contains('fn later() {}') -and (Find-Element 'Edit' $button).Current.IsEnabled
    }
    Invoke-Button (Find-Element 'Back to source line' $button)
    $null = Wait-Until 'return to the same source line and column' { Find-Element $rustLocation }
    Invoke-Button (Find-Element 'Close preview' $button)
    $null = Wait-Until 'leave the source visible in its SFTP folder' { Find-Element 'trace.rs' $button }
    Close-FileDrawer
    Select-FileHint 0x42 'Enter copy*P preview image*src/chart.PNG'
    Press-Key 0x50 # P
    Check-Chart
    Run-PaletteAfterDialog ('Preview SFTP file' + [char]0x2026)
    $line = Wait-Until 'line number for a plain text file' { Find-Element 'Open at line' }
    $line.GetCurrentPattern($value).SetValue('0')
    # The palette resolves a freshly typed path from the current directory.
    # The hint above resolves src/chart.PNG from the earlier build's parent.
    (Find-Element 'Remote file path').GetCurrentPattern($value).SetValue('chart.PNG')
    Invoke-Button (Wait-Until 'image preview ignores a hidden line error' {
        $open = Find-Element 'Preview image' $button
        if ($open -and $open.Current.IsEnabled -and !(Find-Element 'Open at line')) { $open }
    })
    Check-Chart
    Select-FileHint 0x43 'Enter copy*P preview text*L open log at line 4*src/task runner.py'
    Press-Key 0x50 # P
    $null = Wait-Until 'preview the line from the Python traceback' {
        (Find-Element 'Source line 4') -and
            (Find-Element 'check_status()').Current.AutomationId -eq 'sftp-preview-match-line'
    }
    Invoke-Button (Find-Element 'Edit' $button)
    $launch = Wait-Until 'open the captured source in VS Code' {
        $open = Find-Element 'Open in VS Code' $button
        if ($open -and $open.Current.IsEnabled) { $open }
    }
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_CODE_TRACE) -cne $rustCopy) { throw 'Preview started the editor automatically' }
    Invoke-Button $launch
    $copy = Wait-Until 'pass a local working copy and source line 4 to VS Code' {
        if (![IO.File]::Exists($env:W11TERM_TEST_CODE_TRACE)) { return }
        $arg = [IO.File]::ReadAllText($env:W11TERM_TEST_CODE_TRACE)
        if ($arg.EndsWith('task runner.py:4')) { $arg.Substring(0, $arg.Length - 2) }
    }
    if ([IO.File]::ReadAllText($copy) -cne "# task`n`n# check`ncheck_status()`n") {
        throw 'The local working copy did not preserve the complete source'
    }
    Invoke-Button (Wait-Until 'close the external editor' {
        if (Find-Element 'Review saved changes' $button) { Find-Element 'Close editor' $button }
    })
    $current = (Control @('list')).sessions | Where-Object id -eq $pane.id
    if (!$current.active -or $current.connection_generation -ne $pane.connection_generation) {
        throw 'Preview replaced the selected SSH connection'
    }
} finally {
    Close-FixtureApp $app
}
