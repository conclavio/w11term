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
    Set-Field 'OpenRouter request preview' 'short sample'
    Set-Field 'Question or context (optional)' $large
    $null = Wait-Until 'the smallest fitting limit is offered for the large question' {
        (Find-Element 'Use 512 KiB' $button) -and
            !(Find-Element 'Review OpenRouter request' $button).Current.IsEnabled -and
            !(Find-Element 'Use 1024 KiB' $button)
    }
    Click 'Use 512 KiB'
    $null = Wait-Until 'raising the allowance preserves every byte and leaves approval to the user' {
        !(Find-Element 'Use 512 KiB' $button) -and
            (Read-AnalysisField 'Question or context (optional)') -ceq $large -and
            (Find-Element 'Review OpenRouter request' $button).Current.IsEnabled -and
            !(Find-Element 'Send reviewed request' $button)
    }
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
    $null = Wait-Until 'a prior question can independently require a larger limit' {
        (Find-Element 'Use 512 KiB' $button) -and !(Find-Element 'Review follow-up' $button).Current.IsEnabled
    }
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

    # Only the first exchange was sent. Leave a smaller allowance in the
    # current draft so reopening cannot pass by inheriting its selection.
    Click ('Save analysis' + [char]0x2026)
    Set-Field 'Analysis name' 'Oversized question'
    Click 'Save protected copy'
    $null = Wait-Until 'the completed exchange is saved locally' {
        Find-Element 'Analysis saved for this Windows user'
    }
    $null = Select-NativeComboItem $limit '256 KiB' -Close
    $null = Wait-Until 'the smaller allowance blocks the unsent follow-up' {
        $reviewButton = Find-Element 'Review follow-up' $button
        $reviewButton -and !$reviewButton.Current.IsEnabled -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Saved analyses'
    Click 'Open saved analysis Oversized question'
    $null = Wait-Until 'the saved exchange opens at 512 KiB without the unsent draft or approval' {
        try {
            $box = Find-Element $limit ([System.Windows.Automation.ControlType]::ComboBox)
            $selection = $null
            if (!$box -or !$box.TryGetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern, [ref]$selection) -or !$selection) { return }
            $chosen = @($selection.Current.GetSelection())
            $chosen.Count -eq 1 -and $chosen[0].Current.Name -ceq '512 KiB' -and
                (Find-Element 'Large question received') -and (Read-AnalysisField 'Ask a follow-up') -ceq '' -and
                !(Find-Element 'Send reviewed request' $button)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    $short = 'What changed?'
    Set-Field 'Ask a follow-up' $short
    Click 'Review follow-up'
    $resumedBytes = $questionBytes + [Text.Encoding]::UTF8.GetByteCount($short)
    $null = Wait-Until 'the original question and short follow-up await separate approval' {
        $send = Find-Element 'Send reviewed request' $button
        $send -and $send.Current.IsEnabled -and
            (Find-Element "$inputBytes original input$dot$resumedBytes questions and attachments$dot$replyBytes previous replies")
    }
} finally {
    Close-FixtureApp $app
}
