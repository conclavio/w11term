param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$preview = 'OpenRouter request preview'

$review = 'Review compared columns'
$attach = 'Attach compared columns to follow-up'
$inspect = 'Inspect pidstat interval 2'
function Open-Report {
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','triage-report','--file',(Join-Path $State 'before.json'),'--compare-with',(Join-Path $State 'after.json'))
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    Open-Report
    Select-NativeComboItem 'Triage comparison view' 'Processes' -Close
    Set-NativeExpansion 'Process CPU by interval' $true
    Click "After interval 2${dot}25.0% CPU"
    Set-NativeExpansion 'Compare columns' $true
    $null = Wait-Until 'separate table and full comparison actions' {
        (Find-Element $review $button) -and
            (Find-Element ('Review comparison with OpenRouter' + [char]0x2026) $button) -and
            (Find-Element "%CPU${dot}Before 15.0${dot}After 25.0${dot}Change +10 pp")
    }
    Click $review
    $null = Wait-Until 'only the displayed interval is in the editable draft' {
        $text = Read-AnalysisField $preview
        $text -and $text.Contains('[triage:1] Interval 2') -and
            $text.Contains('| %CPU | 15.0 | 25.0 | +10 pp |') -and
            $text -notmatch 'private-|5832|77\.0|95\.0|29\.0|7721|00:00:' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Did CPU rise in this interval?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the scoped request awaits approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only a reviewed column set has a link' { Find-Element "Cited evidence${dot}1" }
    Set-NativeExpansion 'Cited evidence' $true
    $null = Wait-Until 'selected interval cannot be attached twice' {
        (Find-Element $inspect $button) -and !(Find-Element $attach $button)
    }
    Click "After interval 2${dot}25.0% CPU${dot}Selected"
    $null = Wait-Until 'peak table can be attached separately' {
        (Find-Element $attach $button) -and
            (Find-Element "%CPU${dot}Before 77.0${dot}After 95.0${dot}Change +18 pp")
    }
    Click 'Swap reports'
    $null = Wait-Until 'reverse order retires both citation and attachment' {
        !(Find-Element $inspect $button) -and !(Find-Element $attach $button)
    }
    Click 'Swap reports'
    Set-Field 'Ask a follow-up' 'How did the peaks compare?'
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up ready' { Find-Element 'Send reviewed request' $button }
    Click $attach
    $null = Wait-Until 'only the peaks are staged and approval is cleared' {
        $text = Read-AnalysisField $preview
        $text -and $text.Contains('[triage-extra:1] Summary rows') -and
            $text.Contains('| %CPU | 77.0 | 95.0 | +18 pp |') -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Set-NativeExpansion 'Compare columns' $false
    Set-NativeExpansion 'Process CPU by interval' $false
    Click 'Review follow-up'
    $null = Wait-Until 'reviewed peak attachment' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'summary and interval citations' { Find-Element "Cited evidence${dot}2" }
    Set-NativeExpansion 'Cited evidence' $true
    Click $inspect
    $null = Wait-Until 'the interval citation reopens both chart and table' {
        (Find-Element 'Inspect After pidstat interval 2 stdout line 3' $button) -and
            (Find-Element "%CPU${dot}Before 15.0${dot}After 25.0${dot}Change +10 pp")
    }
    Click 'Inspect attached triage change 1'
    $null = Wait-Until 'the other citation restores the peaks without a duplicate action' {
        (Find-Element "%CPU${dot}Before 77.0${dot}After 95.0${dot}Change +18 pp") -and
            !(Find-Element $attach $button)
    }
} finally { Close-FixtureApp $app }
