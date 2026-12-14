param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
function Get-Draft {
    $field = Find-Element 'OpenRouter request preview' $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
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
    $null = Wait-Until 'sensitive event removed' { (Get-Draft).Contains('1015: [redacted] 1015') }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'ready for explicit approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'review returned to the conversation' {
        (Find-Element 'Log review received') -and (Find-Element 'Ask a follow-up' $edit)
    }
} finally { Close-FixtureApp $app }
