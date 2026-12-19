param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$providerKey = 'sk-or-v1-w11term-fixture'
$history = 'Open WebUI history' + [char]0x2026
$preview = 'OpenRouter request preview'
$question = 'Question or context (optional)'
function Read-Preview {
    (Read-AnalysisField $preview)
}
function Mask-Value([string]$Text) {
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' $Text
    Click 'Replace all'
    $null = Wait-Until 'masked preview' { (Read-Preview).Contains('[redacted]') }
    Click 'Done redacting'
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Explain visible pane with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved provider key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $preview 'current private-host'
    Set-Field $question 'Does it still apply?'
    Click $history
    Set-Field 'Open WebUI connection name' 'Lab'
    Set-Field 'Open WebUI server URL' "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/local"
    Set-MaskedKey 'Open WebUI API key' 'webui-test-7'
    Click 'Save Open WebUI connection'
    Click 'Browse chats'
    Click 'Open chat Private title'
    (Wait-CheckBox 'Include chat message 14' On).Toggle()
    $null = Wait-CheckBox 'Include chat message 14' Off
    Click 'Attach to first question'
    $null = Wait-Until 'only the checked message appears beside the original question' {
        (Read-Preview).Contains('Check the queue') -and !(Read-Preview).Contains('private-question') -and
            (Read-AnalysisField $question) -ceq 'Does it still apply?'
    }
    Set-Field $question 'Does it still apply? private-host'
    Click ('Redact text' + [char]0x2026)
    Select-NativeComboItem 'Redact in' 'Question only' -Close
    Set-Field 'Text to redact' 'private-host'
    Click 'Replace all'
    $null = Wait-Until 'the question alone is redacted' {
        (Read-AnalysisField $question) -ceq 'Does it still apply? [redacted]' -and
            (Read-Preview).Contains('Check the queue')
    }
    Click 'Done redacting'
    Mask-Value 'queue'
    Set-Field $preview ((Read-Preview).TrimEnd() + ' 192.0.2.7')
    Click 'Edit terminal text'
    $null = Wait-Until 'untouched pane text' { (Read-Preview) -ceq 'current private-host' }
    Mask-Value 'private-host'
    Set-Field $preview 'current [redacted] 192.0.2.7'
    Set-Field $question 'Does it still apply? [redacted] 192.0.2.7'
    Click ('Redact text' + [char]0x2026)
    Select-NativeComboItem 'Redact in' 'All draft text' -Close
    Click 'Mask IP addresses'
    $null = Wait-Until 'same alias in the question and capture' {
        (Read-Preview) -ceq 'current [redacted] ip-1' -and
            (Read-AnalysisField $question) -ceq 'Does it still apply? [redacted] ip-1'
    }
    Click 'Undo redaction'
    $null = Wait-Until 'the shared edit undoes all fields together' {
        (Read-Preview).EndsWith('192.0.2.7') -and (Read-AnalysisField $question).EndsWith('192.0.2.7')
    }
    Click 'Done redacting'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review counts the same address only once across all three fields' {
        (Find-Element 'Unmasked IP addresses in draft (1)') -and (Find-Element 'Mask draft IPs' $button)
    }
    Click 'Mask draft IPs'
    $null = Wait-Until 'shortcut revokes approval and keeps the edits reversible' {
        !(Find-Element 'Send reviewed request' $button) -and (Read-Preview).EndsWith('ip-1') -and
            (Find-Element 'Undo redaction' $button).Current.IsEnabled
    }
    Click 'Done redacting'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'both previews are ready and the masked address is gone' {
        (Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Mask draft IPs' $button)
    }
    Click 'Edit excerpt'
    $null = Wait-Until 'switch invalidates approval and preserves the chat mask' {
        (Read-Preview).Contains('Check the [redacted]') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'new approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'first reply with both sources' {
        (Find-Element ('Save analysis' + [char]0x2026) $button) -and (Find-Element 'Ask a follow-up' $edit) -and
            !(Find-Element 'Edit terminal text' $button)
    }

    Set-Field 'Ask a follow-up' 'Why 192.0.2.4?'
    Click ('Redact text' + [char]0x2026)
    Click 'Mask IP addresses'
    $null = Wait-Until 'follow-up masks without another capture' {
        (Read-AnalysisField 'Ask a follow-up') -ceq 'Why ip-1?'
    }
    Click 'Done redacting'
    Click 'Review follow-up'
    $null = Wait-Until 'the earlier answer still contains an address which the draft cannot mask' {
        (Find-Element 'Unmasked IP addresses in earlier messages (1). This request includes them.') -and
            (Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Mask draft IPs' $button)
    }
    Click ('Save analysis' + [char]0x2026)
    Set-Field 'Analysis name' 'Prior comparison'
    Click 'Save protected copy'
    $null = Wait-Until 'protected local copy' { Find-Element 'Analysis saved for this Windows user' }
    Set-Field 'Ask a follow-up' 'What happened on 203.0.113.19?'
    Click 'Review follow-up'
    Click 'Make masked copy'
    $null = Wait-Until 'the detached copy and prior reply share an alias and need new approval' {
        (Read-AnalysisField 'Ask a follow-up') -ceq 'What happened on ip-2?' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'the reviewed copy includes the masked reply' {
        (Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Make masked copy' $button) -and
            ((Get-NativeTextLabels) -like '*Previous text ip-2*')
    }
    [IO.File]::WriteAllText((Join-Path $State 'copy-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'new request used the masked conversation' { Find-Element 'Masked follow-up reviewed' }
    Click 'Edit evidence and start over'
    Set-Field $preview 'later output'
    Set-Field $question 'Which reading changed?'
    Click 'Saved analyses'
    Click 'Preview saved analysis Prior comparison'
    Click 'Attach saved evidence to first question'
    $null = Wait-Until 'only the previously submitted masked evidence is quoted' {
        (Read-Preview).Trim() -match '^Assistant\s+\*\*Check the \[redacted\]\*\* ip-1$' -and
            (Read-AnalysisField $question) -ceq 'Which reading changed?'
    }
    Click 'Remove saved excerpt'
    $null = Wait-Until 'terminal draft survives detaching the saved quote' { (Read-Preview) -ceq 'later output' }
    function Open-RecentMatch([string]$Phrase) {
        Click 'Recent analyses'
        Set-Field 'Search recent analyses' $Phrase
        $entry = Wait-Until 'the previous response is searchable in this tab' {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
            foreach ($row in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
                if ($row.Current.Name -match '^Preview matching reply #\d+$') { return $row.Current.Name }
            }
        }
        Click $entry
    }
    Open-RecentMatch '203.0.113.19'
    Click 'Attach recent reply to first question'
    $null = Wait-Until 'the earlier reply is the only quoted item' { (Read-Preview).StartsWith('Checked both sources') -and (Read-Preview).EndsWith('Unrelated postscript') }
    Click 'Edit terminal text'
    $null = Wait-Until 'fresh output and question survive switching sources' {
        (Read-Preview) -ceq 'later output' -and
            (Read-AnalysisField $question) -ceq 'Which reading changed?'
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'both local sources can be reviewed before sending' {
        (Find-Element 'Send reviewed request' $button) -and
            ((Get-NativeTextLabels) -like '*Quoted model reply from another recent analysis*Checked both sources*')
    }
    Click 'Remove recent reply'
    Open-RecentMatch 'queue detail'
    Click 'Quote matching lines'
    $null = Wait-Until 'the search match is editable with just its neighboring lines' {
        $quoted = Read-Preview
        $quoted.Contains('First nearby line') -and $quoted.Contains('Queue detail') -and $quoted.Contains('Fourth nearby line') -and
            $quoted.Contains('[Earlier text omitted]') -and $quoted.Contains('[Later text omitted]') -and
            !$quoted.Contains('Previous text') -and !$quoted.Contains('Unrelated postscript') -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Edit terminal text'
    $null = Wait-Until 'the matching-line quote kept the original evidence available' {
        (Read-Preview) -ceq 'later output'
    }
    $large = [IO.File]::ReadAllText((Join-Path $State 'large-input.txt'))
    Set-Field $preview ($large.Replace("`n", "`r"))
    Set-Field $question 'Check 198.51.100.10'
    Click 'Review OpenRouter request'
    [IO.File]::WriteAllText((Join-Path $State 'first-model-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'first model reply can be compared' { Find-Element 'Get a second opinion' $button }
    Set-Field 'Ask a follow-up' 'Private new draft'
    Click 'Find in analysis'
    Set-Field 'Find in analysis' 'review-tail'
    $null = Wait-Until 'analysis search renders the original and reaches the final line past 192 KiB' {
        $labels = Get-NativeTextLabels
        ($labels -like 'Match 1 of 1*Original input*Line 3') -and
            ($labels -like '*review-head*') -and ($labels -like '*review-tail*')
    }
    $readerId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'analysis-match-reader')
    $readerScroll = Wait-Until 'the matching final line is in view beyond the long input' {
        $reader = Find-NativeFixtureElement $readerId
        if (!$reader) { return }
        $pattern = $reader.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        if ($pattern.Current.VerticallyScrollable -and $pattern.Current.VerticalScrollPercent -ge 95) {
            return $pattern
        }
    }
    Set-Field 'Find in analysis' 'review-head'
    $null = Wait-Until 'searching the same evidence brings the first line back into view' {
        $readerScroll.Current.VerticalScrollPercent -le 5
    }
    Click 'Close analysis search'
    $null = Wait-Until 'search preserved the unsent question' {
        (Read-AnalysisField 'Ask a follow-up') -ceq 'Private new draft'
    }
    Click 'Get a second opinion'
    Set-Field 'Second opinion model ID' 'fixture/second'
    Click 'Review second opinion'
    Click 'Make masked copy'
    $null = Wait-Until 'new comparison needs approval and keeps its own model' {
        (Read-AnalysisField 'Second opinion model ID') -ceq 'fixture/second' -and
            !(Find-Element 'Send reviewed request' $button) -and (Find-Element 'Review second opinion' $button)
    }
    Click 'Review second opinion'
    $null = Wait-Until 'only the masked question appears in the second review' {
        (Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Make masked copy' $button) -and
            ((Get-NativeTextLabels) -like '*Check ip-1*')
    }
    [IO.File]::WriteAllText((Join-Path $State 'second-model-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'both answers display using the masked address' {
        (Find-Element 'Compare answers') -and (Find-Element 'Original model ip-1') -and (Find-Element 'Second model ip-1 via 203.0.113.19')
    }
    $null = Wait-Until 'comparison counts only the two reviewed model requests' {
        (Get-NativeTextLabels) -like 'Both requests*100200 tokens (100000 input, 200 output)*Charged $0.029*Second charge $0.013 less'
    }
    Click 'Use second answer'
    $null = Wait-Until 'only the chosen charge stays with the active answer' {
        (Find-Element 'Charged $0.008') -and !(Find-Element 'Charged $0.021') -and !(Find-Element 'Compare answers')
    }
    Set-Field 'Ask a follow-up' 'Local export draft'
    Click ('Save analysis' + [char]0x2026)
    Set-Field 'Analysis name' 'Export 203.0.113.19'
    Click ('Review Open WebUI copy' + [char]0x2026)
    $null = Wait-Until 'both unique addresses are identified before export' {
        $labels = Get-NativeTextLabels
        (Find-Element 'Mask chat IPs' $button) -and
            ($labels -like 'Unmasked IP addresses in this chat (2).*') -and
            ($labels -like '*review-head*') -and ($labels -like '*review-tail*')
    }
    Click 'Mask chat IPs'
    $null = Wait-Until 'the title and reply use the same alias and the model label is gone' {
        $labels = Get-NativeTextLabels
        ($labels -like 'New chat*Export ip-2') -and ($labels -like '*Second model ip-1 via ip-2*') -and
            ($labels -like '*review-head*') -and ($labels -like '*review-tail*') -and
            !($labels -like '*192.0.2.55*') -and !($labels -like '*203.0.113.19*') -and
            !(Find-Element 'Mask chat IPs' $button)
    }
    Click 'Back'
    $null = Wait-Until 'back restores the original local name' {
        (Read-AnalysisField 'Analysis name') -ceq 'Export 203.0.113.19'
    }
    Click ('Review Open WebUI copy' + [char]0x2026)
    Click 'Mask chat IPs'
    $null = Wait-Until 'the new copy requires explicit confirmation' {
        ((Get-NativeTextLabels) -like 'New chat*Export ip-2') -and (Find-Element 'Create new Open WebUI chat' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'export-approved'), '')
    Click 'Create new Open WebUI chat'
    $destination = "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/local/c/masked-chat"
    $null = Wait-Until 'only the remote copy was masked and the local draft survived' {
        (Find-Element $destination) -and ((Get-NativeTextLabels) -like '*Second model ip-1 via 203.0.113.19*') -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Local export draft'
    }
    $usage = (& $Cli analysis-usage --provider openrouter | ConvertFrom-Json).result.totals
    # The earlier chat review and its masked follow-up returned no usage.
    if ($LASTEXITCODE -or $usage.replies -ne 4 -or $usage.unpriced_replies -ne 2 -or
        $usage.priced_replies -ne 2 -or $usage.total_tokens -ne 100200 -or
        $usage.charged_usd -cne '0.029000000') {
        throw "Expected two earlier unpriced replies and both compared charges exactly once. Got $($usage | ConvertTo-Json -Compress)"
    }
} finally {
    Close-FixtureApp $app
}
