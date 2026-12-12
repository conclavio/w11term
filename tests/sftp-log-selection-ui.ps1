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
    $pathLabel = if ($Preview) { 'Remote file path' } else { 'Remote log path' }
    $action = if ($Preview) { 'Preview SFTP file' + [char]0x2026 } else { $command }
    Select-NativeTerminalText 'palette-ssh' $diagnostic
    Run-PaletteAfterDialog $action
    Wait-Until 'selected diagnostic prefilled as a reviewable file and line' {
        $path = Find-Element $pathLabel
        $line = Find-Element 'Open at line'
        if ($path -and $line -and (Find-Element 'Line number') -and
            $path.GetCurrentPattern($value).Current.Value -ceq '/shell directory/src/trace.rs' -and
            $line.GetCurrentPattern($value).Current.Value -ceq '11') { $line }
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
    $line.GetCurrentPattern($value).SetValue('7')
    Invoke-Button (Wait-Until 'preview the selected file at a different line' {
        $preview = Find-Element 'Preview file' $button
        if ($preview -and $preview.Current.IsEnabled -and $line.GetCurrentPattern($value).Current.Value -ceq '7') { $preview }
    })
    $null = Wait-Until 'show the selected source in context' {
        (Find-Element 'Source line 7') -and
            (Find-Element 'source line 7').Current.AutomationId -eq 'sftp-preview-match-line'
    }
    Invoke-Button (Find-Element 'Close preview' $button)
    Invoke-Button (Wait-Until 'close the file drawer after preview' { Find-Element 'Close files' $button })
    $null = Wait-Until 'back to terminal selection' { !(Find-Element 'Close files' $button) }
    $line = Open-SelectedFile
    $line.GetCurrentPattern($value).SetValue('0')
    $null = Wait-Until 'invalid line explains why opening is disabled' {
        (Find-Element 'Enter a positive line number or leave it blank') -and !(Find-Element 'Open log' $button).Current.IsEnabled
    }
    $line.GetCurrentPattern($value).SetValue('3')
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
} finally {
    Close-FixtureApp $app
}
