[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -AssemblyName System.Drawing
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_UI_SMOKE = '1'
$env:W11TERM_SCROLLBAR_SMOKE = $State
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard.txt'
$profiles = Join-Path $State 'profiles.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","focus_left":"F4","focus_right":"F10","find":"F6","next_failed_command":"F9","previous_failed_command":"F8","previous_command_output":"F1","next_command_output":"F2","inspect_command_in_view":"F13","copy_command_in_view":"F14","copy_command_output_in_view":"F15","save_command_output_in_view":"F16","copy_command_markdown_in_view":"F17","insert_command_in_view":"F18"}}')
$edit = [System.Windows.Automation.ControlType]::Edit
$statusId = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::AutomationIdProperty,'find-status')

function Read-Rail([int]$Pane) {
    $request = Join-Path $State 'rail-capture'
    $pending = Join-Path $State 'pending-capture'
    [IO.File]::WriteAllText($pending,"$Pane")
    [IO.File]::Move($pending,$request)
    $null = Wait-Until "GPU readback from pane $Pane" { ![IO.File]::Exists($request) }
    $png = [Drawing.Bitmap]::new((Join-Path $State 'rail.png'))
    try {
        $stripes = [Collections.Generic.List[object]]::new()
        $failures = [Collections.Generic.List[object]]::new()
        $lastFailed = $false
        $trackRows = 0
        $prior = ''
        for ($y = 0; $y -lt $png.Height; $y++) {
            $kind = ''
            $track = $false
            $failed = $false
            for ($x = 0; $x -lt $png.Width; $x++) {
                $c = $png.GetPixel($x,$y)
                # The rail painter uses yellow #FFD84C and orange #FF7B29.
                if ($c.R -ge 251 -and [math]::Abs($c.G-216) -le 3 -and [math]::Abs($c.B-76) -le 3 -and !$kind) { $kind = 'hit' }
                if ($c.R -ge 251 -and [math]::Abs($c.G-123) -le 3 -and [math]::Abs($c.B-41) -le 3) { $kind = 'current' }
                if ($c.R -ge 251 -and [math]::Abs($c.G-104) -le 3 -and [math]::Abs($c.B-123) -le 3) { $failed = $true }
                if (([math]::Abs($c.R-41) -le 2 -and [math]::Abs($c.G-46) -le 2 -and [math]::Abs($c.B-54) -le 2) -or
                    ([math]::Abs($c.R-143) -le 2 -and [math]::Abs($c.G-153) -le 2 -and [math]::Abs($c.B-166) -le 2)) { $track = $true }
            }
            if ($track) { $trackRows++ }
            if ($failed) {
                if (!$lastFailed) { $failures.Add([pscustomobject]@{ Top=$y; Bottom=$y }) }
                else { $failures[$failures.Count-1].Bottom = $y }
            }
            $lastFailed = $failed
            if ($kind) {
                if ($prior -cne $kind) { $stripes.Add([pscustomobject]@{ Kind=$kind; Top=$y; Bottom=$y }) }
                else { $stripes[$stripes.Count-1].Bottom = $y }
            }
            $prior = $kind
        }
        return [pscustomobject]@{ Height=$png.Height; TrackRows=$trackRows; Stripes=$stripes.ToArray(); Failures=$failures.ToArray() }
    } finally { $png.Dispose() }
}
function Assert-Marks([int]$Pane, [int]$Current) {
    $rail = Read-Rail $Pane
    $stripes = $rail.Stripes
    if ($rail.TrackRows -lt $rail.Height / 2 -or $stripes.Count -ne 3) {
        throw "Expected three visible marks on the SSH scrollbar. Readback: $($rail | ConvertTo-Json -Compress)"
    }
    $expected = @(0.10,0.50,0.875)
    for ($i = 0; $i -lt 3; $i++) {
        $actual = ($stripes[$i].Top + $stripes[$i].Bottom + 1) / (2.0 * $rail.Height)
        $kind = if ($i + 1 -eq $Current) { 'current' } else { 'hit' }
        if ([math]::Abs($actual-$expected[$i]) -gt 0.055 -or $stripes[$i].Kind -cne $kind) {
            throw "Expected $kind at $($expected[$i]), found $($stripes[$i].Kind) at $actual. Find result $Current."
        }
    }
    $picked = $stripes[$Current-1]
    $ordinary = $stripes[$Current % 3]
    if ($picked.Bottom-$picked.Top -le $ordinary.Bottom-$ordinary.Top) { throw 'The current mark is not taller than an ordinary hit' }
}
function Assert-Unmarked([int]$Pane, [bool]$HasHistory) {
    $rail = Read-Rail $Pane
    if ($rail.Stripes.Count -ne 0 -or
        (!$HasHistory -and $rail.Failures.Count -gt 0) -or
        ($HasHistory -and $rail.TrackRows -lt $rail.Height / 2) -or
        (!$HasHistory -and $rail.TrackRows -gt 0)) {
        throw "Unexpected rail for pane $Pane (scrollable $HasHistory): $($rail | ConvertTo-Json -Compress)"
    }
}
function Assert-Failures([int]$Pane) {
    $rail = Read-Rail $Pane
    if ($rail.Failures.Count -ne 2) { throw "Expected two failure marks: $($rail | ConvertTo-Json -Compress)" }
    $expected = @(0.20,0.675)
    for ($i = 0; $i -lt 2; $i++) {
        $mark = $rail.Failures[$i]
        $actual = ($mark.Top + $mark.Bottom + 1) / (2.0 * $rail.Height)
        if ([math]::Abs($actual-$expected[$i]) -gt 0.04) { throw "Failure mark $i rendered at $actual" }
    }
    return $rail.Failures
}
function Get-SshDocument {
    Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh') ([System.Windows.Automation.ControlType]::Document)
}
function Top-Of-Ssh {
    $document = Get-SshDocument
    if ($document) {
        $pattern = $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
        return ($pattern.GetVisibleRanges()[0].GetText(-1) -split '\r?\n')[0].TrimEnd()
    }
}
function Click-Failure([int]$Pane, $Mark) {
    $center = [int][math]::Floor(($Mark.Top + $Mark.Bottom) / 2.0)
    Invoke-RailGesture $Pane "failure:$center"
}
function Invoke-RailGesture([int]$Pane, [string]$Gesture) {
    $pending = Join-Path $State 'staged-pointer'
    $request = Join-Path $State 'rail-pointer'
    [IO.File]::WriteAllText($pending, "$Pane $Gesture")
    [IO.File]::Move($pending, $request)
    $null = Wait-Until "complete $Gesture" { ![IO.File]::Exists($request) }
}
function Follow-SshOutput {
    $doc = Wait-Until 'SSH document after Find' { Get-SshDocument }
    $scroll = $doc.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $scroll.SetScrollPercent(-1, 100)
    $null = Wait-Until 'following live SSH output' { $scroll.Current.VerticalScrollPercent -eq 100 }
}
function Close-FindAtOrigin([string]$Suffix) {
    [IO.File]::Delete([IO.File]::ReadAllText((Join-Path $State "find-gate$Suffix")))
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15',"find-append$Suffix-ready")
    $null = Wait-PickerEditor 'Find in scrollback' 'Shift+Esc with incoming output'
    Invoke-RailGesture $ssh 'shift-escape'
    $null = Wait-Until 'Shift+Esc closed Find' { !(Find-Element 'Find in scrollback' $edit) }
}
function Status {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$statusId).Current.Name
}
function Confirm-CommandInView([string]$Name, [string]$ExitStatus, [string]$Row) {
    $button = [System.Windows.Automation.ControlType]::Button
    $selected = "Selected, $Name " + [char]0xb7 + " $ExitStatus"
    $null = Wait-Until "command history selects $selected" { Find-Element $selected $button }
    $format = Wait-Until 'the transcript copy option' { Find-Element 'Copy command and output as Markdown' $button }
    if ($Name -ceq 'report --all') {
        Invoke-Button $format
        $null = Wait-Until 'copy the selected history entry without leaving history' {
            (Find-Element 'Copied Markdown') -and
                ([string](Read-ClipboardFixture)).Replace([string][char]13,'') -ceq $markdown
        }
        Invoke-Button (Find-Element 'Copy output' $button)
        $null = Wait-Until 'plain output stays independent of Markdown' {
            ([string](Read-ClipboardFixture)).Replace([string][char]13,'') -ceq $expected
        }
    } elseif ($format.Current.IsEnabled) {
        throw 'A capture without a shell command offered a transcript'
    }
    Invoke-Button (Wait-Until 'return from the selected command' { Find-Element 'Return to pane' $button })
    Wait-Focus $ssh
    $null = Wait-Until "return preserves $Row" { (Top-Of-Ssh) -ceq $Row }
}
function Send-Bytes([int]$Pane, [string]$Data) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Data))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$encoded)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','128','--rows','30') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $original = (Control @('list')).sessions[0]
    $ssh = $original.id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','line 200')
    Run-Palette 'Split right with Palette PowerShell'
    $localPane = Wait-Until 'PowerShell split' { ((Control @('list')).sessions | Where-Object label -ceq 'Palette PowerShell').id }
    Wait-Focus $localPane
    $null = Control @('wait-for-text','--pane',"$localPane",'--timeout','15','PS ')
    Send-Bytes $localPane ('$global:markPid=$PID; 1..90 | % { "neighbor-row-$_" }; "neighbor-ready-" + $PID + "-done"' + [char]13)
    $pidFrame = Control @('wait-for-text','--pane',"$localPane",'--regex','--timeout','15','neighbor-ready-([0-9]+)-done')
    $localPid = [regex]::Match($pidFrame.text,'neighbor-ready-([0-9]+)-done').Groups[1].Value
    $failures = @(Assert-Failures $ssh)
    if ((Read-Rail $localPane).Failures.Count -ne 0) { throw 'Failure marks leaked into PowerShell' }
    Click-Failure $ssh $failures[0]
    Wait-Focus $localPane
    Press-Key 0x73 # F4 focuses SSH.
    Wait-Focus $ssh
    $null = Wait-Until 'clicked marker aligns the old failure' { (Top-Of-Ssh) -ceq 'line 040 failed' }
    $field = Open-Palette 'Next command output'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Next command output')
    Invoke-PaletteResult 'Next command output    F2'
    $null = Wait-Until 'the palette finds successful output without a prompt' { (Top-Of-Ssh) -ceq 'line 060 succeeded' }
    $captures = (Control @('list-commands','--pane',"$ssh")).commands
    Press-Key 0x7d # F14 copies the command reported by the shell.
    $null = Wait-Until 'copy the visible command line' {
        (Read-ClipboardFixture) -ceq 'report --all'
    }
    $markdown = @('**Command**','','```text','report --all','```','','**Output** (exit 0)','','```text','line 060 succeeded','','end of output','```','') -join [char]10
    Press-Key 0x80 # F17, optional Markdown shortcut.
    $null = Wait-Until 'copy the command in view together with status and full output' {
        ([string](Read-ClipboardFixture)).Replace([string][char]13,'') -ceq $markdown -and (Top-Of-Ssh) -ceq 'line 060 succeeded'
    }
    Press-Key 0x7d
    $null = Wait-Until 'copy command alone again' { (Read-ClipboardFixture) -ceq 'report --all' }
    $transcript = 'Copy command and output in view as Markdown'
    $field = Open-Palette $transcript
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($transcript)
    Invoke-PaletteResult "$transcript    F17"
    $null = Wait-Until 'the palette copies the same capture' {
        ([string](Read-ClipboardFixture)).Replace([string][char]13,'') -ceq $markdown
    }
    $field = Open-Palette 'Copy command output in view'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Copy command output in view')
    Invoke-PaletteResult 'Copy command output in view    F15'
    $expected = 'line 060 succeeded' + [char]10 + [char]10 + 'end of output'
    $null = Wait-Until 'copy the full output with a blank line' {
        ([string](Read-ClipboardFixture)).Replace([string][char]13,'') -ceq $expected
    }
    $saveLabel = 'Save command output in view' + [char]0x2026
    Press-Key 0x7f # F16 opens the Save dialog for the earlier capture.
    $title = 'Save command output'
    $dialog = Wait-OwnedDialog $title
    $null = Wait-Until 'cancel export of the visible command' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel returns to the same command' { !(Find-OwnedDialog $title) -and (Top-Of-Ssh) -ceq 'line 060 succeeded' }
    $field = Open-PickerAfterDialog 'Search commands' 0x76
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($saveLabel)
    Invoke-PaletteResult "$saveLabel    F16"
    $dialog = Wait-OwnedDialog $title
    $path = Join-Path $State 'earlier command.txt'
    $report = $captures | Where-Object command -CEQ 'report --all' | Select-Object -First 1
    $suggestion = "pane-$ssh-command-$($report.id).txt"
    $null = Wait-Until 'the suggested file identifies the selected pane and capture' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $path, $suggestion)
    }
    $null = Wait-Until 'save the captured output' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the output is saved and the same block stays in view' {
        [IO.File]::Exists($path) -and !(Find-OwnedDialog $title) -and (Top-Of-Ssh) -ceq 'line 060 succeeded' -and
            ((Get-NativeTextLabels) -join ' | ').Contains("Saved command output from pane $ssh to ")
    }
    $bytes = [Text.Encoding]::UTF8.GetBytes($expected.Replace("`n", "`r`n"))
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($path)) -cne [Convert]::ToBase64String($bytes)) {
        throw 'Saving a command in view changed the output or included unrelated rows'
    }
    Wait-Focus $ssh
    Press-Key 0x7f
    $report = Join-Path $State 'earlier command.md'
    Save-ComparisonDialog $title $report 'Command and output (*.md)'
    $null = Wait-Until 'saving Markdown preserves the clipboard and the exact command in view' {
        [IO.File]::Exists($report) -and [IO.File]::ReadAllText($report) -ceq $markdown -and
            ([string](Read-ClipboardFixture)).Replace([string][char]13,'') -ceq $expected -and
            (Top-Of-Ssh) -ceq 'line 060 succeeded'
    }
    Wait-Focus $ssh
    Press-Key 0x7c # F13 opens the older success rather than the latest command.
    Confirm-CommandInView 'report --all' 'exit 0' 'line 060 succeeded'
    Press-Key 0x71
    $null = Wait-Until 'the next output includes failures' { (Top-Of-Ssh) -ceq 'line 135 failed' }
    Press-Key 0x81 # F18 cannot fall back to a newer line for a capture without a command.
    Press-Key 0x7d # The shell did not report a command here.
    $field = Open-Palette 'Open command in view'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Open command in view')
    Invoke-PaletteResult 'Open command in view    F13'
    $failure = $captures | Where-Object exit_code -eq 17 | Select-Object -First 1
    Confirm-CommandInView "Command $($failure.id)" 'exit 17' 'line 135 failed'
    if (([string](Read-ClipboardFixture)).Replace([string][char]13,'') -cne $expected) {
        throw 'A missing command line overwrote the previous copy'
    }
    Press-Key 0x7e # F15 still has output to copy.
    $null = Wait-Until 'copy output from the selected failure' {
        (Read-ClipboardFixture) -ceq 'line 135 failed'
    }
    Press-Key 0x71
    $null = Wait-Until 'a missing exit code still counts as output' { (Top-Of-Ssh) -ceq 'line 155 unknown' }
    foreach ($row in 'line 135 failed','line 060 succeeded','line 040 failed') {
        Press-Key 0x70
        $null = Wait-Until "the previous output starts at $row" { (Top-Of-Ssh) -ceq $row }
    }
    $field = Open-Palette 'Next failed command'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Next failed command')
    Invoke-PaletteResult 'Next failed command    F9'
    $null = Wait-Until 'palette skips the success to the next failure' { (Top-Of-Ssh) -ceq 'line 135 failed' }
    Press-Key 0x77
    $null = Wait-Until 'previous failure shortcut returns to the first failure' { (Top-Of-Ssh) -ceq 'line 040 failed' }
    Press-Key 0x78
    $null = Wait-Until 'next failure shortcut skips the success' { (Top-Of-Ssh) -ceq 'line 135 failed' }
    Press-Key 0x77
    $null = Wait-Until 'previous failure returns after a keyboard jump' { (Top-Of-Ssh) -ceq 'line 040 failed' }
    Assert-Unmarked $ssh $true

    Press-Key 0x71 # F2 returns to the earlier successful report.
    $null = Wait-Until 'the insertion target is the scrolled report' { (Top-Of-Ssh) -ceq 'line 060 succeeded' }
    Run-Palette 'Broadcast typing to panes'
    $stop = 'Stop broadcasting typing'
    $button = [System.Windows.Automation.ControlType]::Button
    $null = Wait-Until 'broadcast active' { Find-Element $stop $button }
    Press-Key 0x81 # Never insert while broadcasting.
    Run-Palette 'Enable read-only pane input'
    $null = Wait-Until 'locking SSH stops broadcast' {
        ((Control @('list')).sessions | Where-Object id -eq $ssh).read_only -and !(Find-Element $stop $button)
    }
    Press-Key 0x81 # Never insert while read-only.
    Run-Palette 'Disable read-only pane input'
    $null = Wait-Until 'writable again with the same report still in view' {
        !((Control @('list')).sessions | Where-Object id -eq $ssh).read_only -and (Top-Of-Ssh) -ceq 'line 060 succeeded'
    }
    Press-Key 0x81
    try {
        $null = Wait-Until 'F18 returns to the live prompt with the earlier command' {
            $doc = Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh') ([System.Windows.Automation.ControlType]::Document)
            if ($doc) {
                $pattern = $doc.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
                $pattern.GetVisibleRanges()[0].GetText(-1).Contains('line 200> report --all')
            }
        }
    } catch {
        $live = (Control @('get-text','--pane',"$ssh")).text -split '\r?\n' | Select-Object -Last 6
        $labels = (Get-NativeTextLabels | Select-Object -First 12) -join ' | '
        throw "$_ Live: [$($live -join ' | ')]. Viewport: [$(Top-Of-Ssh)]. Labels: $labels"
    }
    # The echo peer redraws an empty prompt without a command completion.
    $esc = [char]27
    Send-Bytes $ssh ($esc + '[2K' + $esc + '[1G' + $esc + ']133;A' + [char]7 + 'live> ' + $esc + ']133;B' + [char]7)
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','live>')
    $insert = 'Insert command in view'
    $field = Open-Palette $insert
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($insert)
    Invoke-PaletteResult "$insert    F18"
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','live> status --brief')
    Wait-Focus $ssh
    $afterInsert = (Control @('list-commands','--pane',"$ssh")).commands
    if (($afterInsert | ConvertTo-Json -Compress) -cne ($captures | ConvertTo-Json -Compress) -or
        (Read-ClipboardFixture) -cne 'line 135 failed') {
        throw 'Inserting a command changed the retained command history or clipboard'
    }

    Press-Key 0x75 # F6 opens Find.
    $field = Wait-Until 'Find field' { Find-Element 'Find in scrollback' $edit }
    # Both outputs are at the live edge. Find must use the selected text's
    # OSC 133 output span even with a later command in the same viewport.
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $field.GetCurrentPattern($value).SetValue('line 196')
    try {
        $null = Wait-Until 'single match for older command output' { (Status) -ceq '1 / 1' }
        $null = Wait-PickerEditor 'Find in scrollback' 'inspect the older output'
    } catch {
        throw "$_ Find status [$(Status)]. Viewport [$(Top-Of-Ssh)]. Query [$($field.GetCurrentPattern($value).Current.Value)]"
    }
    Press-Key 0x7c # F13 inspects the command behind this match.
    $selected = 'Selected, older ' + [char]0xb7 + ' exit 0'
    $null = Wait-Until 'history selects older instead of status --brief' { Find-Element $selected $button }
    Invoke-Button (Wait-Until 'return from the linked command' { Find-Element 'Return to pane' $button })
    Wait-Focus $ssh
    $field = Wait-PickerEditor 'Find in scrollback' 'return from command history'
    $null = Wait-Until 'Find retains the query and current result on the original pane' {
        $field.GetCurrentPattern($value).Current.Value -ceq 'line 196' -and (Status) -ceq '1 / 1'
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('rail-witness')
    $current = [int](Wait-Until 'three hits in SSH history' {
        $label = Status
        if ($label -match '^([1-3]) / 3$') { [int]$Matches[1] }
    })
    Assert-Marks $ssh $current
    Assert-Unmarked $localPane $true
    Press-Key 0x7c # None of the rail-witness rows belongs to a retained command.
    $notice = "$current / 3 " + [char]0xb7 + ' No retained command covers this match.'
    $null = Wait-Until 'unlinked text stays in Find with an explanation' {
        (Status) -ceq $notice -and !(Find-Element 'Return to pane' $button) -and
            (Find-Element 'Find in scrollback' $edit).Current.HasKeyboardFocus
    }
    Wait-Focus $ssh
    Press-Key 0x72 # F3 moves the current result.
    $next = $current % 3 + 1
    $null = Wait-Until "next result $next / 3" { (Status) -ceq "$next / 3" }
    Assert-Marks $ssh $next

    # Click a yellow tick by its actual painted position, including at high DPI.
    $picked = if ($next -eq 1) { 3 } else { 1 }
    $tick = (Read-Rail $ssh).Stripes[$picked - 1]
    if ($tick.Kind -cne 'hit') { throw 'Expected a non-current Find tick' }
    $center = [int][math]::Floor(($tick.Top + $tick.Bottom) / 2.0)
    Invoke-RailGesture $ssh "find:$center"
    $null = Wait-Until "clicked Find result $picked / 3" { (Status) -ceq "$picked / 3" }
    Assert-Marks $ssh $picked
    $field = Wait-PickerEditor 'Find in scrollback' 'the rail click keeps Find focused'
    if ($field.GetCurrentPattern($value).Current.Value -cne 'rail-witness') { throw 'Rail click changed the query' }
    Press-Key 13
    $following = $picked % 3 + 1
    $null = Wait-Until 'Enter advances from the clicked Find result' { (Status) -ceq "$following / 3" }
    Assert-Marks $ssh $following

    # The terminal document is available to UI Automation when Find closes.
    Invoke-RailGesture $ssh "find:$center"
    $null = Wait-Until 'return to the same mark' { (Status) -ceq "$picked / 3" }
    Press-Key 27
    $line = @('line 020','line 100','line 175')[$picked - 1]
    $null = Wait-Until "Esc leaves $line visible" {
        $doc = Get-SshDocument
        if (!$doc) { return }
        $range = $doc.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).GetVisibleRanges()[0]
        $range.GetText(-1).Contains("$line has a rail-witness")
    }
    Press-Key 0x75
    $null = Wait-PickerEditor 'Find in scrollback' 'reopen after the rail jump'
    $null = Wait-Until 'all three hits after reopening' { (Status) -match '^[1-3] / 3$' }

    # Keep Find open while the remote application switches its active screen.
    Send-Bytes $ssh ([char]27 + '[?1049h' + [char]27 + '[Halt-screen-ready')
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','alt-screen-ready')
    # Screen content commits before the debounced Find scan. Observe the alternate
    # result so the wait after restoring primary cannot accept its previous count.
    $null = Wait-Until 'Find scanned the alternate screen' { (Status) -ceq 'No matches' }
    Assert-Unmarked $ssh $false
    Send-Bytes $ssh ([char]27 + '[?1049l')
    $restored = [int](Wait-Until 'restored primary search results' {
        if (!(Control @('get-text','--pane',"$ssh")).alternate_screen -and (Status) -match '^([1-3]) / 3$') { [int]$Matches[1] }
    })
    Assert-Marks $ssh $restored
    $null = Assert-Failures $ssh
    Press-Key 27
    $null = Wait-Until 'Find closed' { !(Find-Element 'Find in scrollback' $edit) }
    Assert-Unmarked $ssh $true

    Follow-SshOutput
    Press-Key 0x75
    $field = Wait-PickerEditor 'Find in scrollback' 'look up an old line'
    $field.GetCurrentPattern($value).SetValue('line 100')
    $null = Wait-Until 'single old match' { (Status) -ceq '1 / 1' }
    Press-Key 27
    $origin = Wait-Until 'ordinary Esc leaves the old match in view' {
        $doc = Get-SshDocument
        if (!$doc) { return }
        $text = $doc.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).GetVisibleRanges()[0].GetText(-1)
        if ($text.Contains('line 100 has a rail-witness')) { ($text -split '\r?\n')[0].TrimEnd() }
    }

    Press-Key 0x75
    $field = Wait-PickerEditor 'Find in scrollback' 'search away from that old line'
    $field.GetCurrentPattern($value).SetValue('failed')
    $null = Wait-Until 'the next failure is on line 135' { (Status) -ceq '2 / 2' }
    Press-Key 0x72 # F3 wraps to line 040. Neither match is the original viewport.
    $null = Wait-Until 'wrapped to the first failure' { (Status) -ceq '1 / 2' }
    Close-FindAtOrigin ''
    $null = Wait-Until 'Shift+Esc restores the original row despite new output' { (Top-Of-Ssh) -ceq $origin }

    Follow-SshOutput
    Press-Key 0x75
    $field = Wait-PickerEditor 'Find in scrollback' 'repeat search from the live edge'
    $null = Wait-Until 'restoring the viewport preserves the Find query' {
        $field.GetCurrentPattern($value).Current.Value -ceq 'failed' -and (Status) -ceq '2 / 2'
    }
    Close-FindAtOrigin '-start'
    $null = Wait-Until 'Shift+Esc follows the new live edge rather than the old tail' {
        $doc = Get-SshDocument
        $doc -and $doc.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).Current.VerticalScrollPercent -eq 100 -and
            $doc.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).GetVisibleRanges()[0].GetText(-1).Contains('find-append-start-ready')
    }
    Assert-Unmarked $ssh $true

    foreach ($c in 'mark-search-closed'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','mark-search-closed')
    Press-Key 0x79 # F10 focuses the original PowerShell split.
    Wait-Focus $localPane
    Send-Bytes $localPane ('"same-shell-" + ($PID -eq $markPid) + "-" + $PID' + [char]13)
    try {
        $null = Control @('wait-for-text','--pane',"$localPane",'--timeout','15',"same-shell-True-$localPid")
    } catch {
        $visible = (Control @('get-text','--pane',"$localPane")).text
        throw "$_ PowerShell rows: $($visible -split '\r?\n' | Select-Object -Last 8)"
    }
    $same = (Control @('list')).sessions | Where-Object id -eq $ssh
    if ($same.tab_id -ne $original.tab_id -or $same.connection_generation -ne $original.connection_generation) { throw 'Find replaced the original SSH connection' }
} catch {
    throw "$($_.Exception.Message) at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
