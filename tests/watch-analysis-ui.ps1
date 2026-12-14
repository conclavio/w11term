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
$attach = 'Attach selected watch readings'
$combo = [System.Windows.Automation.ControlType]::ComboBox
function Send-Evidence([int]$Index) {
    $null = Wait-Until 'review before sending' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State "approved-$Index"), 'yes')
    Click 'Send reviewed request'
}
function Get-Choice([string]$Name) {
    $field = Find-Element $Name $combo
    if ($field) {
        $selected = @($field.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        if ($selected.Count -eq 1) { $selected[0].Current.Name }
    }
}
function Get-Draft {
    $field = Find-Element $preview $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}
function Open-Report {
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','group-health-watch-comparison','--file',(Join-Path $State 'private rollout comparison.json'))
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    Open-Report
    Select-NativeComboItem 'Filter watch host evidence' 'Regressed' -Close
    $null = Wait-Until 'the regressed host alone' { Find-Element 'Showing 1 of 3 hosts' }
    Click ('Review watch comparison with OpenRouter' + [char]0x2026)
    $seed = Wait-Until 'initial evidence' {
        $text = Get-Draft
        if ($text -and $text.Contains('8.500')) { $text }
    }
    Set-Field $preview $seed.Replace("`r`n","`r").Replace("`n","`r").Replace('8.500','[redacted]')
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Where should I look?'
    Click 'Review OpenRouter request'
    Send-Evidence 0
    $null = Wait-Until 'first host history link' { Find-Element "Cited evidence${dot}1" }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect watch host 1'
    $null = Wait-Until 'selected load chart' { (Get-Choice 'Compared watch history metric') -ceq '1 min load' }
    Select-NativeComboItem 'Compared watch history round' 'Round 2' -Close
    Set-Field 'Ask a follow-up' 'Is this run comparable?'
    Click 'Review follow-up'
    $null = Wait-Until 'review without attachment' { Find-Element 'Send reviewed request' $button }
    Click $attach
    $null = Wait-Until 'attachment clears old approval and protects edited readings' {
        $text = Get-Draft
        $text -and $text.Contains('[withheld after edits]') -and $text.Contains('Before round 2') -and
            !$text.Contains('8.500') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Back to watch comparison'
    Click 'Review follow-up'
    Send-Evidence 1
    $null = Wait-Until 'first attachment accepted' { Find-Element 'Attached watch readings' }
    Select-NativeComboItem 'Filter watch host evidence' 'All hosts' -Close
    Click "Compare watch history for Private bronze${dot}ops@private-bronze:2202"
    Select-NativeComboItem 'Watch history alignment' 'Elapsed time' -Close
    Select-NativeComboItem 'Compared watch history time' '+5 s' -Close
    Click $attach
    $null = Wait-Until 'unpaired, newly included host receives its own number' {
        $text = Get-Draft
        $text -and $text.Contains('Watch host 2') -and $text.Contains('+0.125') -and
            $text.Contains('No round at this position')
    }
    Click 'Back to watch comparison'
    Click 'Compare watch readings'
    Send-Evidence 2
    $null = Wait-Until 'two unique attached chart positions' { Find-Element "Cited evidence${dot}2" }
    Set-NativeExpansion 'Cited evidence' $true
    Click "Inspect watch host 2${dot}reading 2"
    $null = Wait-Until 'elapsed selection restored and duplicate attachment suppressed' {
        (Get-Choice 'Compared watch history time') -ceq '+5 s' -and
            (Find-Element "Private bronze${dot}ops@private-bronze:2202") -and !(Find-Element $attach $button)
    }
    Click 'Back to watch comparison'
    Set-NativeExpansion 'Cited evidence' $true
    Click "Inspect watch host 1${dot}reading 1"
    $null = Wait-Until 'earlier paired selection restored' {
        (Get-Choice 'Compared watch history round') -ceq 'Round 2' -and
            (Find-Element "Private amber${dot}ops@private-amber:2201")
    }
} finally { Close-FixtureApp $app }
