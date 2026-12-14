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
$attach = 'Attach selected CPU caller path'
$question = 'Does this caller account for the change?'
$arrow = ' ' + [char]0x2192 + ' '
$render = "Inclusive${dot}Before 10 samples (10.00%)${dot}After 30 samples (30.00%)${dot}+20.00 pp"
$parse = "Inclusive${dot}Before 30 samples (30.00%)${dot}After 20 samples (20.00%)${dot}-10.00 pp"
function Read-Draft {
    $field = Find-Element $preview $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '145', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','cpu-profile','--file',(Join-Path $State 'before.folded'),'--compare-with',(Join-Path $State 'after.folded'))
    Click 'Compare by symbol'
    Set-Field 'Filter changed CPU symbols' 'lookup'
    Click 'Apply symbol filter'
    $null = Wait-Until 'the filtered symbol is selected' {
        Find-Element "Self${dot}Before 40 samples (40.00%)${dot}After 60 samples (60.00%)${dot}+20.00 pp"
    }
    Click $review
    $draft = Wait-Until 'the symbol has a citation' {
        $text = Read-Draft
        if ($text -and $text.Contains('[symbol:1]') -and $text.Contains('lookup')) { $text }
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'local fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $preview ($draft.Replace('lookup','[redacted]'))
    Click 'Review OpenRouter request'
    $null = Wait-Until 'symbol review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the approved symbol is linked and cannot be duplicated' {
        (Find-Element "Cited evidence${dot}1") -and !(Find-Element 'Attach selected CPU symbol' $button)
    }
    Set-Field 'Ask a follow-up' $question
    Click 'Compare caller paths'
    $null = Wait-Until 'the top caller is ready' { (Find-Element $render) -and (Find-Element $attach $button) }
    Click $attach
    $null = Wait-Until 'no redacted symbols return from a different CPU view' {
        $text = Read-Draft
        $text -and $text.Contains('[cpu-extra:1]') -and $text.Contains($render) -and
            $text.Contains('[name withheld after earlier edits]') -and $text -notmatch 'lookup|render|parse' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq $question
    }
    Click 'Remove CPU change'
    Click $attach
    $path = Wait-Until 'another path in the same ranking' {
        Find-Element "-10.00 pp${dot}app${arrow}parse${arrow}lookup" ([System.Windows.Automation.ControlType]::ListItem)
    }
    $path.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the attachment is frozen across navigation' {
        (Find-Element $parse) -and (Read-Draft).Contains($render) -and !(Find-Element $attach $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'caller review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-follow-up'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the reviewed caller is linked' { Find-Element "Cited evidence${dot}1" }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect attached CPU caller 1'
    $null = Wait-Until 'the citation returns to the reviewed caller' {
        (Find-Element $render) -and !(Find-Element $attach $button)
    }
    Click 'Back to symbols'
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'the earlier symbol becomes available again' {
        (Find-Element 'Inspect CPU symbol 1' $button) -and !(Find-Element 'Inspect attached CPU caller 1' $button)
    }
    Click 'Inspect CPU symbol 1'
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
