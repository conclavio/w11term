param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$review = 'Review comparison with OpenRouter' + [char]0x2026
$preview = 'OpenRouter request preview'
$attach = 'Attach expanded log change'
$question = 'How did the frequency change?'

function Filter-Messages([string]$text) {
    Set-Field 'Filter log messages' $text
    Click 'Apply message filter'
    $message = if ($text -eq 'first') { 'first private-A' } else { 'second private-B' }
    $null = Wait-Until "only the $text message matches" {
        (Find-Element ('Messages 1' + [char]0x2013 + '1 of 1')) -and (Get-NativeExpander $message)
    }
}
function Read-Draft {
    $field = Find-Element $preview $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '145', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',(Join-Path $State 'before.txt'),'--compare-with',(Join-Path $State 'after.txt'))
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    Filter-Messages 'first'
    Set-NativeExpansion 'first private-A' $true
    $null = Wait-Until 'the first message is isolated' {
        (Find-Element "First entry${dot}Before line 1${dot}After line 1") -and !(Find-Element 'second private-B')
    }
    Click $review
    $draft = Wait-Until 'two before references in the initial review' {
        $text = Read-Draft
        if ($text -and $text.Contains('[before:2]') -and $text.Contains('first private-A')) { $text }
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'local fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    $redacted = $draft.Replace('private-A','[redacted]').Replace('[before:1]','').Replace('[after:1]','').Replace('[before:2]','')
    Set-Field $preview $redacted
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'redacted messages cannot be recaptured in this conversation' {
        (Find-Element 'Ask a follow-up' $edit) -and !(Find-Element $attach $button) -and !(Find-Element 'Cited evidence')
    }
    Set-Field 'Ask a follow-up' $question
    Click 'Swap Before and After logs'
    $null = Wait-Until 'the sidebar has reversed the two logs' {
        Find-Element "Frequency changed${dot}Before 1${dot}After 2${dot}Change +1"
    }
    Filter-Messages 'second'
    Set-NativeExpansion 'second private-B' $true
    $null = Wait-Until 'a new message can be attached' {
        (Find-Element "First entry${dot}Before line 2${dot}After line 3") -and (Find-Element $attach $button)
    }
    Click $attach
    $null = Wait-Until 'attachment keeps the reviewed order, and preserves the question' {
        $text = Read-Draft
        $text -and $text.Contains('second private-B') -and !$text.Contains('private-A') -and
            $text.Contains("Before 1${dot}After 2${dot}First lines Before 3, After 2") -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -eq $question
    }
    Click 'Remove log change'
    Click $attach
    Filter-Messages 'first'
    $draft = Wait-Until 'filter changes leave the draft frozen' {
        $text = Read-Draft
        if ($text -and $text.Contains('[after:3]') -and (Find-Element 'first private-A')) { $text }
    }
    Set-Field $preview ($draft.Replace('private-B','[redacted]').Replace('[after:2]',''))
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-follow-up'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only the two approved links are present' { Find-Element "Cited evidence${dot}2" }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect reviewed After log line 3'
    $null = Wait-Until 'the newly reviewed entry opens outside the active filter' {
        (Find-Element 'Opened at line 3') -and (Find-Element 'Return to SSH log comparison' $button)
    }
    Click 'Return to SSH log comparison'
    Filter-Messages 'second'
    Set-NativeExpansion 'second private-B' $true
    $null = Wait-Until 'the committed attachment cannot be added again' {
        (Find-Element "First entry${dot}Before line 2${dot}After line 3") -and !(Find-Element $attach $button)
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
