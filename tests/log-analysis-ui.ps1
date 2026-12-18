param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
function Get-Draft {
    Read-AnalysisField 'OpenRouter request preview'
}
function Invoke-LogTrim([string]$Choice) {
    # The UIA flyout can be enumerated before WinUI shows its items.
    # Invoke only the visible choice, once, and let it close before
    # looking for controls in the updated editor.
    Invoke-Button (Get-ScrollableMenuAction 'Trim log context' $Choice -VisibleItem)
    $null = Wait-Until "trim menu to close after '$Choice'" {
        !(Find-Element $Choice ([System.Windows.Automation.ControlType]::MenuItem) -Visible)
    }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',(Join-Path $State 'private-log.txt'),'--line','1015')
    Click ('Explain log entry with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'the retained line has original numbers and limited context' {
        $text = Get-Draft
        $text -and $text.Contains('1015: private-event 1015') -and $text.Contains('1018: record 1018') -and
            $text -notmatch 'private-user|private-log|record 1019|record 1011'
    }
    Set-Field 'Log line number' '1044'
    Click 'Go to line'
    $null = Wait-Until 'navigating leaves the first excerpt intact' {
        (Find-Element 'Showing line 1044') -and (Get-Draft).Contains('1015: private-event 1015')
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'What happened here?'
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'private-event'
    Click 'Replace all'
    $null = Wait-Until 'redaction applied with Undo available before trimming' {
        (Get-Draft).Contains('1015: [redacted] 1015') -and (Find-Element 'Undo redaction' $button).Current.IsEnabled
    }
    Invoke-LogTrim 'Keep line 1015 only'
    $null = Wait-Until 'single-line trim applied to the original selection after navigation' {
        (Get-Draft).Contains('Page excerpt, line 1015.') -and !(Find-Element 'Trim log context' $button)
    }
    $null = Wait-Until 'trimmed line stays redacted without neighboring records' {
        $text = Get-Draft
        $text.Contains('1015: [redacted] 1015') -and $text -notmatch 'private-event|record'
    }
    $null = Wait-Until 'trimming disables Undo so it cannot restore untrimmed evidence' {
        $undo = Find-Element 'Undo redaction' $button
        $undo -and !$undo.Current.IsEnabled
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'ready for explicit approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'review returned to the conversation' {
        (Find-Element 'Log review received') -and (Find-Element 'Ask a follow-up' $edit)
    }
    $attach = 'Attach log line 1044 to follow-up'
    if ((Find-Element 'Attach latest command output' $button) -or (Get-NativeTextLabels) -like 'Go to source pane *') {
        throw 'An offline snapshot acquired a shell target'
    }
    Set-Field 'Ask a follow-up' 'Are these related?'
    Click 'Review follow-up'
    $null = Wait-Until 'plain follow-up staged' { Find-Element 'Send reviewed request' $button }
    Click $attach
    $null = Wait-Until 'adding the selected line retains the question and requires another review' {
        $text = Get-Draft
        $question = Find-Element 'Ask a follow-up' $edit
        $text -and $text.Contains('1044: record 1044') -and $question -and
            $question.GetCurrentPattern($value).Current.Value -ceq 'Are these related?' -and
            !(Find-Element $attach $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up reviewed with the attachment' { Find-Element 'Send reviewed request' $button }
    Invoke-LogTrim ('Keep lines 1043' + [char]0x2013 + '1045')
    $null = Wait-Until 'trimming the attachment keeps one neighbor per side and revokes the review' {
        $text = Get-Draft
        $text -and $text.Contains('1043: record 1043') -and $text.Contains('1045: record 1045') -and
            $text -notmatch 'record 1042|record 1046' -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'the shorter follow-up is ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the original log still accepts attachments' {
        (Find-Element 'Cited evidence') -and (Find-Element $attach $button)
    }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'references include approved rows from both excerpts only' {
        (Find-Element ('Cited evidence ' + [char]0xb7 + ' 2')) -and
            (Find-Element 'Inspect log line 1015' $button) -and (Find-Element 'Inspect log line 1045' $button) -and
            !(Find-Element 'Inspect log line 1016' $button) -and !(Find-Element 'Inspect log line 1046' $button) -and
            !(Find-Element 'Inspect log line 1030' $button) -and !(Find-Element 'Inspect log line 9999' $button)
    }
    Set-Field 'Ask a follow-up' 'Keep this draft'
    Click 'Inspect log line 1015'
    $null = Wait-Until 'a cited original is highlighted without disturbing the draft or attaching it' {
        $question = Find-Element 'Ask a follow-up' $edit
        (Find-Element 'Showing line 1015') -and (Find-Element 'Attach log line 1015 to follow-up' $button) -and
            $question -and $question.GetCurrentPattern($value).Current.Value -ceq 'Keep this draft'
    }
    Click 'Inspect log line 1045'
    $null = Wait-Until 'a line cited from the follow-up opens on its indexed page' {
        (Find-Element 'Showing line 1045') -and (Find-Element 'Attach log line 1045 to follow-up' $button)
    }
    Set-Field 'Log line number' '1016'
    Click 'Go to line'
    Click 'Attach log line 1016 to follow-up'
    $null = Wait-Until 'an adjacent event does not reintroduce the unredacted source row' {
        $text = Get-Draft
        $text -and $text.Contains('1015: [withheld here]') -and $text.Contains('1016: record 1016') -and
            !$text.Contains('private-event') -and !(Find-Element 'Send reviewed request' $button)
    }
    Invoke-LogTrim ('Keep lines 1015' + [char]0x2013 + '1017')
    $null = Wait-Until 'the reduced overlap still withholds the original' {
        $text = Get-Draft
        $text -and $text.Contains('1015: [withheld here]') -and !$text.Contains('record 1018')
    }
    Set-Field 'Ask a follow-up' 'What happened next?'
    Click 'Review follow-up'
    $null = Wait-Until 'overlapping excerpt reviewed' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-2'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the provider saw only the protected overlap' { Find-Element 'Adjacent event received' }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',(Join-Path $State 'private-log.txt'),'--line','1044')
    $null = Wait-Until 'reloading the same path breaks the link even on the same line' {
        (Find-Element 'Opened at line 1044') -and (Find-Element 'Attached log excerpt') -and
            (Find-Element 'Copy log entry' $button) -and !(Find-Element $attach $button) -and
            !(Find-Element 'Cited evidence')
    }
} finally { Close-FixtureApp $app }
