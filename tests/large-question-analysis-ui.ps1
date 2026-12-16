param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$limit = 'Input limit for this analysis'
$large = [IO.File]::ReadAllText((Join-Path $State 'question.txt'))
$dot = ' ' + [char]0xb7 + ' '
$inputBytes = [Text.Encoding]::UTF8.GetByteCount('short sample')
$questionBytes = [Text.Encoding]::UTF8.GetByteCount($large)
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--demo','--cols','130','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Explain visible pane with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    $null = Select-NativeComboItem $limit '512 KiB' -Close
    Set-Field 'OpenRouter request preview' 'short sample'
    Set-Field 'Question or context (optional)' $large
    Click 'Review OpenRouter request'
    $review = Wait-Until 'the approval counts the large question separately from the short sample' {
        $labels = Get-NativeTextLabels
        if ($labels -ccontains "$inputBytes original input$dot$questionBytes questions and attachments$($dot)0 previous replies") {
            # WinUI can expose the same TextBlock twice during layout. Pass
            # one exact label to Rust and wait out any conflicting readings.
            $counts = @($labels -clike '* bytes of message text * context * instructions')
            if ($counts.Length -gt 0) {
                foreach ($count in $counts) {
                    if ($count -cne $counts[0]) { return }
                }
                return $counts[0]
            }
        }
    }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), $review)
    Click 'Send reviewed request'
    $null = Wait-Until 'the entire question reached the fixture' { Find-Element 'Large question received' }
    $null = Select-NativeComboItem $limit '256 KiB' -Close
    Set-Field 'Ask a follow-up' 'Compare with this'
    Click 'Reuse a question'
    Set-Field 'Search questions' 'end-of-sample'
    Click ('Preview question ' + $large.Substring(0,127) + [char]0x2026)
    $null = Wait-Until 'the full preview shows the last line and explains which limit will fit' {
        $labels = Get-NativeTextLabels
        ($labels -like '*end-of-sample*') -and ($labels -like '*Choose 512 KiB or more*') -and
            !(Find-Element 'Append to question' $button).Current.IsEnabled
    }
    Click 'Pin this question'
    $null = Wait-Until 'the independent pin limit is explained' {
        (Find-Element 'Pinned questions are limited to 256 KiB. Shorten this copy to save it.') -and
            !(Find-Element 'Save pinned question' $button).Current.IsEnabled
    }
    Click 'Cancel'
    $null = Select-NativeComboItem $limit '512 KiB' -Close
    Click 'Append to question'
    $null = Wait-Until 'reuse preserves the previous draft and every byte without sending it' {
        (Read-AnalysisField 'Ask a follow-up') -ceq ('Compare with this' + [char]13 + [char]13 + $large) -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $bothQuestions = 2 * $questionBytes + [Text.Encoding]::UTF8.GetByteCount('Compare with this') + 2
    $replyBytes = [Text.Encoding]::UTF8.GetByteCount('Large question received')
    $null = Wait-Until 'the new review includes both questions and the previous reply' {
        Find-Element "$inputBytes original input$dot$bothQuestions questions and attachments$dot$replyBytes previous replies"
    }
} finally {
    Close-FixtureApp $app
}
