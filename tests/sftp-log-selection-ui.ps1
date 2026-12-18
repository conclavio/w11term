[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'selection.txt'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$value = [System.Windows.Automation.ValuePattern]::Pattern
$command = 'Open SFTP log' + [char]0x2026
$diagnostic = 'src/trace.rs:11:1'

function Open-SelectedFile([switch]$Preview) {
    $expected = if ($Preview) { '11:1' } else { '11' }
    $pathLabel = if ($Preview) { 'Remote file path' } else { 'Remote log path' }
    $action = if ($Preview) { 'Preview SFTP file' + [char]0x2026 } else { $command }
    Select-NativeTerminalText 'palette-ssh' $diagnostic
    Run-PaletteAfterDialog $action
    Wait-Until 'selected diagnostic prefilled as a reviewable file and line' {
        $path = Find-Element $pathLabel
        $line = Find-Element 'Open at line'
        if ($path -and $line -and (Find-Element 'Line number') -and
            $path.GetCurrentPattern($value).Current.Value -ceq '/shell directory/src/trace.rs' -and
            $line.GetCurrentPattern($value).Current.Value -ceq $expected) { $line }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15',$diagnostic)
    $null = Open-SelectedFile
    Invoke-Button (Find-Element 'Cancel' $button)
    $null = Wait-Until 'cancel without opening a file drawer' {
        !(Find-Element 'Remote log path') -and !(Find-Element 'Close files' $button)
    }
    $null = Open-SelectedFile -Preview
    Invoke-Button (Find-Element 'Cancel' $button)
    $null = Wait-Until 'cancel the preview without opening a file drawer' {
        !(Find-Element 'Remote file path') -and !(Find-Element 'Close files' $button)
    }
    $line = Open-SelectedFile -Preview
    $path = Find-Element 'Remote file path'
    $path.GetCurrentPattern($value).SetValue('/shell directory/src/trace.rs:7:4')
    $null = Wait-Until 'preserve an explicit line and literal path until asked' {
        $path.GetCurrentPattern($value).Current.Value -ceq '/shell directory/src/trace.rs:7:4' -and
            $line.GetCurrentPattern($value).Current.Value -ceq '11:1' -and !(Find-Element 'Use line 7:4' $button)
    }
    $line.GetCurrentPattern($value).SetValue('')
    Invoke-Button (Wait-Until 'offer to split a copied source location' { Find-Element 'Use line 7:4' $button })
    $null = Wait-Until 'review path and line together before opening' {
        $path.GetCurrentPattern($value).Current.Value -ceq '/shell directory/src/trace.rs' -and
            $line.GetCurrentPattern($value).Current.Value -ceq '7:4' -and !(Find-Element 'Use line 7:4' $button)
    }
    $line.GetCurrentPattern($value).SetValue('7:0')
    $null = Wait-Until 'an invalid column explains why the preview is disabled' {
        (Find-Element 'Enter a positive line and column, such as 42:8') -and !(Find-Element 'Preview file' $button).Current.IsEnabled
    }
    $line.GetCurrentPattern($value).SetValue('7:5')
    Invoke-Button (Wait-Until 'preview the selected file at a different line' {
        $preview = Find-Element 'Preview file' $button
        if ($preview -and $preview.Current.IsEnabled -and $line.GetCurrentPattern($value).Current.Value -ceq '7:5') { $preview }
    })
    $null = Wait-Until 'show the selected source in context' {
        (Find-Element ('Source line 7 ' + [char]0xb7 + ' Column 5')) -and
            (Find-Element 'source line 7').Current.AutomationId -eq 'sftp-preview-match-line'
    }
    Invoke-Button (Find-Element 'Copy source location' $button)
    $null = Wait-Until 'the reviewed column is on the isolated clipboard' {
        (Read-ClipboardFixture) -ceq '/shell directory/src/trace.rs:7:5'
    }
    Invoke-Button (Find-Element 'Close preview' $button)
    Invoke-Button (Wait-Until 'close the file drawer after preview' { Find-Element 'Close files' $button })
    $null = Wait-Until 'back to terminal selection' { !(Find-Element 'Close files' $button) }
    $line = Open-SelectedFile
    $line.GetCurrentPattern($value).SetValue('0')
    $null = Wait-Until 'invalid line explains why opening is disabled' {
        (Find-Element 'Enter a positive line number or leave it blank') -and !(Find-Element 'Open log' $button).Current.IsEnabled
    }
    $line.GetCurrentPattern($value).SetValue('')
    (Find-Element 'Remote log path').GetCurrentPattern($value).SetValue('src/trace.rs:3:2')
    Invoke-Button (Wait-Until 'extract the line from a log location with a column' { Find-Element 'Use line 3' $button })
    $null = Wait-Until 'review the extracted log path and line' {
        (Find-Element 'Remote log path').GetCurrentPattern($value).Current.Value -ceq 'src/trace.rs' -and
            $line.GetCurrentPattern($value).Current.Value -ceq '3'
    }
    Invoke-Button (Wait-Until 'open the edited line' {
        $open = Find-Element 'Open log' $button
        if ($open -and $open.Current.IsEnabled) { $open }
    })
    $null = Wait-Until 'selected source opens at the edited line' {
        (Find-Element 'Showing line 3') -and
            (Read-NativeDocumentText (Find-Element 'Log lines')).Contains('source line 3')
    }
    Invoke-Button (Find-Element 'Close log' $button)
    $null = Wait-Until 'return to the same folder' { Find-Element 'trace.rs' $button }
    Invoke-Button (Find-Element 'Close files' $button)
    $null = Wait-Until 'close the drawer before pinning a log' { !(Find-Element 'Close files' $button) }
    $recent = 'Find recent SFTP log' + [char]0x2026
    Run-Palette $recent -Enter
    $null = Wait-PickerEditor 'Search recent SFTP logs' 'log in the first session'
    Invoke-Button (Wait-Until 'pin the recent log to the SSH profile' { Find-Element 'Pin log to profile' $button })
    $null = Wait-Until 'log pin is available' { Find-Element 'Unpin log' $button }
    Press-Key 27
    $null = Wait-Until 'close log picker' { !(Find-Element 'Search recent SFTP logs') }
    $log = [IO.File]::ReadAllText((Join-Path $State 'log-fixture'))
    [IO.File]::WriteAllText($log, ("live heartbeat`n" * 10000) + "rotated log end`n")
    $second = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$second",'--timeout','15',$diagnostic)
    Run-Palette $recent -Enter
    $pinned = Wait-PickerEditor 'Search recent SFTP logs' 'log in a new SSH session'
    $null = Wait-Until 'pinned log without session history' { Find-Element 'Unpin log' $button }
    Assert-SftpPickerCopy $pinned '/shell directory/src/trace.rs'
    Invoke-Button (Wait-Until 'reveal pinned log' { Find-Element 'Show in Files' $button -Visible })
    $null = Wait-Until 'select the pinned log without starting the viewer' {
        (Find-Element 'trace.rs' $button) -and (Find-Element 'Selected entry actions' $button).Current.IsEnabled -and
            !(Find-Element 'Log lines') -and !(Find-Element 'Close log' $button)
    }
    Invoke-Button (Find-Element 'Close files' $button)
    $null = Wait-Until 'close revealed folder' { !(Find-Element 'Close files' $button) }
    Run-Palette $recent -Enter
    $null = Wait-PickerEditor 'Search recent SFTP logs' 'pinned log after reveal'
    Invoke-Button (Wait-Until 'start following the selected pinned log' { Find-Element 'Open and follow log' $button })
    $null = Wait-Until 'the pin opens the live log viewer at the newest page' {
        $doc = Find-Element 'Log lines'
        $doc -and (Read-NativeDocumentText $doc).Contains('rotated log end') -and
            (Find-Element 'Pause follow' $button)
    }
    [IO.File]::AppendAllText($log, "event after following began`n")
    $null = Wait-Until 'the appended event arrives without any second action' {
        (Read-NativeDocumentText (Find-Element 'Log lines')).Contains('event after following began')
    }
    Invoke-Button (Find-Element 'Pause follow' $button)
    $null = Wait-Until 'manual pause still works after following on open' { Find-Element 'Follow log' $button }
    Invoke-Button (Find-Element 'Close log' $button)
    $null = Wait-Until 'back to the refreshed folder' { Find-Element 'trace.rs' $button }
    Invoke-Button (Find-Element 'Close files' $button)
    $null = Wait-Until 'close files after opening the pin' { !(Find-Element 'Close files' $button) }
    Run-Palette $recent -Enter
    $null = Wait-PickerEditor 'Search recent SFTP logs' 'remove a log pin'
    Invoke-Button (Wait-Until 'remove the log pin without opening the log' { Find-Element 'Unpin log' $button })
    $null = Wait-Until 'retain the recent log and remove the profile pin' {
        (Find-Element 'Pin log to profile' $button) -and ![IO.File]::ReadAllText($profiles).Contains('sftp_log_pins')
    }
    Press-Key 27
} finally {
    Close-FixtureApp $app
}
