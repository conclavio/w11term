param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard.txt'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$profiles = Join-Path $State 'profiles.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"select_all":"F6","command_palette":"F7","copy_mode":"F9"}}')
$dot = ' ' + [char]0xb7 + ' '
$button = [System.Windows.Automation.ControlType]::Button
$textPattern = [System.Windows.Automation.TextPattern]::Pattern

function Document {
    $e = Find-Element "Terminal$($dot)palette-ssh" ([System.Windows.Automation.ControlType]::Document)
    if ($e) { $e.GetCurrentPattern($textPattern) }
}
function Select-Text([string]$Text) {
    $range = Wait-Until "terminal contains '$Text'" {
        $doc = Document
        if ($doc) { $doc.DocumentRange.FindText($Text, $false, $false) }
    }
    $range.Select()
    $null = Wait-Until "selected '$Text'" {
        $doc = Document
        $doc -and (@($doc.GetSelection() | ForEach-Object { $_.GetText(-1) }) -join '') -ceq $Text
    }
}
function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Wait-Reference {
    $null = Wait-Until 'the selected text is the reference' {
        !(Copy-ModeOpen) -and (Find-Element "Pane text reference set$($dot)Selection$($dot)Pane $remote$($dot)palette-ssh")
    }
}
function Get-Differences {
    $item = Find-Element 'Text differences'
    if ($item) { $item.GetCurrentPattern($textPattern).DocumentRange.GetText(-1) }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','108','--rows','24') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','selected-ready')
    Select-Text 'left-value'
    Run-Palette 'Use selection as pane text reference'
    Wait-Reference
    Select-Text 'right-value'
    Run-Palette 'Compare selection with pane text reference'
    $null = Wait-Until 'the chosen ranges only' {
        $text = Get-Differences
        $text -and $text.Contains('left-value') -and $text.Contains('right-value') -and !$text.Contains('selected-ready')
    }
    if (Find-Element 'Refresh current pane' $button) { throw 'Refresh must not replace a selection with the whole viewport' }
    Click 'Close comparison'
    Run-PaletteAfterDialog 'Clear pane text reference'
    $null = Wait-Until 'reference cleared' { Find-Element 'Pane text reference cleared' }
    Press-Key 0x75 # F6 selects the entire retained screen, including the offscreen rows.
    $null = Wait-Until 'retained text selection' { Copy-ModeOpen }
    Press-Key 0x53 # s saves the selected range locally.
    $textFile = Join-Path $State 'retained.txt'
    $dialog = Wait-OwnedDialog 'Save selection as text'
    Enter-OpenDialogPath $dialog $textFile
    $null = Wait-Until 'confirm selection export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'selection saved and copy mode closed' {
        !(Copy-ModeOpen) -and ((Get-NativeTextLabels) -join ' | ').Contains("Saved selection from pane $remote to ")
    }
    $retained = [IO.File]::ReadAllText($textFile)
    Press-Key 0x75
    $null = Wait-Until 'select the same retained text for comparison' { Copy-ModeOpen }
    Press-Key 0x50 # p
    Wait-Reference
    Press-Key 0x78 # F9 opens keyboard copy mode
    $null = Wait-Until 'keyboard copy mode' { Copy-ModeOpen }
    foreach ($vk in 0x47,0x24,0x56) { Press-Key $vk } # First row, Home, v
    foreach ($i in 1..4) { Press-Key 0x27 }
    Press-Key 0x44 # d compares the first five cells
    $null = Wait-Until 'retained range compared with the first five cells' {
        $text = Get-Differences
        $text -and $text.Contains('first-retained') -and !(Copy-ModeOpen)
    }
    Click ('Save reopenable comparison' + [char]0x2026)
    $archive = Join-Path $State 'retained.w11diff'
    $dialog = Wait-OwnedDialog 'Save reopenable file comparison'
    Enter-OpenDialogPath $dialog $archive
    $null = Wait-Until 'confirm export' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'selection comparison saved' { ((Get-NativeTextLabels) -join ' | ').Contains('Saved comparison to ') }
    $data = [IO.File]::ReadAllText($archive) | ConvertFrom-Json
    if ($retained -cne $data.before.text) { throw 'Saving and pinning the same selection returned different text' }
    if (!$data.before.text.Contains('first-retained') -or !$data.before.text.Contains('retained row 36') -or
        !$data.before.text.Contains('selected-ready') -or $data.before.text.Contains('concealed-field') -or
        $data.after.text -cne 'first') { throw 'Incorrect selected text in archive' }
    Click 'Close comparison'
    Run-PaletteAfterDialog 'Clear pane text reference'
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Comparing a selection wrote to the clipboard' }
    foreach ($c in 'comparison-done'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','comparison-done')
} catch {
    $message = $_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace
    try { $message += [Environment]::NewLine + ((Get-NativeTextLabels) -join ' | ') } catch {}
    throw $message
} finally {
    Close-FixtureApp $app
}
