param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'openrouter-port'))
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$preview = 'OpenRouter request preview'
$draft = 'Draft a Bash command with OpenRouter'
$providerKey = 'sk-or-v1-w11term-fixture'
$explain = 'Explain visible pane with OpenRouter'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'

. (Join-Path $PSScriptRoot 'support/analysis.ps1')

function Confirm-NoRequest([int]$Number) {
    if (Test-Path -LiteralPath (Join-Path $State "openrouter-request-$Number")) {
        throw "OpenRouter request $Number was sent before explicit approval"
    }
}

function Get-ReviewedInput {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'openrouter-reviewed-input')
    $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Select-VisibleSshText {
    $document = Wait-Until 'accessible SSH pane' {
        Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh') ([System.Windows.Automation.ControlType]::Document)
    }
    $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $null = Wait-Until 'SSH pane exposes retained history' { $scroll.Current.VerticallyScrollable }
    $scroll.SetScrollPercent(-1, 50)
    $range = $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    $null = Wait-Until 'scrolling to the middle shows the earlier SSH text' {
        $range.GetVisibleRanges()[0].GetText(-1).Contains('ssh-visible-issue')
    }
    $visible = $range.GetVisibleRanges()[0]
    $start = $visible.FindText('safe-a',$false,$false)
    $end = $visible.FindText('safe-b',$false,$false)
    $right = [System.Windows.Automation.Text.TextPatternRangeEndpoint]::End
    $start.MoveEndpointByRange($right,$end,$right)
    $start.Select()
    $null = Wait-Until 'selection spans the concealed SSH output' {
        $selected = $range.GetSelection()[0].GetText(-1)
        $selected.StartsWith('safe-a') -and $selected.EndsWith('safe-b')
    }
}

function Review-VisibleSshPane {
    $local = (Sessions | Where-Object label -eq 'Palette PowerShell').id
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Type-Line "'neighbor-private-' + '42'"
    Wait-Text $local 'neighbor-private-42'
    Run-Palette 'Split right with palette-ssh'
    $ssh = Wait-Until 'SSH split becomes active' {
        (Sessions | Where-Object { $_.label -eq 'palette-ssh' -and $_.active }).id
    }
    Wait-Text $ssh 'ssh-live-tail'
    if ((Control @('get-text','--pane',"$ssh")).text.Contains('ssh-visible-issue')) {
        throw 'The SSH fixture issue is still on the live screen'
    }
    Select-VisibleSshText
    Run-Palette 'Explain selected text with OpenRouter' -Enter
    $null = Wait-Until 'selection preview preserves spacing and omits concealed cells' {
        $field = Find-Element $preview $edit
        $field -and $field.Current.IsEnabled -and $field.GetCurrentPattern($value).Current.Value -ceq 'safe-a        safe-b'
    }
    Confirm-NoRequest 4
    $null = Control @('focus-pane','--pane',"$ssh")
    Wait-Focus $ssh
    Run-Palette $explain -Enter
    $seed = Wait-Until 'snapshot of the scrolled SSH pane is available to edit' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($text.Contains('ssh-visible-issue redact-this-fixture')) { $text }
        }
    }
    if (!$seed.Contains('safe-a        safe-b')) { throw 'The viewport lost the concealed cell spacing' }
    foreach ($excluded in @('secret42','ssh-offscreen-archive','ssh-live-tail','neighbor-private-42')) {
        if ($seed.Contains($excluded)) { throw "The preview included hidden or out-of-view text '$excluded'" }
    }
    Confirm-NoRequest 4
    Click ('Redact text' + [char]0x2026)
    Click 'Mask IP addresses'
    $masked = $seed.Replace('192.0.2.10','ip-1').Replace('2001:db8::1','ip-2')
    $null = Wait-Until 'IP aliases preserve repeated endpoints and port numbers' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq $masked
    }
    Click 'Undo redaction'
    $null = Wait-Until 'undo IP masking recovers the original SSH preview' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq $seed
    }
    Click 'Mask IP addresses'
    $null = Wait-Until 'reapplying the same IP aliases remains local' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq $masked
    }
    Click 'Done redacting'
    $seed = $masked
    Confirm-NoRequest 4
    $formatting = 'format=' + [char]0x200b + [char]::ConvertFromUtf32(0xe0061)
    $edited = $seed.Replace("`r`n", "`r").Replace("`n", "`r").Replace(
        'redact-this-fixture', "[redacted] $formatting" + ' literal=\u{200b}')
    $approved = $edited.Replace("`r", "`n")
    $expectedSnapshot = $approved.Replace('\', '\\').Replace("`t", '\t').Replace($formatting, 'format=\u{200b}\u{e0061}')
    $byteCount = [Text.Encoding]::UTF8.GetByteCount($approved)
    $questionBytes = [Text.Encoding]::UTF8.GetByteCount('Which endpoint is repeated?')
    $dot = ' ' + [char]0xb7 + ' '
    $breakdown = "$byteCount original input$dot$questionBytes questions and attachments$($dot)0 previous replies"
    Set-Field $preview $edited
    Set-Field 'Question or context (optional)' 'Which endpoint is repeated?'
    Confirm-NoRequest 4
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the read-only viewport approval exposes invisible formatting and shows the original byte count' {
        $field = Get-ReviewedInput
        if ($field) {
            $actual = $field.Current.Name.Replace("`r`n", "`n").Replace("`r", "`n")
            $field.Current.ControlType -eq [System.Windows.Automation.ControlType]::Text -and
                $actual -ceq $expectedSnapshot -and
                (Find-Element 'Reviewed input') -and (Find-Element $breakdown) -and
                (Find-Element 'Send reviewed request' $button)
        }
    }
    Confirm-NoRequest 4
    Click 'Last command output'
    $null = Wait-Until 'switching sources revokes approval and reads only the last command in the SSH split' {
        $field = Find-Element $preview $edit
        $question = Find-Element 'Question or context (optional)' $edit
        if ($field -and $question) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('exit 17') -and $text.Contains('probe failed') -and
                $text -notmatch 'private|ssh-visible-issue|neighbor|secret42|probe ready' -and
                $question.GetCurrentPattern($value).Current.Value -ceq 'Which endpoint is repeated?' -and
                (Find-Element 'Include command line' $button) -and !(Get-ReviewedInput)
        }
    }
    Set-Field $preview 'local-only alternate edit'
    Click 'Visible pane'
    $null = Wait-Until 'switching back preserves the exact edited, masked screen' {
        $field = Find-Element $preview $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $edited -and
            !(Find-Element 'Include command line' $button)
    }
    Click 'Last command output'
    $null = Wait-Until 'the other draft also retained its own edits' {
        $field = Find-Element $preview $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'local-only alternate edit'
    }
    Click 'Include command line'
    $null = Wait-Until 'the edited alternate includes the private command' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value.Contains('private retry')
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'an alternate review is available' { Get-ReviewedInput }
    Invoke-NativeMenuAction 'Refresh analysis preview' 'Keep current preview'
    $null = Wait-Until 'declining replacement leaves the draft untouched' {
        $field = Get-ReviewedInput
        $field -and $field.Current.Name.Contains('local-only alternate edit') -and
            !(Find-Element 'Keep current preview' ([System.Windows.Automation.ControlType]::MenuItem) -Visible)
    }
    Invoke-NativeMenuAction 'Refresh analysis preview' 'Replace edits and redactions'
    $null = Wait-Until 'refresh invalidates the alternate approval' { !(Get-ReviewedInput) }
    $null = Wait-Until 'refresh recaptures the command output without arguments' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $fresh = $field.GetCurrentPattern($value).Current.Value
            $fresh.Contains('probe failed') -and $fresh.Contains('exit 17') -and
                $fresh -notmatch 'local-only|private|secret42|probe ready|neighbor' -and
                !(Get-ReviewedInput) -and (Find-Element 'Include command line' $button) -and
                (Find-Element 'Question or context (optional)' $edit).GetCurrentPattern($value).Current.Value -ceq 'Which endpoint is repeated?'
        }
    }
    Confirm-NoRequest 4
    Click 'Visible pane'
    $null = Wait-Until 'the final choice requires a fresh review' {
        $field = Find-Element $preview $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $edited -and !(Get-ReviewedInput)
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'only the active source is reviewed' {
        $field = Get-ReviewedInput
        $field -and $field.Current.Name.Contains('ip-1') -and !(Find-Element 'Include command line' $button)
    }
    Confirm-NoRequest 4
    [IO.File]::WriteAllText((Join-Path $State 'approved-viewport'), $approved)
    Click 'Send reviewed request'
    $null = Wait-Until 'reviewed viewport response' {
        (Find-Element 'explained the reviewed viewport') -and !(Find-Element 'Last command output' $button)
    }
    Click 'Attach latest command output'
    $null = Wait-Until 'the attached block belongs to the SSH source, omits its command and skips hidden cells' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('probe failed') -and $text -notmatch 'private|secret42|neighbor-private|ssh-visible-issue'
        }
    }
    Set-Field 'Ask a follow-up' 'What changed?'
    Click 'Review follow-up'
    $null = Wait-Until 'original masked input is frozen' {
        $field = Get-ReviewedInput
        $field -and $field.Current.Name.Contains('ip-1')
    }
    Click 'Remove attached output'
    $null = Wait-Until 'removal discards the attachment and its approval' {
        !(Find-Element $preview $edit) -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'review ready before switching to SSH' { Find-Element 'Send reviewed request' $button }
    $null = Wait-Until 'analysis heading identifies the original profile and split' {
        Find-Element ("Pane $ssh " + [char]0xb7 + ' palette-ssh')
    }
    Click "Go to source pane $ssh"
    Wait-Focus $ssh
    Select-VisibleSshText
    Run-Palette 'Attach selected text to OpenRouter follow-up' -Enter
    $null = Wait-Until 'just the selection returns to the existing question, without approval' {
        $field = Find-Element $preview $edit
        $question = Find-Element 'Ask a follow-up' $edit
        $field -and $question -and $field.Current.IsEnabled -and
            $field.GetCurrentPattern($value).Current.Value -ceq 'safe-a        safe-b' -and
            $question.GetCurrentPattern($value).Current.Value -ceq 'What changed?' -and
            !(Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Include command line' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'selection and frozen original evidence are reviewed together' {
        $inputField = Get-ReviewedInput
        $inputField -and $inputField.Current.Name.Contains('ip-1') -and
            (Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove attached output'
    $null = Wait-Until 'removing the selection revokes approval' { !(Find-Element 'Send reviewed request' $button) }
    Confirm-NoRequest 5
}

function Review-CommandOutput {
    $ssh = (Sessions | Where-Object { $_.label -eq 'palette-ssh' }).id
    $null = Control @('focus-pane','--pane',"$ssh")
    Wait-Focus $ssh
    Run-Palette 'Command history' -Enter
    Set-Field 'Search command history' 'retry'
    $entry = 'Selected, private retry ' + [char]0xb7 + ' exit 17'
    $null = Wait-Until 'the failed SSH command is selected' { Find-Element $entry $button }
    Click ('Explain output with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'the draft contains only the selected output and exit status' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('exit 17') -and $text.Contains('probe failed         end') -and
                $text -notmatch 'private|secret42|probe ready|palette-ssh|ssh-offscreen-archive'
        }
    }
    Confirm-NoRequest 11
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'shared context'
    Click 'Replace all'
    $null = Wait-Until 'numbering survives local redaction' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value.Contains('2: [redacted]')
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the command review is ready' { Find-Element 'Send reviewed request' $button }
    Confirm-NoRequest 11
    Click 'Send reviewed request'
    $null = Wait-Until 'command explanation has verified references and a follow-up editor' {
        (Find-Element 'Cited evidence') -and (Find-Element 'Ask a follow-up' $edit)
    }
    Set-Field 'Ask a follow-up' 'Keep this question'
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'only supplied command lines become links' {
        (Find-Element 'Inspect output line 2' $button) -and (Find-Element 'Inspect output line 1' $button) -and
            !(Find-Element 'Inspect output line 3' $button) -and (Find-Element ('Cited evidence ' + [char]0xb7 + ' 2'))
    }
    Click 'Inspect output line 2'
    $null = Wait-Until 'original row and context open locally without disturbing the next draft' {
        (Find-Element ('Original output ' + [char]0xb7 + ' line 2')) -and
            (Read-NativeDocumentText (Find-Element 'Original command output')) -like '*1  probe failed*end*2  shared context*' -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Hide original output'
    $null = Wait-Until 'the unredacted original closes' { !(Find-Element 'Original command output') }
    Click 'Review follow-up'
    $null = Wait-Until 'the question is ready before selecting new evidence' { Find-Element 'Send reviewed request' $button }
    Confirm-NoRequest 12
    Click 'Back to command history'
    $null = Wait-Until 'return restores the selected command and filter' {
        (Find-Element $entry $button) -and
            (Find-Element 'Search command history' $edit).GetCurrentPattern($value).Current.Value -ceq 'retry'
    }
    Set-Field 'Search command history' 'baseline'
    $null = Wait-Until 'the successful reference command is selected' {
        Find-Element ('Selected, private baseline ' + [char]0xb7 + ' exit 0') $button
    }
    Click 'Use output as reference'
    Set-Field 'Search command history' 'retry'
    $null = Wait-Until 'the retry is selected for comparison' { Find-Element $entry $button }
    Click 'Compare with reference'
    $timing = Wait-Until 'one elapsed line for the reference and retry' {
        $labels = @((Get-NativeTextLabels) -clike "Elapsed $([char]0xb7) * $([char]0x2192) *")
        if ($labels.Count -eq 1) { $labels[0] }
    }
    $attach = 'Attach differences to follow-up'
    Click $attach
    $null = Wait-Until 'only the changed rows are added to the same question and approval is cleared' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains($timing) -and $text.Contains('exit 0') -and $text.Contains('exit 17') -and
                $text.Contains('Reference line 1') -and $text.Contains('Selected line 1') -and
                $text.Contains('probe ready') -and $text.Contains('probe failed') -and
                $text -notmatch 'private|secret42|shared context|palette-ssh|ssh-offscreen-archive' -and
                (Find-Element 'Review command differences before sending') -and
                (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question' -and
                !(Find-Element 'Include command line' $button) -and !(Find-Element 'Send reviewed request' $button)
        }
    }
    Confirm-NoRequest 12
    Click 'Review follow-up'
    $null = Wait-Until 'review keeps the redacted original alongside the new differences' {
        $original = Get-ReviewedInput
        $original -and $original.Current.Name.Contains('2: [redacted]') -and (Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove command differences'
    $null = Wait-Until 'removing the attachment cancels approval without dropping the question' {
        !(Find-Element $preview $edit) -and !(Find-Element 'Send reviewed request' $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question'
    }
    Set-Field 'Ask a follow-up' ''
    Confirm-NoRequest 12
    Click 'Back to command history'
    $null = Wait-Until 'the original difference view is still open' { Find-Element 'Command output differences' }
    Click 'Back to command history'
    Click ('Explain output with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'next draft has no previous approval' {
        (Find-Element 'Explain completed command output') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Back to command history'
    Click 'Compare with reference'
    $review = 'Review command differences with OpenRouter' + [char]0x2026
    $null = Wait-Until 'a fresh draft without a reply cannot accept differences as a follow-up' {
        (Find-Element $review $button).Current.IsEnabled -and !(Find-Element $attach $button).Current.IsEnabled
    }
    Click $review
    $null = Wait-Until 'draft keeps timing, statuses and only the changed rows with line numbers' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains($timing) -and $text.Contains('Reference line 1') -and $text.Contains('Selected line 1') -and
                $text.Contains('probe ready') -and $text.Contains('probe failed') -and
                $text -notmatch 'private|secret42|shared context|palette-ssh|ssh-offscreen-archive' -and
                !(Find-Element 'Send reviewed request' $button)
        }
    }
    Confirm-NoRequest 12
    Click 'Review OpenRouter request'
    $null = Wait-Until 'comparison review is ready' { Find-Element 'Send reviewed request' $button }
    Confirm-NoRequest 12
    [IO.File]::WriteAllText((Join-Path $State 'approved-command-timing'), $timing)
    Click 'Send reviewed request'
    $null = Wait-Until 'command comparison explanation links to both sides' {
        (Find-Element 'Cited evidence') -and (Find-Element 'Ask a follow-up' $edit)
    }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'only changed lines have local links in the comparison' {
        (Find-Element ('Cited evidence ' + [char]0xb7 + ' 2')) -and
            (Find-Element 'Inspect reference line 1' $button) -and (Find-Element 'Inspect selected line 1' $button) -and
            !(Find-Element 'Inspect reference line 2' $button) -and !(Find-Element 'Inspect output line 1' $button)
    }
    Click 'Inspect reference line 1'
    $null = Wait-Until 'original baseline opens with its local context' {
        (Read-NativeDocumentText (Find-Element 'Original command output')) -like '*1  probe ready*2  shared context*'
    }
    Click 'Inspect selected line 1'
    $null = Wait-Until 'the same line number on the selected side shows the retry' {
        $text = Read-NativeDocumentText (Find-Element 'Original command output')
        $text -like '*1  probe failed*end*2  shared context*' -and $text -notmatch 'secret42|probe ready'
    }
    Click 'Hide original output'
    Confirm-NoRequest 13
    Click 'Back to command differences'
    $null = Wait-Until 'comparison survives review' {
        (Find-Element 'Command output differences') -and (Find-Element ('Removed line 1 ' + [char]0xb7 + ' probe ready'))
    }
    Click $review
    $null = Wait-Until 'the new comparison draft needs fresh approval' {
        (Find-Element 'Review command output differences') -and !(Find-Element 'Send reviewed request' $button) -and
            (Read-AnalysisField $preview).Contains($timing)
    }
}

function Review-LastCommand {
    $ssh = (Sessions | Where-Object { $_.label -eq 'palette-ssh' }).id
    $null = Control @('focus-pane','--pane',"$ssh")
    Wait-Focus $ssh
    Run-Palette 'Explain last command output with OpenRouter' -Enter
    $null = Wait-Until 'the last OSC 133 block starts without arguments' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('exit 17') -and $text.Contains('probe failed') -and $text -notmatch 'private|secret42|probe ready'
        }
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'command review without arguments' { Get-ReviewedInput }
    Click 'Include command line'
    $null = Wait-Until 'adding the command invalidates approval' {
        !(Get-ReviewedInput) -and (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value.Contains('private retry')
    }
    Set-Field 'Question or context (optional)' 'Why did this retry fail?'
    Click 'Visible pane'
    $null = Wait-Until 'a pane snapshot can also be taken from a command draft' {
        $field = Find-Element $preview $edit
        $field -and $field.Current.IsEnabled -and
            $field.GetCurrentPattern($value).Current.Value.Length -gt 0 -and
            !$field.GetCurrentPattern($value).Current.Value.Contains('Command line (quoted)')
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review a fresh screen before refreshing' { Get-ReviewedInput }
    Click 'Refresh analysis preview'
    $null = Wait-Until 'an untouched screen refreshes directly and requires a new review' {
        $field = Find-Element $preview $edit
        $field -and $field.Current.IsEnabled -and
            $field.GetCurrentPattern($value).Current.Value.Length -gt 0 -and !(Get-ReviewedInput)
    }
    Click 'Last command output'
    $null = Wait-Until 'returning restores the opted-in command and question' {
        $field = Find-Element $preview $edit
        $field -and $field.GetCurrentPattern($value).Current.Value.Contains('private retry') -and
            (Find-Element 'Question or context (optional)' $edit).GetCurrentPattern($value).Current.Value -ceq 'Why did this retry fail?' -and
            (Find-Element 'Remove command line' $button)
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the opted-in command can be reviewed' {
        $field = Get-ReviewedInput
        $field -and $field.Current.Name.Contains('private retry')
    }
    Click 'Remove command line'
    $null = Wait-Until 'removal preserves just the output and clears approval' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('exit 17') -and $text.Contains('probe failed') -and $text -notmatch 'private retry|Command line' -and
                !(Get-ReviewedInput) -and (Find-Element 'Include command line' $button)
        }
    }
    Click 'Include command line'
    $null = Wait-Until 'the command is back once, without automatic approval' {
        $field = Find-Element $preview $edit
        $field -and ([regex]::Matches($field.GetCurrentPattern($value).Current.Value,'private retry').Count -eq 1) -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review OpenRouter request'
    Confirm-NoRequest 13
    Click 'Send reviewed request'
    $null = Wait-Until 'the formatted answer has a table, code, and a follow-up editor' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        foreach ($name in 'sftp-markdown-code','sftp-markdown-table') {
            $id = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::AutomationIdProperty, $name)
            if (!$root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)) { return $false }
        }
        Find-Element 'Ask a follow-up' $edit
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) {
        throw 'OpenRouter wrote to the clipboard without a copy action'
    }
    Click 'Copy code block 2'
    $null = Wait-Until 'only the second block, without a trailing Enter' {
        (Find-Element 'Copied code block') -and
            (Read-ClipboardFixture) -ceq "first`n  second"
    }
    Click 'Copy code block 1'
    $null = Wait-Until 'the first snippet has no Markdown fences or language label' {
        (Read-ClipboardFixture) -ceq 'probe failed'
    }
    Click 'Copy response'
    $null = Wait-Until 'copy response keeps the complete Markdown' {
        (Read-ClipboardFixture) -ceq "## Result`n`n**Exit status**`n`n| PID | RSS |`n|---|---|`n| 22 | 3 MiB |`n`n~~~text`nprobe failed`n~~~`n`n~~~bash`nfirst`n  second`n~~~"
    }
    Click 'Edit evidence and start over'
    Invoke-NativeMenuAction 'Refresh analysis preview' 'Keep current preview'
    $null = Wait-Until 'the restarted preview stays protected' {
        $field = Find-Element $preview $edit
        $field -and $field.GetCurrentPattern($value).Current.Value.Contains('private retry') -and
            !(Find-Element 'Keep current preview' ([System.Windows.Automation.ControlType]::MenuItem) -Visible)
    }
    Click 'Recent analyses'
    $resume = Wait-Until 'the last analysis is available in this tab' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
            Where-Object { $_.Current.Name -like '*Why did this retry fail*' } | Select-Object -First 1
    }
    Invoke-Button $resume
    Set-Field 'Ask a follow-up' 'What can I check?'
    Click 'Review follow-up'
    $null = Wait-Until 'review includes the previous answer' { Find-Element 'Questions and replies included in this request' }
    Set-Field 'Ask a follow-up' 'Which checks are read-only?'
    $null = Wait-Until 'follow-up edits invalidate approval' { !(Find-Element 'Send reviewed request' $button) }
    Click 'Review follow-up'
    Confirm-NoRequest 14
    Click 'Send reviewed request'
    $null = Wait-Until 'second reply is displayed' { Find-Element 'follow-up answered' }
    Click 'Attach latest command output'
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'shared context'
    Click 'Replace all'
    $null = Wait-Until 'attachment has its own redaction editor' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value.Contains('[redacted]')
    }
    Click 'Done redacting'
    Set-Field 'Ask a follow-up' 'What does the attached check show?'
    Click 'Review follow-up'
    Confirm-NoRequest 15
    Click 'Send reviewed request'
    $null = Wait-Until 'the model saw the edited attachment' {
        (Find-Element 'attachment reviewed') -and (Find-Element 'Attached command output')
    }
    $null = Control @('close-pane','--pane',"$ssh")
    $null = Wait-Until 'the source link retires without targeting the neighboring shell' {
        (Find-Element ("Pane $ssh " + [char]0xb7 + ' Source unavailable')) -and
            !(Find-Element "Go to source pane $ssh" $button)
    }
    Click 'Attach latest command output'
    $null = Wait-Until 'a closed source cannot silently switch to the neighboring pane' {
        (Find-Element 'The original pane closed, reconnected or is busy. No output was added.') -and
            !(Find-Element $preview $edit) -and !(Find-Element 'Send reviewed request' $button)
    }
    Confirm-NoRequest 16
}

function Review-SyscallComparison {
    $working = Join-Path $State 'private working trace.strace'
    $failing = Join-Path $State 'private failing trace.strace'
    [IO.File]::WriteAllText($working, @'
21 1700000000.000000 execve("/bin/diag", ["diag"], NULL) = 0
21 1700000000.001000 openat(AT_FDCWD, "/tmp/unmatched-private", O_RDONLY) = 3
21 1700000000.002000 openat(AT_FDCWD, "/tmp/review-data", O_RDONLY) = 4
21 1700000000.003000 read(4</tmp/review-data>, "raw-sensitive-buffer", 20) = 20
21 1700000000.004000 read(4</tmp/review-data>, "extra-buffer", 12) = 12
'@ + "`n")
    [IO.File]::WriteAllText($failing, @'
77 1800000000.000000 execve("/bin/diag", ["diag"], NULL) = 0
77 1800000000.001000 openat(AT_FDCWD, "/tmp/unmatched-private", O_RDONLY) = -1 ENOENT (No such file or directory)
77 1800000000.002000 openat(AT_FDCWD, "/tmp/review-data", O_RDONLY) = 8
77 1800000000.003000 read(8</tmp/review-data>, "raw-sensitive-buffer", 20) = 20
'@ + "`n")
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','syscall-trace','--file',$working,'--compare-with',$failing)
    Set-Field 'Filter syscall changes' 'read /tmp/review-data'
    Click 'Apply change filter'
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'the applied filter selects the count change' {
        (Find-Element "1 matching change row${dot}Page 1 of 1") -and (Find-Element 'Evidence 2 of 2')
    }
    Click 'Previous comparison evidence'
    $null = Wait-Until 'the first pair is selected' { Find-Element 'Evidence 1 of 2' }
    Set-Field 'Filter syscall changes' 'unapplied-private-filter'
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $seed = Wait-Until 'the syscall review draft reflects the selected evidence' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($text.Contains('Syscall trace comparison') -and
                $text.Contains('1 of 2 change rows match the applied filter') -and
                $text.Contains('Evidence pair 1 of 2') -and
                $text.Contains('Working') -and $text.Contains('Failing') -and
                $text.Contains('Source 1 line 4')) { $text }
        }
    }
    foreach ($excluded in @('raw-sensitive-buffer','extra-buffer','unmatched-private',
            'unapplied-private-filter','private working trace.strace','private failing trace.strace')) {
        if ($seed.Contains($excluded)) { throw "Syscall review unexpectedly included '$excluded'" }
    }
    Confirm-NoRequest 5
    $edited = $seed.Replace("`r`n", "`r").Replace("`n", "`r").Replace('/tmp/review-data', '[resource hidden]')
    if ($edited -ceq $seed) { throw 'The syscall preview omitted its normalized resource before redaction' }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the initial syscall draft is approved' { Find-Element 'Send reviewed request' $button }
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' '/tmp/review-data'
    $null = Wait-Until 'pending redaction invalidates approval and blocks review' {
        $review = Find-Element 'Review OpenRouter request' $button
        $review -and !$review.Current.IsEnabled -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Replace all'
    $null = Wait-Until 'redaction uses a local placeholder by default' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq $seed.Replace('/tmp/review-data', '[redacted]')
    }
    Click 'Undo redaction'
    $null = Wait-Until 'undo restores the unapproved evidence' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq $seed -and !(Get-ReviewedInput)
    }
    Set-Field 'Text to redact' '/tmp/review-data'
    Set-Field 'Replace with (default [redacted])' '[resource hidden]'
    Click 'Replace all'
    $null = Wait-Until 'all resource occurrences have been replaced' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq $edited
    }
    Confirm-NoRequest 5
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the revised syscall evidence is ready to send' { Find-Element 'Send reviewed request' $button }
    Confirm-NoRequest 5
    [IO.File]::WriteAllText((Join-Path $State 'approved-syscall'), $edited.Replace("`r", "`n"))
    Click 'Send reviewed request'
    $null = Wait-Until 'the reviewed syscall response is displayed' { Find-Element 'reviewed the syscall evidence' }
    Click 'Back to syscall viewer'
    $null = Wait-Until 'return restores the selected trace evidence' {
        (Find-Element 'Evidence 1 of 2') -and (Find-Element "1 matching change row${dot}Page 1 of 1")
    }
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'the source can start another draft' { Find-Element 'Review syscall comparison evidence' }
}

function Write-ReviewCpuReport([string]$Path, [int]$Samples, [int]$Frequency, [int]$Unresolved) {
    $bytes = [IO.File]::ReadAllBytes($Path)
    $hash = [Security.Cryptography.SHA256]::Create()
    try { $digest = [BitConverter]::ToString($hash.ComputeHash($bytes)).Replace('-', '') }
    finally { $hash.Dispose() }
    $report = @{
        schema_version = 1; kind = 'cpu-profile-capture'; samples = $Samples; distinct_stacks = 4
        unresolved_frames = $Unresolved; stopped_by_user = $false
        folded = @{
            file_name = [IO.Path]::GetFileName($Path); bytes = $bytes.Length
            sha256 = $digest
        }
        reviewed = @{
            host = 'private-host'; user = 'private-user'; port = 22; host_key_fingerprint = 'SHA256:private-key'
            event = 'cpu-clock:u'; raw_perf_data_requested = $false
            target = @{
                mode = 'process'; process_name = 'private-program'; process_start_ticks = 987654
                options = @{ target_pid = 456789; seconds = 2; frequency = $Frequency; call_graph = 'fp' }
            }
        }
    }
    [IO.File]::WriteAllText("$Path.json", ($report | ConvertTo-Json -Depth 8))
}

function Review-CpuComparison {
    $before = Join-Path $State 'private before profile.folded'
    $after = Join-Path $State 'private after profile.folded'
    [IO.File]::WriteAllText($before, "worker;scan;hot 40`nworker;scan;warm 10`nworker;scan;cold 10`nworker;outside-filter 40`n")
    [IO.File]::WriteAllText($after, "worker;scan;hot 15`nworker;scan;warm 15`nworker;scan;cold 30`nworker;outside-filter 20`n")
    Write-ReviewCpuReport $before 100 71 0
    Write-ReviewCpuReport $after 80 79 3
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','cpu-profile','--file',$before,'--before-report',"$before.json",'--compare-with',$after,'--after-report',"$after.json")
    Set-Field 'Filter changed call stacks' 'scan'
    Click 'Apply filter'
    $dot = ' ' + [char]0xb7 + ' '
    $arrow = ' ' + [char]0x2192 + ' '
    $caller = ' ' + [char]0x2190 + ' '
    $stack = "worker${arrow}scan${arrow}hot"
    $detail = "Before 40 samples (40.00%)${dot}After 15 samples (18.75%)${dot}-21.25 pp"
    $change = Wait-Until 'the hot stack can be selected from the filtered results' {
        if (Find-Element "3 of 4 changed stacks${dot}Page 1 of 1") {
            Find-Element "-21.25 pp${dot}hot${caller}scan" ([System.Windows.Automation.ControlType]::ListItem)
        }
    }
    $change.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the selected stack shows the measured shares' { Find-Element $detail }
    Set-Field 'Filter changed call stacks' 'unapplied-cpu-filter'
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $seed = Wait-Until 'the CPU review shows the selected stack beside the comparison' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled -and (Find-Element $detail)) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $lines = $text.Replace("`r`n", "`n").Replace("`r", "`n")
            if ($text.Contains("Before: 100 samples total${dot}After: 80 samples total") -and
                $text.Contains('3 of 4 changed stacks match the applied filter') -and
                $text.Contains("Sampling settings differ${dot}frequency") -and
                $text.Contains("Before${dot}Process${dot}Requested 2 s at 71 Hz") -and
                $text.Contains("After${dot}Process${dot}Requested 2 s at 79 Hz") -and
                $lines.Contains("Selected stack`n$stack`n$detail") -and
                $text.Contains("worker${arrow}scan${arrow}cold") -and
                $text.Contains("worker${arrow}scan${arrow}warm")) { $text }
        }
    }
    foreach ($excluded in @('unapplied-cpu-filter','outside-filter','private before profile.folded','private after profile.folded')) {
        if ($seed.Contains($excluded)) { throw "CPU review unexpectedly included '$excluded'" }
    }
    Confirm-NoRequest 6
    $edited = $seed.Replace("`r`n", "`r").Replace("`n", "`r").Replace($stack, "worker${arrow}scan${arrow}[redacted leaf]").Replace('[stack:4]', '')
    Set-Field $preview $edited
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the revised CPU evidence is ready to send' { Find-Element 'Send reviewed request' $button }
    Confirm-NoRequest 6
    [IO.File]::WriteAllText((Join-Path $State 'approved-cpu'), $edited.Replace("`r", "`n"))
    Click 'Send reviewed request'
    $null = Wait-Until 'the CPU response and original comparison remain visible' {
        (Find-Element "Cited evidence${dot}2") -and (Find-Element $detail)
    }
    Set-Field 'Ask a follow-up' 'Keep the question while checking both stacks'
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect CPU stack 1'
    $null = Wait-Until 'the other cited stack opens in the applied filter' {
        Find-Element "Before 10 samples (10.00%)${dot}After 30 samples (37.50%)${dot}+27.50 pp"
    }
    Click 'Inspect CPU stack 2'
    $null = Wait-Until 'the original stack and drafts survive citation inspection' {
        (Find-Element $detail) -and
            (Find-Element 'Filter changed call stacks' $edit).GetCurrentPattern($value).Current.Value -ceq 'unapplied-cpu-filter' -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep the question while checking both stacks'
    }
    Set-Field 'Ask a follow-up' ''
    Set-Field 'Filter changed call stacks' 'cold'
    Click 'Apply filter'
    $null = Wait-Until 'only a still-visible ranking can be inspected' {
        !(Find-Element 'Inspect CPU stack 2' $button) -and (Find-Element "Cited evidence${dot}1")
    }
}

function Review-CpuCallerComparison {
    $before = Join-Path $State 'private callers before.folded'
    $after = Join-Path $State 'private callers after.folded'
    [IO.File]::WriteAllText($before, "app;parse;lookup 30`napp;render;lookup 10`napp;idle;unrelated 60`n")
    [IO.File]::WriteAllText($after, "app;parse;lookup 20`napp;render;lookup 30`napp;new;lookup 10`napp;idle;unrelated 40`n")
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','cpu-profile','--file',$before,'--compare-with',$after)
    Click 'Compare by symbol'
    Set-Field 'Filter changed CPU symbols' 'lookup'
    Click 'Apply symbol filter'
    $dot = ' ' + [char]0xb7 + ' '
    $arrow = ' ' + [char]0x2192 + ' '
    $review = 'Review comparison with OpenRouter' + [char]0x2026
    $aggregate = "Self${dot}Before 40 samples (40.00%)${dot}After 60 samples (60.00%)${dot}+20.00 pp"
    $null = Wait-Until 'the filtered symbol is selected' { Find-Element $aggregate }
    Set-Field 'Filter changed CPU symbols' 'unapplied-symbol-draft'
    Click $review
    $symbolDraft = Wait-Until 'the aggregate review reflects the applied symbol filter' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $lines = $text.Replace("`r`n", "`n").Replace("`r", "`n")
            if ($lines.Contains("Selected symbol`nlookup`n$aggregate") -and $text.Contains("[symbol:1]")) { $text }
        }
    }
    foreach ($excluded in @('unapplied-symbol-draft','unrelated','private callers',"app${arrow}")) {
        if ($symbolDraft.Contains($excluded)) { throw "Symbol review unexpectedly included '$excluded'" }
    }
    Confirm-NoRequest 7
    Click 'Compare caller paths'
    Click 'Rank by inclusive change'
    $stack = "app${arrow}parse${arrow}lookup"
    $detail = "Inclusive${dot}Before 30 samples (30.00%)${dot}After 20 samples (20.00%)${dot}-10.00 pp"
    $path = Wait-Until 'the parse caller path can be selected' {
        Find-Element "-10.00 pp${dot}$stack" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $path.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the selected caller shows its inclusive change' { Find-Element $detail }
    Set-Field 'Exact CPU symbol for caller paths' 'unapplied-path-draft'
    Click $review
    $seed = Wait-Until 'the caller-path review shows the applied symbol, selection and ranking' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled -and (Find-Element $detail)) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $lines = $text.Replace("`r`n", "`n").Replace("`r", "`n")
            if ($text.Contains('CPU caller-path comparison') -and
                $text.Contains('3 of 3 caller paths changed for the exact symbol') -and
                $lines.Contains("Symbol across all callers`nlookup`n$aggregate") -and
                $lines.Contains("Selected caller path`n$stack`n") -and $text.Contains($detail) -and
                $text.Contains('ranked by absolute change in inclusive sample share') -and
                $text.Contains("app${arrow}render${arrow}lookup")) { $text }
        }
    }
    foreach ($excluded in @('unapplied-path-draft','unrelated','private callers before.folded','private callers after.folded')) {
        if ($seed.Contains($excluded)) { throw "Caller-path review unexpectedly included '$excluded'" }
    }
    Confirm-NoRequest 7
    $edited = $seed.Replace("`r`n", "`r").Replace("`n", "`r").Replace($stack, "app${arrow}[redacted caller]${arrow}lookup")
    Set-Field $preview $edited
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the revised caller evidence is ready to send' { Find-Element 'Send reviewed request' $button }
    Confirm-NoRequest 7
    [IO.File]::WriteAllText((Join-Path $State 'approved-cpu-callers'), $edited.Replace("`r", "`n"))
    Click 'Send reviewed request'
    $null = Wait-Until 'the caller review response and selected path remain visible' {
        (Find-Element "Cited evidence${dot}1") -and (Find-Element $detail)
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect CPU caller 1'
    $null = Wait-Until 'the first caller opens without applying the draft query' {
        (Find-Element "Inclusive${dot}Before 10 samples (10.00%)${dot}After 30 samples (30.00%)${dot}+20.00 pp") -and
            (Find-Element 'Exact CPU symbol for caller paths' $edit).GetCurrentPattern($value).Current.Value -ceq 'unapplied-path-draft'
    }
}

function Review-PacketComparison {
    $before = Join-Path $State 'private before.pcap'
    $after = Join-Path $State 'private after.pcap'
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','packet-capture','--file',$before,'--compare-with',$after)
    Select-NativeComboItem 'Conversation type' 'TCP and UDP ports'
    Set-Field 'Filter conversations' '192.0.2.41'
    $dot = ' ' + [char]0xb7 + ' '
    $arrow = ' ' + [char]0x2194 + ' '
    $pairLabel = "UDP${dot}192.0.2.41:49152${arrow}198.51.100.72:4321"
    $pair = Wait-Until 'the capture comparison shows the selected UDP endpoints' {
        Find-Element $pairLabel ([System.Windows.Automation.ControlType]::ListItem)
    }
    $pair.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the comparison has committed the UDP selection' {
        $action = Find-Element 'Open conversation in Wireshark' $button
        $action -and $action.Current.IsEnabled
    }
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $seed = Wait-Until 'the packet review shows only aggregates and the selected pair beside the comparison' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled -and (Find-Element $pairLabel)) {
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($text.Contains("Scope${dot}Whole captures") -and
                $text.Contains("Selected UDP pair${dot}Endpoint A port 49152${dot}Endpoint B port 4321") -and
                $text.Contains("Before${dot}A to B 3 packets") -and $text.Contains("After${dot}A to B 2 packets")) { $text }
        }
    }
    foreach ($excluded in @('192.0.2.41','198.51.100.72','private before.pcap','private after.pcap','private fixture packet payload')) {
        if ($seed.Contains($excluded)) { throw "Packet review unexpectedly included '$excluded'" }
    }
    Confirm-NoRequest 8
    $edited = $seed.Replace("`r`n", "`r").Replace("`n", "`r").Replace('49152', '[redacted]').Replace('busiest combined', '[removed]')
    Set-Field $preview $edited
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the edited packet evidence is ready to send' { Find-Element 'Send reviewed request' $button }
    Confirm-NoRequest 8
    [IO.File]::WriteAllText((Join-Path $State 'approved-packets'), $edited.Replace("`r", "`n"))
    Click 'Send reviewed request'
    $null = Wait-Until 'only the unchanged packet interval has a citation' {
        (Find-Element "Cited evidence${dot}1") -and (Find-Element $pairLabel)
    }
    Set-Field 'Ask a follow-up' 'Preserve this packet question'
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect packet interval +0.98304 to +1.015808 s'
    $null = Wait-Until 'the cited chart interval opens with the filter and question intact' {
        (Find-Element "Before interval${dot}1 packets${dot}58 captured bytes") -and
        (Find-Element "After interval${dot}0 packets${dot}0 captured bytes") -and
        (Find-Element 'Filter conversations' $edit).GetCurrentPattern($value).Current.Value -ceq '192.0.2.41' -and
        (Read-AnalysisField 'Ask a follow-up') -ceq 'Preserve this packet question'
    }
    Click 'Swap captures'
    $null = Wait-Until 'swapping the source files retires the old chart references' {
        !(Find-Element "Cited evidence${dot}1") -and (Find-Element 'Swap captures' $button).Current.IsEnabled
    }
    Confirm-NoRequest 9
}

function Review-LogComparison {
    $before = Join-Path $State 'private before journal.txt'
    $after = Join-Path $State 'private after journal.txt'
    $header = "w11term SSH log snapshot`nSSH private-user@private-host:2233`nSystemd journal for private-service.service`nRecent entries`nOriginal log timestamps`n`n"
    $expanded = 'review-zeta redact-log-secret'
    [IO.File]::WriteAllText($before, $header + "review-alpha`n$expanded`nprivate-unmatched-message`n")
    [IO.File]::WriteAllText($after, $header + "review-alpha`nreview-alpha`n$expanded`n$expanded`nprivate-unmatched-message`nprivate-unmatched-message`n")
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$before,'--compare-with',$after)
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    Click 'Swap Before and After logs'
    Set-Field 'Filter log messages' 'review-'
    Click 'Apply message filter'
    $dot = ' ' + [char]0xb7 + ' '
    $dash = [char]0x2013
    $minus = [char]0x2212
    $page = "Messages 1${dash}2 of 2"
    $null = Wait-Until 'the swapped log comparison applies the message filter' {
        (Find-Element $page) -and (Find-Element "Frequency changed${dot}Before 2${dot}After 1${dot}Change ${minus}1")
    }
    Set-NativeExpansion $expanded $true
    $firstLines = "First entry${dot}Before line 3${dot}After line 2"
    $null = Wait-Until 'the expanded message brings its source lines into the comparison' {
        Find-Element $firstLines
    }
    (Wait-CheckBox 'Last occurrence' Off).Toggle()
    $lastLines = "Last entry${dot}Before line 4${dot}After line 2"
    $null = Wait-Until 'the last occurrence is selected for review' { Find-Element $lastLines }
    Set-Field 'Filter log messages' 'private-unapplied-query'
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $seed = Wait-Until 'the review has the filtered page and expanded evidence in swapped order' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled -and (Find-Element $lastLines)) {
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($text.Contains('SSH log comparison') -and
                $text.Contains("Rows 1${dash}2 of 2 matching rows") -and
                $text.Contains("Before 2${dot}After 1${dot}First lines Before 3, After 2") -and
                $text.Contains("Last lines Before 2, After 1${dot}[before:2]") -and
                $text.Contains('An applied message filter limits these results.') -and
                $text.IndexOf($expanded, [StringComparison]::Ordinal) -ge 0 -and
                $text.IndexOf($expanded, [StringComparison]::Ordinal) -lt
                    $text.IndexOf('review-alpha', [StringComparison]::Ordinal)) { $text }
        }
    }
    foreach ($excluded in @('private before journal.txt','private after journal.txt','private-host',
            'private-user','private-service.service','private-unmatched-message','private-unapplied-query')) {
        if ($seed.Contains($excluded)) { throw "Log review unexpectedly included '$excluded'" }
    }
    Confirm-NoRequest 9
    $edited = $seed.Replace("`r`n", "`r").Replace("`n", "`r").Replace('redact-log-secret', '[redacted]').Replace('[after:1]', '')
    Set-Field $preview $edited
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the edited log evidence is ready to send' { Find-Element 'Send reviewed request' $button }
    Confirm-NoRequest 9
    [IO.File]::WriteAllText((Join-Path $State 'approved-log-comparison'), $edited.Replace("`r", "`n"))
    Click 'Send reviewed request'
    $null = Wait-Until 'the reply leaves the filtered comparison and expanded row visible' {
        (Find-Element "Cited evidence${dot}4") -and (Find-Element $lastLines) -and (Find-Element $page)
    }
    Set-Field 'Ask a follow-up' 'Keep this question while inspecting the source'
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'both last occurrences and no removed references' {
        (Find-Element 'Inspect reviewed Before log line 2' $button) -and
            !(Find-Element 'Inspect reviewed After log line 1' $button)
    }
    Click 'Inspect reviewed Before log line 4'
    $null = Wait-Until 'last entry links to the end of the occurrence list' {
        (Find-Element 'Opened at line 4') -and (Find-Element 'Previous occurrence of compared message' $button)
    }
    Click 'Previous occurrence of compared message'
    $null = Wait-Until 'the previous occurrence is available from the cited endpoint' { Find-Element 'Showing line 3' }
    Click 'Return to SSH log comparison'
    $null = Wait-Until 'return retains the last occurrence selection' { Find-Element $lastLines }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect reviewed Before log line 3'
    $null = Wait-Until 'Before opens the first occurrence on the reviewed side' {
        (Find-Element 'Opened at line 3') -and (Find-Element 'Next occurrence of compared message' $button)
    }
    Click 'Return to SSH log comparison'
    $null = Wait-Until 'the filtered log and draft survive inspection' {
        (Find-Element $lastLines) -and (Find-Element $page) -and
            (Read-AnalysisField 'Ask a follow-up') -eq 'Keep this question while inspecting the source'
    }
    Click 'Swap Before and After logs'
    $null = Wait-Until 'the sidebar changes capture order again' {
        Find-Element "Frequency changed${dot}Before 1${dot}After 2${dot}Change +1"
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect reviewed After log line 2'
    $null = Wait-Until 'After still references the source reviewed as After' {
        (Find-Element 'Opened at line 2') -and !(Find-Element 'Next occurrence of compared message' $button)
    }
    Click 'Return to SSH log comparison'
    $null = Wait-Until 'the comparison returned' { Find-Element $page }
    Set-Field 'Ask a follow-up' ''
}

function Review-WatchComparison {
    $archive = Join-Path $State 'private rollout comparison.json'
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','group-health-watch-comparison','--file',$archive)
    Select-NativeComboItem 'Filter watch host evidence' 'Regressed' -Close
    (Wait-CheckBox 'Show peak increases' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'only the regressed rollout host is shown with its peaks' {
        (Find-Element 'Showing 1 of 3 hosts') -and
            (Find-Element "Inspect After 1 min load peak in round 2 for Private amber${dot}ops@private-amber:2201")
    }
    Click ('Review watch comparison with OpenRouter' + [char]0x2026)
    $seed = Wait-Until 'the review separates the shown host from the full rollout gates' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled -and (Find-Element 'Showing 1 of 3 hosts')) {
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($text.Contains('SSH Health watch comparison') -and
                $text.Contains("1 of 3 hosts shown${dot}1 included") -and
                $text.Contains('Gates use the full comparison.') -and
                $text.Contains("Regression gate${dot}Regressed${dot}Verified pairs 2${dot}Regressions 1${dot}Unresolved 1") -and
                $text.Contains("Shown host 1${dot}Regressed${dot}Before Passed${dot}After Exceeded") -and
                $text.Contains("After peak${dot}1 min load 8.500${dot}round 2")) { $text }
        }
    }
    if ($seed -match 'private|2026-07-10|0\.125|Shown host 2') {
        throw 'The rollout review unexpectedly included identities, absolute timestamps, or unshown host measurements'
    }
    Confirm-NoRequest 10
    $edited = $seed.Replace("`r`n", "`r").Replace("`n", "`r").Replace('8.500', '[reviewed delta]')
    Set-Field $preview $edited
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the edited rollout evidence is ready to send' { Find-Element 'Send reviewed request' $button }
    Confirm-NoRequest 10
    [IO.File]::WriteAllText((Join-Path $State 'approved-watch-comparison'), $edited.Replace("`r", "`n"))
    Click 'Send reviewed request'
    $null = Wait-Until 'the reply leaves the filtered rollout comparison visible' {
        (Find-Element "Cited evidence${dot}2") -and (Find-Element 'Showing 1 of 3 hosts')
    }
    Set-Field 'Ask a follow-up' 'How long did this last?'
    Select-NativeComboItem 'Filter watch host evidence' 'Gaps in either watch' -Close
    $null = Wait-Until 'the current list has a different first host' {
        Find-Element "Compare watch history for Private cobalt${dot}ops@private-cobalt:2203" $button
    }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'only reviewed host and unedited Before peak are linked' {
        (Find-Element ('Cited evidence' + $dot + '2')) -and
            (Find-Element "Inspect watch host 1${dot}Before round 1" $button) -and
            !(Find-Element "Inspect watch host 1${dot}After round 2" $button)
    }
    Click 'Inspect watch host 1'
    $null = Wait-Until 'original host history opens despite a changed filter' {
        (Find-Element 'Watch host history comparison') -and
            (Find-Element "Private amber${dot}ops@private-amber:2201")
    }
    Click 'Back to watch comparison'
    $null = Wait-Until 'the active evidence filter survived the jump' {
        Find-Element "Compare watch history for Private cobalt${dot}ops@private-cobalt:2203" $button
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click "Inspect watch host 1${dot}Before round 1"
    $null = Wait-Until 'the cited Before round is selected without changing the question' {
        $round = Find-Element 'Saved Health watch round' ([System.Windows.Automation.ControlType]::ComboBox)
        $question = Find-Element 'Ask a follow-up' $edit
        if ($round -and $question) {
            $selected = @($round.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq "Round 1${dot}Passed" -and
                (Find-Element "Before watch${dot}private before watch.json") -and
                $question.GetCurrentPattern($value).Current.Value -ceq 'How long did this last?'
        }
    }
    Click 'Back to watch comparison'
    Set-Field 'Ask a follow-up' ''
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','group-health-watch-comparison','--file',$archive)
    $null = Wait-Until 'opening the same archive again retires old watch links' {
        (Find-Element 'Showing 3 of 3 hosts') -and !(Find-Element 'Cited evidence')
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', '"Palette PowerShell"', '--cols', '120', '--rows', '24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    # The startup review uses UI Automation for selection. Keyboard entry is
    # exercised after the request form and the SSH viewport are open.
    Invoke-NativeMenuAction 'Tab menu' ('Command palette' + [char]0x2026 + '    F7')
    Set-Field 'Search commands' $draft
    Invoke-PaletteResult $draft
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'Windows-protected OpenRouter key was saved' {
        Find-Element 'OpenRouter API key saved'
    }
    $credential = Join-Path $env:W11TERM_DATA_DIR 'openrouter-key.dpapi'
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($credential)).Contains($providerKey)) {
        throw 'The OpenRouter key was written in plaintext'
    }
    Confirm-NoRequest 0

    Click 'Refresh model catalog'
    $null = Wait-Until 'fixture model catalog loaded' { Find-Element 'Loaded 3 OpenRouter models' }
    $catalogName = 'OpenRouter model catalog'
    $catalogType = [System.Windows.Automation.ControlType]::ComboBox
    $selection = [System.Windows.Automation.SelectionPattern]::Pattern
    $modelLabel = 'Nightly Build ' + [char]0xb7 + ' fixture/model'
    Set-Field 'Filter OpenRouter models' 'nght ^fixture !small'
    $null = Wait-Until 'name abbreviation and provider filter leave one model' {
        Find-Element '1 of 3 models'
    }
    Select-NativeComboItem $catalogName $modelLabel -Close
    $null = Wait-Until 'selecting the catalog model fills its exact ID in the manual field' {
        try {
            $picker = Find-Element $catalogName $catalogType
            $field = Find-Element 'OpenRouter model ID' $edit
            if ($picker -and $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'fixture/model') {
                $selected = $picker.GetCurrentPattern($selection).Current.GetSelection()
                $selected.Count -eq 1 -and $selected[0].Current.Name -ceq $modelLabel
            }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            # Selection can remount native elements before the next view is ready.
        }
    }
    Set-Field 'Filter OpenRouter models' 'no-such-model'
    $null = Wait-Until 'empty results preserve the explicit model ID' {
        (Find-Element '0 of 3 models') -and !(Find-Element $catalogName $catalogType).Current.IsEnabled -and
            (Find-Element 'OpenRouter model ID' $edit).GetCurrentPattern($value).Current.Value -ceq 'fixture/model'
    }
    Set-Field 'Filter OpenRouter models' ''
    $null = Wait-Until 'clearing the search restores the same model at its new index' {
        $picker = Find-Element $catalogName $catalogType
        (Find-Element '3 of 3 models') -and $picker -and
            $picker.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq $modelLabel
    }
    Set-Field 'OpenRouter model ID' 'fixture/custom'
    $null = Wait-Until 'a custom model clears the catalog selection' {
        $picker = Find-Element $catalogName $catalogType
        $picker -and $picker.GetCurrentPattern($selection).Current.GetSelection().Count -eq 0
    }
    Set-Field $preview 'unapproved draft'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the request review accepts the custom model' {
        (Find-Element 'Model fixture/custom') -and (Find-Element 'Send reviewed request' $button)
    }
    Confirm-NoRequest 1
    Set-Field 'Filter OpenRouter models' 'alpha'
    $null = Wait-Until 'filtering does not change the approved custom model' {
        (Find-Element '1 of 3 models') -and (Find-Element 'Model fixture/custom') -and
            (Find-Element 'Send reviewed request' $button)
    }
    Confirm-NoRequest 1
    Set-Field 'OpenRouter model ID' 'fixture/model'
    $null = Wait-Until 'switching models invalidates the custom model review' {
        !(Get-ReviewedInput) -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Save OpenRouter settings'
    $null = Wait-Until 'the selected model is saved' { Find-Element 'OpenRouter settings saved' }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review shows the exact destination and model' {
        (Find-Element "Destination http://127.0.0.1:$($env:W11TERM_OPENROUTER_FIXTURE_PORT)/api/v1/chat/completions") -and
            (Find-Element 'Model fixture/model')
    }
    Confirm-NoRequest 1
    Set-Field $preview "approved edit`rwith a second line"
    $null = Wait-Until 'editing removes the old snapshot and invalidates the active Send action' {
        !(Get-ReviewedInput) -and !(Find-Element 'Send reviewed request' $button)
    }
    Confirm-NoRequest 1

    Click 'Review OpenRouter request'
    Click 'Send reviewed request'
    $reply = "Set-Content -LiteralPath '" + (Join-Path $State 'executed-provider-reply') + "' -Value ran"
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'shell-looking response and token usage are displayed' {
        (Find-Element $reply) -and (Find-Element "Tokens 17 input${dot}7 output${dot}24 total")
    }
    if (Test-Path -LiteralPath (Join-Path $State 'executed-provider-reply')) {
        throw 'The provider response was executed in PowerShell'
    }
    Click 'Edit evidence and start over'
    Set-Field $preview 'try provider rejection'
    Click 'Review OpenRouter request'
    Click 'Send reviewed request'
    $null = Wait-Until 'provider refusal reports the privacy policy' {
        Find-Element 'OpenRouter could not route the selected model under the requested privacy policy (HTTP 404)'
    }
    if (Find-Element 'private provider diagnostics') { throw 'The raw provider error was displayed' }

    Set-Field $preview 'cancel after receipt'
    Click 'Review OpenRouter request'
    Click 'Send reviewed request'
    $null = Wait-Until 'provider receives the final request' { Test-Path -LiteralPath (Join-Path $State 'openrouter-request-3') }
    Click 'Stop waiting'
    $null = Wait-Until 'cancelled state is displayed' { Find-Element 'Stopped waiting for OpenRouter.' }
    [IO.File]::WriteAllText((Join-Path $State 'openrouter-cancel-seen'), '')
    $null = Wait-Until 'provider attempted to deliver the late response' {
        Test-Path -LiteralPath (Join-Path $State 'openrouter-late-sent')
    }
    if (Find-Element 'late fixture reply') { throw 'Cancellation allowed a late response' }
    Review-VisibleSshPane
    Review-SyscallComparison
    Review-CpuComparison
    Review-CpuCallerComparison
    Review-PacketComparison
    Review-LogComparison
    Review-WatchComparison
    Review-CommandOutput
    Review-LastCommand
    $library = Join-Path $env:W11TERM_DATA_DIR 'openrouter-analyses.dpapi'
    if (Test-Path -LiteralPath $library) { throw 'The app saved conversations without a user action' }
    Set-Field 'Ask a follow-up' 'unsent-sentinel'
    Click ('Save analysis' + [char]0x2026)
    Set-Field 'Analysis name' 'Retry investigation'
    Click 'Save protected copy'
    $null = Wait-Until 'Windows protected the saved conversation' {
        (Find-Element 'Analysis saved for this Windows user') -and (Test-Path -LiteralPath $library)
    }
    $bytesOnDisk = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($library))
    foreach ($text in 'Retry investigation','Why did this retry fail?','private retry','attachment reviewed',$providerKey) {
        if ($bytesOnDisk.Contains($text)) { throw 'The saved analysis contains plaintext' }
    }
    Confirm-NoRequest 16
} finally {
    Close-FixtureApp $app
}

# Use the palette in a fresh process without the SSH pane. Startup title
# changes can dismiss the window menu before UI Automation opens its submenu.
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', '"Palette PowerShell"', '--cols', '120', '--rows', '24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'reopen.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76 # F7 opens the palette. Use UI Automation like the first launch.
    Set-Field 'Search commands' 'Saved OpenRouter analyses'
    Invoke-PaletteResult 'Saved OpenRouter analyses'
    Set-Field 'Search saved analyses' 'nomatches-9087'
    $null = Wait-Until 'unmatched analyses are hidden' { Find-Element 'No matching saved analyses' }
    Set-Field 'Search saved analyses' 'ATTACHMENT REVIEWED'
    $null = Wait-Until 'body text stays out of normal library search' { Find-Element 'No matching saved analyses' }
    (Wait-CheckBox 'Search transcript text' Off).Toggle()
    $null = Wait-CheckBox 'Search transcript text' On
    $null = Wait-Until 'reply search locates an offline copy with a turn excerpt' {
        $item = Find-Element 'Open saved analysis Retry investigation' $button
        if (!$item) { return $false }
        $names = $item.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name }
        $names -like '*Reply 3*attachment reviewed*'
    }
    Set-Field 'Search saved analyses' 'unsent-sentinel'
    $null = Wait-Until 'unsent text is absent from the library' { Find-Element 'No matching saved analyses' }
    Set-Field 'Search saved analyses' '[redacted]'
    $null = Wait-Until 'an attachment matches literal brackets' { Find-Element 'Open saved analysis Retry investigation' $button }
    Set-Field 'Search saved analyses' 'follow-up answered'
    $null = Wait-Until 'second response appears in search' {
        $item = Find-Element 'Open saved analysis Retry investigation' $button
        if (!$item) { return $false }
        $names = $item.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name }
        $names -like '*Reply 2*follow-up answered*'
    }
    Click 'Preview saved analysis Retry investigation'
    $null = Wait-Until 'read-only preview goes straight to the matching reply' {
        (Find-Element 'Reply 2 of 3') -and (Find-Element 'follow-up answered') -and
        !(Find-Element 'Ask a follow-up' $edit) -and !(Find-Element 'Review command' $button)
    }
    Click 'Previous saved reply'
    $null = Wait-Until 'first reply includes the initial question' {
        (Find-Element 'Reply 1 of 3') -and (Find-Element 'Why did this retry fail?') -and
            !(Find-Element 'Previous saved reply' $button).Current.IsEnabled
    }
    Click 'Next saved reply'
    $null = Wait-Until 'second reply again' { Find-Element 'Reply 2 of 3' }
    Click 'Next saved reply'
    $null = Wait-Until 'last reply includes its attachment' {
        (Find-Element 'Reply 3 of 3') -and (Find-Element 'Attached command output') -and
            !(Find-Element 'Next saved reply' $button).Current.IsEnabled
    }
    Click 'Back to results'
    $null = Wait-Until 'returned to the same search' {
        $field = Find-Element 'Search saved analyses' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'follow-up answered'
    }
    Confirm-NoRequest 16
    (Wait-CheckBox 'Search transcript text' On).Toggle()
    $null = Wait-CheckBox 'Search transcript text' Off
    Set-Field 'Search saved analyses' '^retry invst'
    Click 'Preview saved analysis Retry investigation'
    Click 'Open conversation'
    $null = Wait-Until 'the conversation reopened with no draft, approval, SSH binding or execution' {
        $question = Find-Element 'Ask a follow-up' $edit
        $question -and !$question.GetCurrentPattern($value).Current.Value -and
            (Find-Element 'attachment reviewed') -and (Find-Element 'Attached command output') -and
            !(Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Attach latest command output' $button)
    }
    Confirm-NoRequest 16
    Click 'Reuse a question'
    Set-Field 'Search questions' 'unsent-sentinel'
    $null = Wait-Until 'the unsent draft stays out of the picker' { Find-Element 'No matching questions' }
    Set-Field 'Search questions' 'saved ^why'
    Click 'Preview question Why did this retry fail?'
    $null = Wait-Until 'found the submitted question in the protected copy' {
        (Find-Element 'Why did this retry fail?') -and ((Get-NativeTextLabels) -like 'Saved * Retry investigation')
    }
    Click 'Back to questions'
    Click 'Preview question Why did this retry fail?'
    Click 'Use question'
    $null = Wait-Until 'only the question is drafted and the answer stays in place' {
        (Read-AnalysisField 'Ask a follow-up') -ceq 'Why did this retry fail?' -and
            (Find-Element 'attachment reviewed') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'there is a pending approval' { Find-Element 'Send reviewed request' $button }
    Click 'Reuse a question'
    Click 'Preview question Which checks are read-only?'
    Click 'Append to question'
    $null = Wait-Until 'appending keeps text and clears the earlier approval' {
        (Read-AnalysisField 'Ask a follow-up') -like 'Why did this retry fail?*Which checks are read-only?' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Confirm-NoRequest 16
    Set-Field 'Ask a follow-up' 'Summarize the saved results'
    Click 'Saved analyses'
    Click 'Preview saved analysis Retry investigation'
    Click 'Back to results'
    Click 'Back to analysis'
    $null = Wait-Until 'checking another answer preserved the unsent follow-up' {
        $field = Find-Element 'Ask a follow-up' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'Summarize the saved results'
    }
    Click 'Review follow-up'
    $null = Wait-Until 'pending review before quoting a local match' { Find-Element 'Send reviewed request' $button }
    Click 'Saved analyses'
    (Wait-CheckBox 'Search transcript text' Off).Toggle()
    $null = Wait-CheckBox 'Search transcript text' On
    Set-Field 'Search saved analyses' '3 MiB'
    Click 'Preview saved analysis Retry investigation'
    $null = Wait-Until 'the matching table row can be quoted separately' {
        (Find-Element 'Reply 1 of 3') -and (Find-Element 'Quote matching lines' $button)
    }
    Click 'Next saved reply'
    $null = Wait-Until 'other replies do not inherit the quote action' {
        (Find-Element 'Reply 2 of 3') -and !(Find-Element 'Quote matching lines' $button)
    }
    Click 'Previous saved reply'
    Click 'Quote matching lines'
    $null = Wait-Until 'only the matching passage is attached with omission markers and the unsent question' {
        $field = Find-Element $preview $edit
        if ($field) {
            $text = $field.GetCurrentPattern($value).Current.Value
            $text.Contains('[Excerpt from lines 5' + [char]0x2013 + '9]') -and
                $text.Contains('[Earlier text omitted]') -and $text.Contains('[Later text omitted]') -and
                $text.Contains('| 22 | 3 MiB |') -and $text -notmatch 'Exit status|probe failed|private retry' -and
                (Read-AnalysisField 'Ask a follow-up') -ceq 'Summarize the saved results' -and
                !(Find-Element 'Send reviewed request' $button)
        }
    }
    Confirm-NoRequest 16
    Click 'Remove saved excerpt'
    $null = Wait-Until 'removing the excerpt restores the original question alone' { !(Find-Element $preview $edit) }
    Click 'Review follow-up'
    Confirm-NoRequest 16
    Click 'Send reviewed request'
    $null = Wait-Until 'continued the same analysis after restarting' { Find-Element 'saved results summarized' }
    Click 'Saved analyses'
    Click 'Preview saved analysis Retry investigation'
    Click 'Previous saved reply'
    $null = Wait-Until 'rename starts on an earlier reply' { Find-Element 'Reply 2 of 3' }
    Click 'Rename saved analysis'
    Set-Field 'New analysis name' '   '
    $null = Wait-Until 'an empty name explains why rename is disabled' {
        (Find-Element 'Choose a single-line name of up to 96 characters') -and
            !(Find-Element 'Rename' $button).Current.IsEnabled
    }
    Click 'Cancel'
    $null = Wait-Until 'cancel preserves the copy and current reply' {
        (Find-Element 'Retry investigation') -and (Find-Element 'Reply 2 of 3')
    }
    Click 'Rename saved analysis'
    Set-Field 'New analysis name' 'Retry investigation continued'
    Click 'Rename'
    $null = Wait-Until 'renaming retains the preview position' {
        (Find-Element 'Saved analysis renamed on this PC') -and
            (Find-Element 'Retry investigation continued') -and (Find-Element 'Reply 2 of 3')
    }
    Click 'Back to results'
    $null = Wait-Until 'only the new name remains' {
        (Find-Element 'Open saved analysis Retry investigation continued' $button) -and
            !(Find-Element 'Open saved analysis Retry investigation' $button)
    }
    Click 'Back to analysis'
    Confirm-NoRequest 17
    Set-Field 'Ask a follow-up' 'unsent-on-update'
    $beforeUpdate = [Convert]::ToBase64String([IO.File]::ReadAllBytes($library))
    $save = 'Save analysis' + [char]0x2026
    Click $save
    $null = Wait-Until 'the review identifies the existing local copy and one additional reply' {
        ((Get-NativeTextLabels) -like 'Add 1 reply to *Retry investigation continued*') -and (Find-Element 'Update saved copy' $button)
    }
    Click ('Save as' + [char]0x2026)
    $null = Wait-Until 'a new local name or remote export remains available' {
        (Find-Element 'Analysis name' $edit) -and (Find-Element 'Save protected copy' $button)
    }
    Click 'Cancel'
    if ($beforeUpdate -cne [Convert]::ToBase64String([IO.File]::ReadAllBytes($library))) { throw 'Cancellation changed the stored copy' }
    Click $save
    Click 'Update saved copy'
    $null = Wait-Until 'a local update preserves the unsent question' {
        (Find-Element 'Saved analysis updated on this PC') -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'unsent-on-update'
    }
    Confirm-NoRequest 17
    Click 'Saved analyses'
    Click 'Preview saved analysis Retry investigation continued'
    $null = Wait-Until 'the updated copy has four replies under the new name' {
        (Find-Element 'Reply 4 of 4') -and (Find-Element 'saved results summarized')
    }
    Click 'Back to results'
    Click 'Delete saved analysis Retry investigation continued'
    Click 'Cancel'
    Click 'Delete saved analysis Retry investigation continued'
    Click 'Delete saved copy'
    $null = Wait-Until 'delete removed just the stored copy' {
        (Find-Element 'Saved copy deleted') -and !(Find-Element 'Open saved analysis Retry investigation continued' $button)
    }
    Click 'Back to analysis'
    $null = Wait-Until 'the open conversation survived deletion' { Find-Element 'saved results summarized' }
    Set-Field 'Ask a follow-up' 'Investigate another cause'
    Click 'Review follow-up'
    $null = Wait-Until 'full conversation is ready to send' { Find-Element 'Send reviewed request' $button }
    Set-NativeExpansion 'Instructions to the model' $true
    Set-NativeExpansion 'Instructions to the model' $false
    Set-NativeExpansion 'Original input' $true
    Set-NativeExpansion 'Earlier replies' $true
    Click 'Branch from reply 1'
    $null = Wait-Until 'the branch keeps the question and discards later replies and approval' {
        (Find-Element 'Branched from reply 1. The original is in Recent analyses.') -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Investigate another cause' -and
            !(Find-Element 'Send reviewed request' $button) -and !(Find-Element 'saved results summarized') -and
            !(Find-Element 'Attached command output') -and !(Find-Element 'Attach latest command output' $button)
    }
    Click 'Review follow-up'
    Confirm-NoRequest 17
    Click 'Send reviewed request'
    $null = Wait-Until 'the shorter history reached the fixture' { Find-Element 'alternative reviewed' }
    Click 'Recent analyses'
    $original = Wait-Until 'the four-reply original remains available' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
            Where-Object { $_.Current.Name -like '*Why did this retry fail*4 replies' } | Select-Object -First 1
    }
    Invoke-Button $original
    $null = Wait-Until 'the entire original reopens' { Find-Element 'saved results summarized' }
    Click 'Model settings'
    Click 'Remove OpenRouter key'
    $null = Wait-Until 'saved key is removed' { Find-Element 'Saved OpenRouter API key removed' }
    if ((Find-Element 'late fixture reply') -or (Test-Path -LiteralPath $credential)) {
        throw 'Cancellation allowed a late response or the key was not removed'
    }
} catch {
    [Console]::Error.WriteLine($_.ScriptStackTrace)
    throw
} finally {
    Close-FixtureApp $app
}
