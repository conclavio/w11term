[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = Join-Path $State 'picker'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$text = [System.Windows.Automation.ControlType]::Text
$dot = [char]0xb7
$name = 'Windows reference ' + [char]0x96ea
$source = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR $name
$pickerTitle = 'Choose a Windows folder for comparison'
$choose = 'Set Windows folder as reference' + [char]0x2026
$compare = 'Compare folder with reference' + [char]0x2026

function Read-TextById([string]$Id) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $byId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
    $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byId)
    if ($item) { $item.Current.Name }
}

function Normalize-FixturePath([string]$Path) {
    if ($Path.StartsWith('\\?\UNC\', [StringComparison]::OrdinalIgnoreCase)) {
        return '\\' + $Path.Substring(8).TrimEnd('\')
    }
    if ($Path.StartsWith('\\?\')) { $Path = $Path.Substring(4) }
    return $Path.TrimEnd('\')
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Invoke-SftpFolderAction $choose -Comparison
    $dialog = Wait-Until 'owned Windows folder picker' { Find-OwnedDialog $pickerTitle }
    Select-DialogItem $dialog $name
    $null = Wait-Until 'accept the selected Windows folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    $captured = Wait-Until 'capture excludes the target of the Windows junction' {
        if (Find-Element "Captured folder reference $dot 5 entries") {
            Read-TextById 'sftp-reference-folder'
        }
    }
    # Windows can seed the test with an 8.3 temporary path and return the full path from its picker.
    $canonical = [IO.File]::ReadAllText((Join-Path $State 'canonical-picker-directory'))
    $expected = @((Normalize-FixturePath $source), (Normalize-FixturePath $canonical))
    if ($expected -inotcontains (Normalize-FixturePath $captured)) {
        throw "Picker captured '$captured'. Expected '$source' or '$canonical'"
    }
    Click 'Close folder reference'
    $label = "Windows folder reference  $captured"
    $null = Wait-Until 'the drawer shows the captured Windows reference' { Find-Element $label $text }
    Invoke-SftpFolderAction $choose -Comparison
    $dialog = Wait-Until 'folder picker reopened' { Find-OwnedDialog $pickerTitle }
    $null = Wait-Until 'cancel the second picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'picker cancellation keeps the current reference' {
        (Find-Element $label $text) -and !(Find-OwnedDialog $pickerTitle)
    }

    [IO.File]::WriteAllText((Join-Path $source 'nested/config.txt'), 'local edit', [Text.UTF8Encoding]::new($false))
    Invoke-SftpFolderAction $compare -Comparison
    $null = Wait-Until 'the comparison matches exact path case and reports the link as uncertain' {
        (Find-Element "Windows reference folder  $captured" $text) -and
            (Find-Element '/shell directory' $text) -and
            (Find-Element 'Only in reference  2' $text) -and
            (Find-Element 'Only in current folder  2' $text) -and
            (Find-Element 'File metadata changed  1' $text) -and
            (Find-Element 'Needs inspection  1' $text) -and
            (Find-Element 'Matching entries  1' $text)
    }
    $null = Wait-Until 'the comparison shows the pinned Windows size with the remote size' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $condition = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $text)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition) | Where-Object {
            $label = $_.Current.Name
            $label.StartsWith("File metadata changed $dot nested/config.txt") -and
                $label.Contains('Reference  File  3 bytes') -and $label.Contains('Current  File  8 bytes')
        }
    }
    Click 'Compare contents of nested/config.txt'
    Click 'Compare text'
    $null = Wait-Until 'the explicit text comparison reads the current Windows file and the SSH file' {
        $item = Find-Element 'Text differences'
        if ($item) {
            $contents = $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $contents.Contains('local edit') -and $contents.Contains('current!')
        }
    }
    Set-Field 'Filter changed lines' 'current!'
    $null = Wait-Until 'only one side still displayed' {
        $item = Find-Element 'Text differences'
        if ($item) {
            $diff = $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $diff.Contains('current!') -and !$diff.Contains('local edit')
        }
    }
    # If review reopens either file, the local input is now binary and the SSH trace will show a second OPEN.
    [IO.File]::WriteAllBytes((Join-Path $source 'nested/config.txt'), [byte[]]@(65, 0, 66))
    Click ('Analyze' + [char]0x2026)
    $copy = Read-AnalysisField 'Diagnostic text preview'
    if (!$copy.Contains('current!') -or !$copy.Contains('Added line 1') -or
        $copy -match 'local edit|config.txt|Windows reference|shell directory|127\.0\.0\.1') {
        throw "Review included something outside the filtered comparison: $copy"
    }
    Set-Field 'Diagnostic text preview' 'edited change'
    Click 'Use as evidence'
    $draft = Read-AnalysisField 'OpenRouter request preview'
    if (!$draft.EndsWith('edited change') -or $draft.Contains('current!') -or (Find-Element 'Send reviewed request' $button)) {
        throw "Unexpected folder review draft: $draft"
    }
    $null = Control @('focus-pane','--pane',"$($pane.id)")
    Wait-Focus $pane.id
    $null = Wait-Until 'the original comparison retains its filter' {
        $filter = Find-Element 'Filter changed lines' $edit
        $filter -and $filter.GetCurrentPattern($value).Current.Value -ceq 'current!'
    }
    Click 'Back to comparison'
    $null = Wait-Until 'return to the captured Windows folder comparison' {
        Find-Element "Windows reference folder  $captured" $text
    }
    Click 'Compare contents of nested/config.txt'
    Click 'Compare text'
    $null = Wait-Until 'a binary Windows reference gives a text error before reading the SSH file' {
        (Get-NativeTextLabels) -like 'Could not compare file text.*NUL bytes*'
    }
    Click 'Back to comparison'
    $analyze = 'Analyze page' + [char]0x2026
    $attach = 'Add to first question' + [char]0x2026
    Click $analyze
    $null = Wait-Until 'review or attach the page' { Find-Element $attach $button }
    Set-Field 'Filter relative paths' 'no such file'
    $null = Wait-Until 'no destinations remain for an empty page' {
        (Find-Element 'No differences match these filters.') -and
            !(Find-Element $analyze $button) -and !(Find-Element $attach $button)
    }
    Set-Field 'Filter relative paths' 'CONFIG'
    $null = Wait-Until 'one matching file' { Find-Element '1 difference' }
    Click $analyze
    Click $attach
    $copy = Read-AnalysisField 'Diagnostic text preview'
    if (!$copy.Contains('nested/config.txt') -or !$copy.Contains('3 bytes') -or !$copy.Contains('8 bytes') -or
        $copy -cmatch 'CONFIG|local-only|remote-only|Windows reference|shell directory|127\.0\.0\.1|current!|local edit') {
        throw "Unexpected folder page: $copy"
    }
    Click 'Use as evidence'
    $null = Wait-Until 'the filtered page is the editable attachment' {
        $attached = Read-AnalysisField 'OpenRouter request preview'
        (Find-Element 'Remove diagnostic text' $button) -and $attached.Contains('nested/config.txt') -and
            !$attached.Contains('edited change') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Edit terminal text'
    $null = Wait-Until 'the original evidence remains in the same unsent question' {
        ((Read-AnalysisField 'OpenRouter request preview') -ceq $draft) -and
            (Find-Element 'Remove diagnostic text' $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    $null = Control @('focus-pane','--pane',"$($pane.id)")
    Wait-Focus $pane.id
    $null = Wait-Until 'the live folder page retains its filter' {
        (Find-Element '1 difference') -and (Find-Element 'Compare contents of nested/config.txt' $button)
    }
    Click 'Close folder comparison'
    $null = Wait-Until 'the comparison dialog closed' { !(Find-Element 'Close folder comparison' $button) }
    $active = (Control @('list')).sessions[0]
    if ($active.id -ne $pane.id -or $active.connection_generation -ne $pane.connection_generation) {
        throw 'The Windows folder comparison changed the SSH connection'
    }
} catch {
    $failure = $_
    $details = try {
        if ($window -and !$app.HasExited) {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $condition = [System.Windows.Automation.PropertyCondition]::new(
                [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $text)
            ($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition) |
                ForEach-Object { $_.Current.Name } | Select-Object -Last 32) -join ' | '
        }
    } catch {}
    throw "$($failure.Exception.Message)$([char]10)$($failure.ScriptStackTrace)$([char]10)Window text: $details"
} finally {
    Close-FixtureApp $app
}
