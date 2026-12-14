param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$menu = 'Logs around sample' + [char]0x2026
$attach = "Attach selected interval${dot}Latest"

function Return-Analysis {
    $tab = Wait-Until 'the original analysis tab' {
        Find-Element 'OpenRouter assistance' ([System.Windows.Automation.ControlType]::TabItem)
    }
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
}

function Get-Draft {
    $field = Find-Element 'OpenRouter request preview' $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}

function Open-Journal {
    $null = Control @('focus-pane','--pane',"$remote")
    Invoke-Button (Get-ScrollableMenuAction $menu 'System journal' -VisibleItem)
    $null = Wait-Until 'a matching journal window' { (Read-DisplayedHealthLog $window) -like '*worker stalled*' }
}

function Show-History {
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',(Join-Path $State 'history.json'))
    Set-NativeExpansion 'Inspect interval' $true
    $null = Wait-Until 'a measured interval' { Find-Element "Total CPU${dot}84%" }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '145', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Show-History
    Click ('Review interval with OpenRouter' + [char]0x2026)
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    if (Find-Element $menu $button) { throw 'A draft without a reply linked a background SSH pane' }
    Set-Field 'Question or context (optional)' 'Which evidence should I check next?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'first review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'a cited sample' { (Find-Element $attach $button) -and (Find-Element 'Cited evidence') }
    Set-Field 'Ask a follow-up' 'What caused this spike?'

    Open-Journal
    Click 'Back to interval'
    $null = Wait-Until 'the exact sample returns' { Find-Element $menu $button }
    Return-Analysis
    $null = Wait-Until 'chart links and the unsent question survive a journal visit' {
        $question = Find-Element 'Ask a follow-up' $edit
        (Find-Element $attach $button) -and (Find-Element 'Cited evidence') -and
            $question -and $question.GetCurrentPattern($value).Current.Value -ceq 'What caused this spike?'
    }
    Open-Journal
    Set-Field 'Log line number' '3'
    Click 'Go to line'
    Click 'Attach log line 3 to Health analysis'
    $null = Wait-Until 'read the paused journal beside the analysis' {
        (Find-Element 'SSH log snapshot') -and (Find-Element 'Back to interval' $button) -and (Find-Element 'Ask a follow-up' $edit)
    }
    $null = Wait-Until 'the journal excerpt requires separate approval and keeps the question' {
        $text = Get-Draft
        $question = Find-Element 'Ask a follow-up' $edit
        $text -and $text.Contains("Health log 1${dot}System journal") -and $text.Contains('3: worker stalled') -and
            $question -and $question.GetCurrentPattern($value).Current.Value -ceq 'What caused this spike?' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'private-marker'
    Click 'Replace all'
    $null = Wait-Until 'sensitive event removed' { (Get-Draft).Contains('2: [redacted] nearby event') }
    $null = Control @('focus-pane','--pane',"$remote")
    $null = Wait-Until 'the journal cannot replace an existing attachment' {
        (Find-Element 'Copy log entry' $button) -and !(Find-Element 'Attach log line 3 to Health analysis' $button)
    }
    Return-Analysis
    $null = Wait-Until 'the redacted draft survives a visit to the source' {
        $text = Get-Draft
        $text -and $text.Contains('2: [redacted] nearby event') -and !$text.Contains('private-marker')
    }
    $original = Get-Draft
    Click 'Use time offsets'
    $null = Wait-Until 'offsets use the precise sample time and preserve the redaction' {
        $text = Get-Draft
        $text -and $text.Contains('1: [-0.35s] first event') -and $text.Contains('4: [+1.25s] worker recovered') -and
            $text.Contains('2: [redacted] nearby event') -and $text -notmatch 'private-marker|2026-01-01|2025-12-31' -and
            !(Find-Element 'Use time offsets' $button)
    }
    Click 'Undo redaction'
    $null = Wait-Until 'undo restores the already redacted preview' { (Get-Draft) -ceq $original }
    Click 'Review follow-up'
    $null = Wait-Until 'review prepared with original timestamps' { Find-Element 'Send reviewed request' $button }
    Click ('Redact text' + [char]0x2026)
    Click 'Use time offsets'
    $null = Wait-Until 'changing the clock invalidates review' {
        $text = Get-Draft
        $text -and $text.Contains('4: [+1.25s] worker recovered') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'review ready' { Find-Element 'Send reviewed request' $button }
    Invoke-Button (Get-ScrollableMenuAction 'Trim log context' ('Keep lines 2' + [char]0x2013 + '4'))
    $null = Wait-Until 'trimming revokes approval and preserves the redaction' {
        $text = Get-Draft
        $text -and $text.Contains('2: [redacted] nearby event') -and $text -notmatch 'first event|private-marker' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'shorter review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-log'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'journal is available for another question' { Find-Element 'Attach log line 3 to follow-up' $button }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'only cited rows from the reviewed excerpt have links' {
        (Find-Element "Cited evidence${dot}1") -and (Find-Element 'Inspect log line 4' $button) -and
            !(Find-Element 'Inspect log line 1' $button) -and !(Find-Element 'Inspect log line 3' $button)
    }
    Set-Field 'Ask a follow-up' 'Keep the question'
    Click 'Inspect log line 4'
    $null = Wait-Until 'the citation selects the original row without attaching it' {
        $question = Find-Element 'Ask a follow-up' $edit
        (Find-Element 'Showing line 4') -and (Find-Element 'Attach log line 4 to follow-up' $button) -and
            $question -and $question.GetCurrentPattern($value).Current.Value -ceq 'Keep the question'
    }
    Click 'Attach log line 4 to follow-up'
    $null = Wait-Until 'a nearby line cannot reintroduce sensitive text' {
        $text = Get-Draft
        $text -and $text.Contains('2: [withheld here]') -and $text.Contains('4: [withheld here]') -and !$text.Contains('private-marker')
    }
    Click 'Remove Health log excerpt'
    Click 'Back to interval'
    $null = Wait-Until 'chart links return after inspecting the journal in analysis' {
        (Find-Element $attach $button) -and (Find-Element 'Cited evidence') -and !(Find-Element 'Inspect log line 4' $button)
    }
    $null = Wait-Until 'the original analysis offers interval logs on its matching SSH connection' {
        Find-Element $menu $button
    }
    $other = (Control @('open','--profile','palette-ssh','--window',"$windowId",'--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Return-Analysis
    $null = Wait-Until 'analysis never chooses between two matching connections' {
        (Find-Element $attach $button) -and !(Find-Element $menu $button)
    }
    $null = Control @('close-pane','--pane',"$other")
    $null = Wait-Until 'the remaining pane is unambiguous' {
        (Find-Element $menu $button) -and (Find-Element 'Ask a follow-up' $edit)
    }
    Invoke-Button (Get-ScrollableMenuAction $menu 'System journal' -VisibleItem)
    $null = Wait-Until 'reopening the same journal cannot reuse an earlier citation' {
        (Find-Element 'SSH log snapshot') -and (Find-Element 'Ask a follow-up' $edit) -and
            (Read-DisplayedHealthLog $window) -like '*worker stalled*' -and !(Find-Element 'Cited evidence')
    }
    $stamp = [DateTimeOffset]::Parse('2026-01-01T00:07:30.400Z').ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss.fff zzz', [Globalization.CultureInfo]::InvariantCulture)
    Invoke-Button (Get-ScrollableMenuAction ('Find nearest log entry' + [char]0x2026) "Selected sample${dot}$stamp" -VisibleItem)
    $null = Wait-Until 'the analysis snapshot can jump locally without changing the draft' {
        $field = Find-Element 'Ask a follow-up' $edit
        (Find-Element 'Showing line 1') -and (Find-Element '350 ms before sample') -and
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'Keep the question'
    }
    Set-Field 'Log line number' '4'
    Click 'Go to line'
    Click 'Attach log line 4 to follow-up'
    $null = Wait-Until 'the new journal has a distinct capture number' {
        $text = Get-Draft
        $text -and $text.Contains("Health log 2${dot}System journal") -and !(Find-Element 'Cited evidence')
    }
    Click 'Remove Health log excerpt'
    Click 'Back to interval'
    $null = Wait-Until 'the chart citation remains available' { (Find-Element $attach $button) -and (Find-Element 'Cited evidence') }
    Show-History
    $null = Wait-Until 'reopening the same file cannot redirect this conversation' {
        (Find-Element 'Ask a follow-up' $edit) -and !(Find-Element $attach $button) -and !(Find-Element 'Cited evidence') -and
            !(Find-Element $menu $button)
    }
    Open-Journal
    Set-Field 'Log line number' '3'
    Click 'Go to line'
    $null = Wait-Until 'the line can still start its own analysis' {
        (Find-Element 'Showing line 3') -and (Find-Element ('Explain log entry with OpenRouter' + [char]0x2026) $button)
    }
    if (Find-Element 'Attach log line 3 to Health analysis' $button) {
        throw 'A reopened history linked to an unrelated conversation'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
