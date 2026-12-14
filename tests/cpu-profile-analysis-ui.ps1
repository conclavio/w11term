param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$review = 'Review flame graph with OpenRouter' + [char]0x2026
function Get-Draft {
    $field = Find-Element 'OpenRouter request preview' $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}
function Open-Profile {
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','cpu-profile','--file',(Join-Path $State 'private-host.folded'))
    $null = Wait-Until 'the loaded flame graph' { Find-Element $review $button }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    Open-Profile
    Set-Field 'Search flame graph symbols' 'batch'
    Click 'Next symbol match'
    $null = Wait-Until 'the selected call path' { Find-Element 'Zoomed to batch' }
    Click $review
    $null = Wait-Until 'the draft covers the zoom and retains the graph' {
        $text = Get-Draft
        $text -and $text.Contains('[frame:3] Focus') -and $text.Contains("self 5 (5.00%)${dot}batch") -and
            $text.Contains('private_function') -and $text -notmatch 'private-host|unrelated' -and (Find-Element 'Zoomed to batch')
    }
    Click 'Reset zoom'
    $null = Wait-Until 'navigating does not change the captured focus' {
        !(Find-Element 'Zoomed to batch') -and (Get-Draft).Contains('[frame:3] Focus')
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'the fixture key is saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Where should I measure next?'
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'private_function'
    Click 'Replace all'
    $null = Wait-Until 'the private symbol was masked' { (Get-Draft).Contains("self 45 (45.00%)${dot}[redacted]") }
    Set-Field 'Text to redact' '[frame:6]'
    Click 'Replace all'
    $null = Wait-Until 'another row is no longer numbered' { !(Get-Draft).Contains('[frame:6]') }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'ready for approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'a conversation alongside the graph' {
        (Find-Element 'Ask a follow-up' $edit) -and (Find-Element 'CPU flame graph chart')
    }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'only distinct approved frame references' {
        (Find-Element "Cited evidence${dot}2") -and (Find-Element 'Inspect CPU frame 4' $button) -and
            (Find-Element 'Inspect CPU frame 3' $button) -and !(Find-Element 'Inspect CPU frame 6' $button) -and
            !(Find-Element 'Inspect CPU frame 7' $button)
    }
    Set-Field 'Ask a follow-up' 'Keep this question'
    Click 'Inspect CPU frame 4'
    $null = Wait-Until 'the decoder and the unfinished question' {
        $question = Find-Element 'Ask a follow-up' $edit
        (Find-Element 'Zoomed to decode') -and $question -and $question.GetCurrentPattern($value).Current.Value -ceq 'Keep this question'
    }
    Click 'Inspect CPU frame 3'
    $null = Wait-Until 'the original focus' { Find-Element 'Zoomed to batch' }
    Click 'Reset zoom'
    Click 'Review follow-up'
    $null = Wait-Until 'plain question is ready for review' { Find-Element 'Send reviewed request' $button }
    Click 'Attach CPU frame 1 to follow-up'
    $null = Wait-Until 'the whole tree excludes previously edited rows and revokes approval' {
        $text = Get-Draft
        $question = Find-Element 'Ask a follow-up' $edit
        $text -and $text.Contains('[frame:1] Focus') -and $text.Contains('unrelated') -and
            $text.Contains('[withheld here]') -and $text -notmatch 'private_function|\[frame:6\]' -and
            $question -and $question.GetCurrentPattern($value).Current.Value -ceq 'Keep this question' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Inspect CPU frame 4'
    $null = Wait-Until 'the attachment stays at the selected root' {
        (Find-Element 'Zoomed to decode') -and (Get-Draft).Contains('[frame:1] Focus')
    }
    Click 'Review follow-up'
    $null = Wait-Until 'the additional evidence is ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-follow-up'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'return to the current zoom' { Find-Element 'Attach CPU frame 4 to follow-up' $button }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'the new reply can cite approved rows from both excerpts' {
        (Find-Element 'Inspect CPU frame 7' $button) -and (Find-Element 'Inspect CPU frame 3' $button) -and
            !(Find-Element 'Inspect CPU frame 6' $button)
    }
    Click 'Inspect CPU frame 7'
    $null = Wait-Until 'the other branch' { Find-Element 'Zoomed to unrelated' }
    Open-Profile
    $null = Wait-Until 'reopening the same file does not relink citations' {
        (Find-Element 'CPU flame graph chart') -and (Find-Element 'Ask a follow-up' $edit) -and
            !(Find-Element 'Cited evidence') -and !(Find-Element 'Attach CPU frame 1 to follow-up' $button)
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
