param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$preview = 'OpenRouter request preview'
$limit = 'Input limit for this analysis'
$review = 'Review OpenRouter request'
$send = 'Send reviewed request'
$launch = @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','120','--rows','30')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Focus $pane
    Wait-Text $pane 'comparison-ready'
    Run-Palette 'Command history' -Enter
    Set-Field 'Search command history' 'baseline'
    $null = Wait-Until 'baseline selected' { Find-Element ('Selected, baseline --private ' + [char]0xb7 + ' exit 0') $button }
    Click 'Use output as reference'
    Set-Field 'Search command history' 'retry'
    $null = Wait-Until 'retry selected' { Find-Element ('Selected, retry --private ' + [char]0xb7 + ' exit 17') $button }
    Click 'Compare with reference'
    $null = Wait-Until 'exact mode shows the differently timed shared row' {
        ((Get-NativeTextLabels) -join ' ').Contains('2026-12-14T00:02:17Z shared data')
    }
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-CheckBox 'Ignore timestamps' On
    $null = Wait-Until 'only the genuinely changed lines remain in view' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('before-1 ') -and $labels.Contains('after-1 ') -and !$labels.Contains('shared data')
    }
    $timing = Wait-Until 'one elapsed line for the reference and retry' {
        $labels = @((Get-NativeTextLabels) -clike "Elapsed $([char]0xb7) * $([char]0x2192) *")
        if ($labels.Count -eq 1) { $labels[0] }
    }
    Click ('Review command differences with OpenRouter' + [char]0x2026)
    $original = Wait-Until 'timing and both final changes fit in the default review' {
        $text = Read-AnalysisField $preview
        if ($text.Contains($timing) -and $text.Contains('before-end') -and $text.Contains('after-end') -and
            $text -notmatch 'shared data|--private') { $text }
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'What changed?'
    $null = Select-NativeComboItem $limit '16 KiB' -Close
    $null = Wait-Until 'shorter review keeps timing and marks omissions on both sides' {
        $text = Read-AnalysisField $preview
        $text.Contains($timing) -and $text.Contains('Further Reference changes omitted') -and
            $text.Contains('Further Selected changes omitted') -and
            $text.Contains('before-1 ') -and $text.Contains('after-1 ') -and $text -notmatch 'before-end|after-end' -and
            [Text.Encoding]::UTF8.GetByteCount(($text -replace '\r\n?', [char]10)) -le 16KB
    }
    Click $review
    $null = Wait-Until 'shorter comparison approved for review' { Find-Element $send $button }
    $null = Select-NativeComboItem $limit '64 KiB' -Close
    $null = Wait-Until 'both original changes restored and prior approval retired' {
        !(Find-Element $send $button) -and (Read-AnalysisField $preview) -ceq $original
    }
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'after-end'
    Click 'Replace all'
    $null = Wait-Until 'the selected last row is masked' { (Read-AnalysisField $preview).Contains('[redacted]') }
    Click 'Done redacting'
    $masked = Read-AnalysisField $preview
    $null = Select-NativeComboItem $limit '512 KiB' -Close
    $null = Wait-Until 'changed limit preserves the edited preview' {
        ((Get-NativeTextLabels) -contains 'Kept your comparison edits and redactions.') -and
            $masked.Contains($timing) -and (Read-AnalysisField $preview) -ceq $masked
    }
    Click $review
    $null = Wait-Until 'only the edited comparison is ready' { Find-Element $send $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-command-timing'), $timing)
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click $send
    $null = Wait-Until 'reply contains citations' { Find-Element 'Cited evidence' }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'restored rows can be inspected and the common row stays private' {
        (Find-Element 'Inspect reference line 102' $button) -and
            (Find-Element 'Inspect selected line 102' $button) -and !(Find-Element 'Inspect selected line 1' $button)
    }
} finally { Close-FixtureApp $app }
