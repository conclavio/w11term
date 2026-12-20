[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = Join-Path $State 'local'
$filename = 'config ' + [char]0x96ea + '.txt'
$remoteFile = Join-Path (Join-Path $fixture 'shell directory') $filename
$button = [System.Windows.Automation.ControlType]::Button
$text = [System.Windows.Automation.TextPattern]::Pattern

. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$analyze = 'Analyze displayed differences' + [char]0x2026

function Compare-With([string]$Name) {
    Click ('Compare with local file' + [char]0x2026)
    $title = 'Choose a local file to compare'
    $dialog = Wait-Until 'owned comparison file picker' { Find-OwnedDialog $title }
    if ($Name) {
        $path = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR $Name
        $null = Wait-Until 'enter comparison filename' { [FixtureDialog]::SetFilename($dialog, $path, '') }
    }
    $id = if ($Name) { 1 } else { 2 }
    $null = Wait-Until 'dismiss local comparison picker' { [FixtureDialog]::ClickButton($dialog, $id) }
    $null = Wait-Until 'comparison file picker closed' { !(Find-OwnedDialog $title) }
}
function Wait-RemotePreview {
    $null = Wait-Until 'the original remote preview text is visible' {
        $field = Find-Element 'File contents'
        $field -and $field.GetCurrentPattern($text).DocumentRange.GetText(-1).Contains('from server')
    }
}
function Wait-Differences {
    $field = Wait-Until 'selectable differences for the selected local file' {
        # The picker can close while the old linux.txt differences are still
        # on screen. Wait for the new file label before reading the result.
        if (!(Find-Element 'Local file  different [local].txt')) { return }
        $item = Find-Element 'Text differences'
        if ($item -and $item.Current.AutomationId -eq 'sftp-text-differences') { $item }
    }
    $range = $field.GetCurrentPattern($text)
    $lines = $range.DocumentRange.GetText(-1)
    $dot = [char]0xb7
    $removed = [char]0x2212
    foreach ($required in @(
        "$removed Remote line 1 $dot [UTF-8 BOM] header [CRLF]",
        "$removed Remote line 2 $dot from server [CRLF]",
        "+ Local line 2 $dot from local [LF]"
    )) {
        if (!$lines.Contains($required)) { throw "Missing comparison line '$required'. Displayed: $lines" }
    }
    $range.DocumentRange.Select()
    $null = Wait-Until 'the change list can be selected' {
        $selected = @($range.GetSelection())
        $selected.Count -eq 1 -and $selected[0].GetText(-1).Contains('from local')
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Click $filename
    Invoke-SftpEntryAction ('Preview text' + [char]0x2026)
    Wait-RemotePreview
    [IO.File]::WriteAllText($remoteFile, 'external change after preview', [Text.UTF8Encoding]::new($false))

    Compare-With 'same.txt'
    $null = Wait-Until 'original snapshot matches locally' { Find-Element 'The local file matches the remote preview.' }
    if (Find-Element 'Ignore line endings') { throw 'Identical snapshots need no line ending switch' }
    $lf = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR 'linux.txt'
    [IO.File]::WriteAllText($lf, "header`nfrom server`nfooter", [Text.UTF8Encoding]::new($true))
    Compare-With 'linux.txt'
    (Wait-CheckBox 'Ignore line endings' Off).Toggle()
    $match = 'The captured text matches when line endings are ignored.'
    $null = Wait-Until 'the remote BOM is preserved and only separators differ' {
        (Find-Element $match) -and !(Find-Element 'Text differences')
    }
    $normalized = Join-Path $State 'same text.txt'
    Click ('Save full differences' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save file comparison as text'
    Enter-OpenDialogPath $dialog $normalized
    $null = Wait-Until 'save the normalized preview report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the file report agrees with the viewer' {
        if (![IO.File]::Exists($normalized)) { return }
        $saved = [IO.File]::ReadAllText($normalized)
        $saved.Contains($match) -and $saved.Contains('Line endings ignored') -and !$saved.Contains('from server')
    }
    (Wait-CheckBox 'Ignore line endings' On).Toggle()
    $null = Wait-Until 'exact mode restores the original differences' { Find-Element 'Text differences' }
    Compare-With 'different [local].txt'
    Wait-Differences
    $changed = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR 'different [local].txt'
    $changedBytes = [IO.File]::ReadAllBytes($changed)
    $exported = Join-Path $State 'local differences.txt'
    [IO.File]::WriteAllText($changed, 'newer Windows contents')
    try {
        Click ('Save full differences' + [char]0x2026)
        $dialog = Wait-OwnedDialog 'Save file comparison as text'
        Enter-OpenDialogPath $dialog $exported
        $null = Wait-Until 'confirm the preview export' { [FixtureDialog]::ClickButton($dialog, 1) }
        $null = Wait-Until 'the preview comparison is saved' {
            (Get-NativeTextLabels) -like 'Saved comparison to *'
        }
    } finally {
        [IO.File]::WriteAllBytes($changed, $changedBytes)
    }
    $report = [IO.File]::ReadAllText($exported)
    if (!$report.Contains("Remote preview  /shell directory/$filename") -or
        !$report.Contains('Local file  different [local].txt') -or
        !$report.Contains('[UTF-8 BOM] header [CRLF]') -or !$report.Contains('from local [LF]') -or
        $report.Contains('newer Windows contents') -or $report.Contains('external change after preview')) {
        throw 'Local comparison export substituted a later file or omitted a captured source'
    }
    if (Find-Element 'Edit' $button) { throw 'The comparison exposed an Edit action' }
    Compare-With ''
    Wait-Differences
    Compare-With 'binary.txt'
    $null = Wait-Until 'binary comparison reported inside the preview' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $condition = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-text-comparison-status')
        $notice = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        $notice -and $notice.Current.Name.Contains('NUL bytes')
    }
    Click 'Return to preview'
    Wait-RemotePreview
    Compare-With 'different [local].txt'
    Wait-Differences
    Set-Field 'Filter changed lines' 'missing'
    $null = Wait-Until 'no hidden changes can be analyzed from an empty filter result' {
        (Find-Element 'No matching changed lines') -and !(Find-Element $analyze $button)
    }
    Set-Field 'Filter changed lines' 'FROM LOCAL'
    $null = Wait-Until 'a single local line is visible for review' {
        $field = Find-Element 'Text differences'
        if (!$field) { return }
        $shown = $field.GetCurrentPattern($text).DocumentRange.GetText(-1)
        $shown.Contains('from local') -and !$shown.Contains('from server') -and (Find-Element $analyze $button)
    }
    [IO.File]::WriteAllText($changed, 'changed after filtering')
    try {
        Click $analyze
        $copy = Read-AnalysisField 'Diagnostic text preview'
        if (!$copy.Contains('filtered') -or !$copy.Contains("+ Local line 2 $([char]0xb7) from local [LF]") -or
            $copy -cmatch 'FROM LOCAL|from server|header|footer|changed after|external change|config|different|shell directory|palette-ssh') {
            throw "Unexpected filtered comparison '$copy'"
        }
        Set-Field 'Diagnostic text preview' 'reviewed local change'
        Click 'Use as evidence'
        $draft = Read-AnalysisField 'OpenRouter request preview'
        if (!$draft.EndsWith('reviewed local change') -or $draft.Contains('from local') -or
            (Find-Element 'Send reviewed request' $button)) {
            throw "Only the edited comparison belongs in the draft, got '$draft'"
        }
        Click 'Go back in active view'
        Wait-Focus $pane.id
        $null = Wait-Until 'the filtered diff returns even though the local file changed' {
            $field = Find-Element 'Text differences'
            if (!$field) { return }
            $shown = $field.GetCurrentPattern($text).DocumentRange.GetText(-1)
            $shown.Contains('from local') -and $shown -notmatch 'from server|changed after' -and
                (Read-AnalysisField 'Filter changed lines') -ceq 'FROM LOCAL'
        }
        Click 'Return to preview'
        Wait-RemotePreview
    } finally {
        [IO.File]::WriteAllBytes($changed, $changedBytes)
    }
    $current = (Control @('list')).sessions[0]
    if ($current.id -ne $pane.id -or $current.connection_generation -ne $pane.connection_generation) {
        throw 'Comparison changed the SSH session'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
