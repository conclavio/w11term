[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-path.txt'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$value = [System.Windows.Automation.ValuePattern]::Pattern
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-file'))

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $b = Find-Element $Name $button
        if ($b -and $b.Current.IsEnabled) { $b }
    })
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    Run-Palette ('Preview SFTP file' + [char]0x2026) -Enter
    $path = Wait-Until 'remote file path' { Find-Element 'Remote file path' }
    $path.GetCurrentPattern($value).SetValue('src/test file.txt')
    Click 'Preview file'
    $query = Wait-Until 'find within the first preview' { Find-Element 'Find in preview' }
    $query.GetCurrentPattern($value).SetValue('old third')
    $null = Wait-Until 'select line three' { Find-Element 'Match on line 3' }
    Click 'Set as comparison reference'
    $null = Wait-Until 'back to the file listing with a pane reference' {
        (Find-Element 'test file.txt' $button) -and (Find-Element 'Clear comparison reference' $button)
    }
    Click 'Close files'
    $null = Wait-Until 'no drawer' { !(Find-Element 'Close files' $button) }

    [IO.File]::WriteAllText($fixture, "first`nsecond`nnew third`n")
    Run-Palette ('Find recent SFTP file' + [char]0x2026) -Enter
    $recent = Wait-PickerEditor 'Search recent SFTP files' 'recent file previews'
    $recent.GetCurrentPattern($value).SetValue('missing')
    $null = Wait-Until 'filter excludes the file' { Find-Element 'No matching recent SFTP files' }
    $recent.GetCurrentPattern($value).SetValue('^/shell tstfl')
    $null = Wait-Until 'file under its full path' { Find-Element '/shell directory/src/test file.txt' $button }
    Assert-SftpPickerCopy $recent '/shell directory/src/test file.txt'
    Press-Key 115 # F4
    $null = Wait-Until 'select the file without reading a preview' {
        (Find-Element 'test file.txt' $button) -and (Find-Element 'Selected entry actions' $button).Current.IsEnabled -and
            !(Find-Element 'Close preview' $button)
    }
    Click 'Close files'
    $null = Wait-Until 'close revealed file listing' { !(Find-Element 'Close files' $button) }
    Run-Palette ('Find recent SFTP file' + [char]0x2026) -Enter
    $null = Wait-PickerEditor 'Search recent SFTP files' 'return to preview after reveal'
    Press-Key 13
    $null = Wait-Until 'fresh remote bytes and the previous line, without replaying the query' {
        (Find-Element 'Source line 3') -and
            (Find-Element 'new third').Current.AutomationId -eq 'sftp-preview-match-line' -and
            (Find-Element 'Find in preview').GetCurrentPattern($value).Current.Value -ceq ''
    }
    $null = Wait-Until 'group pane reference actions in one row' {
        $set = Find-Element 'Set as comparison reference' $button -Visible
        $compare = Find-Element 'Compare with reference' $button -Visible
        $clear = Find-Element 'Clear pane reference' $button -Visible
        if (!$set -or !$compare -or !$clear) { return }
        $left = $set.Current.BoundingRectangle
        $middle = $compare.Current.BoundingRectangle
        $right = $clear.Current.BoundingRectangle
        $left.Right -le $middle.Left -and $middle.Right -le $right.Left -and
            [Math]::Abs($left.Top - $right.Top) -le 2 -and [Math]::Abs($middle.Top - $left.Top) -le 2
    }
    Click 'Clear pane reference'
    $null = Wait-Until 'clear pane reference without dropping the preview' {
        !(Find-Element 'Compare with reference' $button) -and
            !(Find-Element 'Clear pane reference' $button) -and (Find-Element 'Source line 3')
    }
    (Find-Element 'Find in preview').GetCurrentPattern($value).SetValue(':3:2')
    $location = 'Source line 3 ' + [char]0xb7 + ' Column 2'
    $null = Wait-Until 'choose a column before pinning' { Find-Element $location }
    Click 'Close preview'
    $null = Wait-Until 'retain the file in its folder' { Find-Element 'test file.txt' $button }
    Click 'Close files'
    $null = Wait-Until 'back to the first terminal' { !(Find-Element 'Close files' $button) }
    Run-Palette ('Find recent SFTP file' + [char]0x2026) -Enter
    $recent = Wait-PickerEditor 'Search recent SFTP files' 'pin file'
    $recent.GetCurrentPattern($value).SetValue('tstfl')
    Click 'Pin file to profile'
    $null = Wait-Until 'pin retains the filter, marks the saved line and keeps focus' {
        (Find-Element 'Unpin file' $button) -and $recent.Current.HasKeyboardFocus -and
            $recent.GetCurrentPattern($value).Current.Value -ceq 'tstfl'
    }
    $catalog = [IO.File]::ReadAllText($profiles)
    if ($catalog.Contains('old third') -or $catalog.Contains('new third') -or $catalog.Contains('tstfl')) {
        throw 'The file pin saved preview text or a query.'
    }
    Press-Key 27
    $null = Wait-Until 'back to the shell' { !(Find-Element 'Search recent SFTP files') }
    [IO.File]::WriteAllText($fixture, "one`ntwo`nchanged again`n")
    $second = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$second",'--timeout','15','src/trace.rs')
    Run-Palette ('Find recent SFTP file' + [char]0x2026) -Enter
    $pinned = Wait-PickerEditor 'Search recent SFTP files' 'new pane with no history'
    $null = Wait-Until 'the same SSH profile offers its pin' { Find-Element 'Unpin file' $button }
    if (Find-Element 'Resume last position' $button) { throw 'Leaked a position from the first connection' }
    Assert-SftpPickerCopy $pinned '/shell directory/src/test file.txt'
    Press-Key 13
    $null = Wait-Until 'open new bytes on the second connection at the saved line and column' {
        (Find-Element $location) -and
            (Find-Element 'changed again').Current.AutomationId -eq 'sftp-preview-match-line'
    }
    Click 'Copy source location'
    $null = Wait-Until 'copy the position stored by the first connection' {
        (Read-ClipboardFixture) -ceq '/shell directory/src/test file.txt:3:2'
    }
    $null = Wait-Until 'pin and copy actions are visible alongside the position' {
        $copy = Find-Element 'Copy source location' $button -Visible
        $pin = Find-Element 'Pin source location' $button -Visible
        $copy -and $pin -and $copy.Current.BoundingRectangle.Right -le $pin.Current.BoundingRectangle.Left
    }
    $before = [IO.File]::ReadAllText($profiles)
    Click 'Pin source location'
    $null = Wait-Until 'pinning the existing position is harmless' { Find-Element 'Pinned 3:2 to profile' }
    $query = (Find-Element 'Find in preview').GetCurrentPattern($value)
    $query.SetValue(':3:4')
    $null = Wait-Until 'new column on the same line' { Find-Element ('Source line 3 ' + [char]0xb7 + ' Column 4') }
    Click 'Pin source location'
    $null = Wait-Until 'review the move without changing the pin' { Find-Element 'Replace pinned location' $button }
    $query.SetValue(':2:1')
    $null = Wait-Until 'a new selection dismisses the old offer' {
        (Find-Element ('Source line 2 ' + [char]0xb7 + ' Column 1')) -and !(Find-Element 'Replace pinned location' $button)
    }
    if ([IO.File]::ReadAllText($profiles) -cne $before) { throw 'Reviewing a pin changed the catalog' }
    Click 'Pin source location'
    Click 'Replace pinned location'
    $null = Wait-Until 'save the replacement directly from preview' { Find-Element 'Pinned 2:1 to profile' }
    $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'.sftp_file_pins[0].files.'/shell directory/src/test file.txt'
    if ($saved.line -ne 2 -or $saved.column -ne 1) { throw 'Incorrect pinned coordinates after replacement' }
    $query.SetValue(':2:3')
    $null = Wait-Until 'continue reading at a different column' {
        Find-Element ('Source line 2 ' + [char]0xb7 + ' Column 3')
    }
    Click 'Close preview'
    $null = Wait-Until 'return to second listing' { Find-Element 'test file.txt' $button }
    Click 'Close files'
    $null = Wait-Until 'return to second terminal' { !(Find-Element 'Close files' $button) }
    [IO.File]::WriteAllText($fixture, "one`ntwo refreshed`nthree`n")
    foreach ($resume in @($true, $false)) {
        Run-Palette ('Find recent SFTP file' + [char]0x2026) -Enter
        $null = Wait-PickerEditor 'Search recent SFTP files' 'choose the pin or the last read position'
        if ($resume) {
            Click 'Resume last position'
            $column = 3
        } else {
            Press-Key 13
            $column = 1
        }
        $null = Wait-Until "read fresh bytes at column $column" {
            (Find-Element ('Source line 2 ' + [char]0xb7 + " Column $column")) -and
                (Find-Element 'two refreshed').Current.AutomationId -eq 'sftp-preview-match-line'
        }
        Click 'Close preview'
        $null = Wait-Until 'back to the containing directory' { Find-Element 'test file.txt' $button }
        Click 'Close files'
        $null = Wait-Until 'back to the terminal from source' { !(Find-Element 'Close files' $button) }
    }
    Run-Palette ('Find recent SFTP file' + [char]0x2026) -Enter
    $null = Wait-PickerEditor 'Search recent SFTP files' 'unpin file'
    if (Find-Element 'Resume last position' $button) { throw 'Duplicate jump to the same position' }
    Click 'Unpin file'
    $null = Wait-Until 'unpin keeps the same recent file without reopening it' {
        (Find-Element 'Pin file to profile' $button) -and
            (Find-Element '/shell directory/src/test file.txt' $button) -and
            ![IO.File]::ReadAllText($profiles).Contains('sftp_file_pins')
    }
    Press-Key 27
} finally {
    Close-FixtureApp $app
}
