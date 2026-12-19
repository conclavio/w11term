param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$open = 'Open diagnostic text' + [char]0x2026
$preview = 'Diagnostic text preview'
$draft = 'OpenRouter request preview'

function Open-DiagnosticText([string]$Path) {
    Click $open
    $dialog = Wait-Until 'owned text file chooser' { Find-OwnedDialog 'Open diagnostic text' }
    $null = Wait-Until 'select text file' { [FixtureDialog]::SetCommonDialogFilename($dialog, $Path) }
    $null = Wait-Until 'open the file' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'editable local copy without remote controls' {
        (Find-Element $preview $edit) -and !(Find-Element 'Include the command') -and
            !(Find-Element 'Keep and browse' $button) -and !(Find-Element 'Refresh command output' $button)
    }
}

$file = Join-Path $State 'private-host.log'
$raw = "private-first`r`nwarning secret`r`nprivate-tail"
[IO.File]::WriteAllText($file, $raw, [Text.Encoding]::UTF8)
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Draft a Bash command with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey 'OpenRouter API key' 'fixture-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/router'
    Open-DiagnosticText $file
    Set-Field $preview "private-first`rwarning reviewed`rprivate-tail"
    Click 'Find in diagnostic text'
    Set-Field 'Search diagnostic text' 'warning'
    $null = Select-NativeComboItem 'Diagnostic text excerpt' 'Line only' -Close
    $null = Wait-Until 'the match includes only the selected edited line' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('2: warning reviewed') -and !$labels.Contains('private-first') -and
            !$labels.Contains('private-tail') -and !$labels.Contains('warning secret')
    }
    Click 'Use as evidence'
    $primary = Wait-Until 'only the reviewed lines reached the draft' {
        $text = Read-AnalysisField $draft
        if ($text.StartsWith('Local diagnostic text') -and $text.Contains('2: warning reviewed') -and
            (Find-Element 'Review OpenRouter request' $button) -and !(Find-Element 'Send reviewed request' $button)) { $text }
    }
    if ($primary -match 'secret|private-|Open Terminal' -or $primary.Contains($State)) {
        throw 'Unselected text or metadata reached the draft'
    }
    if ([IO.File]::ReadAllText($file) -cne $raw) { throw 'The source changed' }
    $next = Join-Path $State 'private-next.txt'
    [IO.File]::WriteAllText($next, "second reading")
    Open-DiagnosticText $next
    # Both the title bar and preview expose Close. Invoke only the control
    # next to Find on the preview toolbar.
    $closePreview = Wait-Until 'the diagnostic preview Close button' {
        $find = Find-Element 'Find in diagnostic text' $button
        if (!$find) { return }
        $bounds = $find.Current.BoundingRectangle
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $byName = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::NameProperty, 'Close')
        foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $byName)) {
            $rect = $item.Current.BoundingRectangle
            if ($item.Current.ControlType -eq $button -and $rect.Top -lt $bounds.Bottom -and
                $rect.Bottom -gt $bounds.Top -and $rect.Left -ge $bounds.Right) { return $item }
        }
    }
    Invoke-Button $closePreview
    $null = Wait-Until 'closing returns to the original draft' { (Read-AnalysisField $draft) -ceq $primary }
    Open-DiagnosticText $next
    [IO.File]::WriteAllText($next, 'changed on disk')
    Click 'Use as evidence'
    $null = Wait-Until 'a second file is attached from the snapshot without replacing the first' {
        $text = Read-AnalysisField $draft
        $text.EndsWith('second reading') -and !$text.Contains('private-next') -and
            (Find-Element 'Remove diagnostic text' $button) -and !(Find-Element $open $button).Current.IsEnabled
    }
    Click 'Remove diagnostic text'
    $null = Wait-Until 'removing the attachment restores the first question' {
        (Read-AnalysisField $draft) -ceq $primary -and (Find-Element $open $button).Current.IsEnabled -and
            !(Find-Element 'Send reviewed request' $button)
    }
} finally {
    Close-FixtureApp $app
}
