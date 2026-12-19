param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$review = 'Review timeline page with OpenRouter' + [char]0x2026
$preview = 'OpenRouter request preview'
$report = Join-Path $State 'review.w11timeline'
$first = Join-Path $State 'private-first.txt'
$second = Join-Path $State 'private-second.txt'
$result = & $Cli search-ssh-logs $first $second --timeline --original-timestamps --limit 13 --output-file $report signal | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$result.ok) { throw 'Could not prepare the offline timeline' }
$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log-timeline',('"' + $report + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $gaps = 'Longest gaps between timeline events'
    $largest = '1.500 s ' + [char]0xb7 + ' '
    Invoke-Button (Get-ScrollableMenuAction $gaps ($largest + 'End at event 13'))
    $null = Wait-Until 'the largest interval ends in the first file on page two' {
        $local = Find-Element 'Timeline source context' -Visible
        $local -and (Read-NativeDocumentText $local).Contains('outside-page') -and
            (Find-Element 'Inspect timeline entry 13' $button)
    }
    Invoke-Button (Get-ScrollableMenuAction $gaps ($largest + 'Start at event 12'))
    $null = Wait-Until 'the start of the gap is in the other file on page one' {
        $local = Find-Element 'Timeline source context' -Visible
        $local -and (Read-NativeDocumentText $local).Contains('before-delay') -and
            (Find-Element ('Event 12 ' + [char]0xb7 + ' SSH user@private-host:22 ' + [char]0xb7 + ' System journal')) -and
            !(Find-Element 'Inspect timeline entry 13' $button)
    }
    Click 'Inspect timeline entry 2'
    $null = Wait-Until 'the clock belongs to the newly expanded event' {
        $local = Find-Element 'Timeline source context'
        $local -and (Read-NativeDocumentText $local).Contains('private-value')
    }
    $jump = 'Go to timeline time reference'
    $measure = 'Measure from this timeline event'
    $pair = 'Review timeline pair with OpenRouter' + [char]0x2026
    $clear = 'Clear timeline time reference'
    Click $measure
    $null = Wait-Until 'elapsed time around the second event across both sources' {
        (Find-Element $jump $button).Current.IsEnabled -and
            (Find-Element ([string][char]0x2212 + '1 s')) -and (Find-Element '+1 s')
    }
    Click $review
    $draft = Wait-Until 'first page ready for review' {
        $text = Read-AnalysisField $preview
        if ($text.Contains('[event:12]')) { $text }
    }
    if (!$draft.Contains('[event:2] Source 2') -or !$draft.Contains('+1000 ms') -or !$draft.Contains('selected') -or
        $draft.Contains('event:13') -or $draft.Contains('private-host')) { throw 'Unexpected timeline content' }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'local test key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $preview ($draft.Replace('[event:1]', '').Replace('private-value', '[redacted]'))
    Click 'Review OpenRouter request'
    $null = Wait-Until 'approval needed' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only one reviewed timeline event has a link' {
        Find-Element ('Cited evidence ' + [char]0xb7 + ' 1')
    }
    Set-Field 'Ask a follow-up' 'keep this draft'
    Click 'Next timeline page'
    $null = Wait-Until 'a different page of the same timeline' { Find-Element 'Inspect timeline entry 13' $button }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect timeline event 2'
    $null = Wait-Until 'the citation reveals the original event and keeps the next question' {
        $local = Find-Element 'Timeline source context' -Visible
        $local -and (Read-NativeDocumentText $local).Contains('private-value') -and
            !(Find-Element 'Inspect timeline entry 13' $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'keep this draft'
    }
    Set-Field 'Filter timeline entries' 'outside-page'
    $null = Wait-Until 'filter changes retire hidden targets' {
        (Find-Element 'Inspect timeline entry 13' $button) -and
            !(Find-Element $gaps $button) -and
            (Find-Element '+11 s') -and (Find-Element $jump $button) -and
            !(Find-Element $jump $button).Current.IsEnabled -and
            !(Find-Element 'Inspect timeline event 2' $button) -and !(Find-Element 'Cited evidence')
    }
    Click 'Inspect timeline entry 13'
    $attach = 'Attach timeline event 13'
    $null = Wait-Until 'a hidden reference cannot be included in a pair' {
        (Find-Element $attach $button) -and !(Find-Element $pair $button)
    }
    Click $attach
    $extra = Wait-Until 'only the new event with the original clock and draft question' {
        $text = Read-AnalysisField $preview
        if ($text.Contains('[event:13] Source 1') -and $text.Contains('+12000 ms') -and
            $text.Contains('outside-page') -and (Read-AnalysisField 'Ask a follow-up') -ceq 'keep this draft') { $text }
    }
    if ($extra.Contains('private-') -or $extra.Contains('[event:2]') -or
        (Find-Element 'Send reviewed request' $button) -or (Find-Element 'Cited evidence')) {
        throw 'Staging disclosed unexpected information or skipped review'
    }
    Click 'Remove timeline event'
    Click $attach
    Set-Field $preview ($extra.Replace('outside-page', 'reviewed-only'))
    Click 'Review follow-up'
    $null = Wait-Until 'approval for the additional event' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-follow-up'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the new citation respects the current filter' {
        (Find-Element ('Cited evidence ' + [char]0xb7 + ' 1')) -and !(Find-Element $attach $button)
    }
    Set-Field 'Filter timeline entries' ''
    $null = Wait-Until 'the initial page and additional event can both be inspected' {
        Find-Element ('Cited evidence ' + [char]0xb7 + ' 2')
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect timeline event 13'
    $null = Wait-Until 'a committed attachment cannot be added again' {
        (Find-Element 'Inspect timeline entry 13' $button) -and
            (Find-Element 'Timeline source context' -Visible) -and !(Find-Element $attach $button)
    }
    Click $jump
    $null = Wait-Until 'jump across pages to the event in the other snapshot' {
        $local = Find-Element 'Timeline source context' -Visible
        $local -and (Read-NativeDocumentText $local).Contains('private-value') -and
            !(Find-Element $measure $button)
    }
    Click $clear
    $null = Wait-Until 'absolute timeline restored without losing the selected event' {
        (Find-Element $measure $button) -and !(Find-Element $jump $button) -and !(Find-Element '+1 s')
    }
    Click $measure
    $windowSelector = 'Timeline time window'
    $plusMinus = [string][char]0xb1
    $range = 'Matches 1' + [char]0x2013 + '7 of 7 ' + [char]0xb7 + ' 13 saved'
    Select-NativeComboItem $windowSelector ($plusMinus + '5 s')
    $null = Wait-Until 'five seconds includes the boundary and hides the later citation' {
        (Find-Element $range) -and (Find-Element 'Inspect timeline entry 7' $button) -and
            !(Find-Element 'Inspect timeline entry 8' $button) -and
            (Find-Element ('Cited evidence ' + [char]0xb7 + ' 1'))
    }
    Set-Field 'Filter timeline entries' 'outside-page'
    $null = Wait-Until 'the text and time filters both apply' {
        (Find-Element 'No matching timeline entries') -and (Find-Element $jump $button) -and
            !(Find-Element $jump $button).Current.IsEnabled
    }
    Select-NativeComboItem $windowSelector ($plusMinus + '30 s')
    $null = Wait-Until 'widening the window keeps the text filter' {
        (Find-Element 'Inspect timeline entry 13' $button) -and
            !(Find-Element 'Inspect timeline entry 2' $button) -and (Find-Element '+11 s')
    }
    Select-NativeComboItem $windowSelector 'All times'
    $null = Wait-Until 'an unrestricted time window keeps the same clock' {
        (Find-Element '+11 s') -and !(Find-Element 'Inspect timeline entry 2' $button)
    }
    Select-NativeComboItem $windowSelector ($plusMinus + '5 s')
    $null = Wait-Until 'the matching event is outside the smaller window' { Find-Element 'No matching timeline entries' }
    Click $clear
    $null = Wait-Until 'removing the clock removes the time restriction and keeps the text filter' {
        (Find-Element 'Inspect timeline entry 13' $button) -and !(Find-Element 'Inspect timeline entry 2' $button) -and
            !(Find-Element $jump $button) -and !(Find-Element '+11 s') -and
            (Read-AnalysisField 'Filter timeline entries') -ceq 'outside-page'
    }
    Click 'Inspect timeline entry 13'
    Click $measure
    $null = Wait-Until 'the later event is the new time reference' { Find-Element '0 s' }
    Set-Field 'Filter timeline entries' ''
    Click 'Inspect timeline entry 2'
    Click $pair
    $two = Wait-Until 'the reference and selected event use the later event as zero' {
        $text = Read-AnalysisField $preview
        if ($text.Contains('[event:13] Source 1') -and $text.Contains('[event:2] Source 2') -and
            $text.Contains('-11000 ms') -and $text.Contains('private-value')) { $text }
    }
    if ($two.Contains('private-host') -or $two.Contains('before-delay') -or $two.Contains('sample') -or
        $two.IndexOf('[event:13]') -gt $two.IndexOf('[event:2]') -or (Find-Element 'Send reviewed request' $button)) {
        throw 'The pair includes extra material, lost reference order or skipped approval'
    }
    if (Find-Element 'OpenRouter model ID' $edit) { Set-Field 'OpenRouter model ID' 'fixture/model' }
    Set-Field $preview ($two.Replace('private-value', '[redacted]').Replace('outside-page', 'later-reviewed'))
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the pair requires separate approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-pair'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only the two approved endpoints are linked' {
        Find-Element ('Cited evidence ' + [char]0xb7 + ' 2')
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect timeline event 13'
    $null = Wait-Until 'the pair citation goes back to the original reference' {
        $local = Find-Element 'Timeline source context' -Visible
        $local -and (Read-NativeDocumentText $local).Contains('outside-page') -and !(Find-Element $measure $button)
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
