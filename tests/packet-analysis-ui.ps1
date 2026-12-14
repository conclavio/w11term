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
$attach = 'Attach selected packet interval'
function Send-Evidence([int]$Index) {
    $null = Wait-Until 'review before sending' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State "approved-$Index"), 'yes')
    Click 'Send reviewed request'
}
function Get-Draft {
    $field = Find-Element $preview $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','packet-capture','--file',(Join-Path $State 'private before.pcap'),'--compare-with',(Join-Path $State 'private after.pcap'))
    Click ('Review comparison with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'initial chart review' { (Get-Draft) -match 'packet-bin:1' }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Where should I look?'
    Click 'Review OpenRouter request'
    Send-Evidence 0
    $null = Wait-Until 'the reviewed packet chart link' { Find-Element "Cited evidence${dot}1" }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect packet interval +0.000 to +0.032768 s'
    Select-NativeComboItem 'Compared timeline range end' '+1.048576 s' -Close
    $null = Wait-Until 'partial coverage across the selected bins' {
        Find-Element "After interval${dot}2 packets${dot}116 captured bytes${dot}31 of 32 intervals with timestamped coverage"
    }
    Set-Field 'Ask a follow-up' 'How much of this interval is comparable?'
    Click 'Review follow-up'
    $null = Wait-Until 'approval without an interval' { Find-Element 'Send reviewed request' $button }
    Click $attach
    $null = Wait-Until 'attachment clears the earlier approval' {
        (Get-Draft) -match 'packet-range:1-32' -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove packet interval'
    $null = Wait-Until 'question kept after removing the draft' {
        (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'How much of this interval is comparable?'
    }
    Click $attach
    Select-NativeComboItem 'Compared timeline range end' '+0.065536 s' -Close
    $null = Wait-Until 'editing the chart leaves the staged draft frozen' {
        (Find-Element "After interval${dot}1 packets${dot}58 captured bytes") -and (Get-Draft) -match 'packet-range:1-32'
    }
    Click 'Review follow-up'
    Send-Evidence 1
    $null = Wait-Until 'both reviewed intervals can be reopened' { Find-Element "Cited evidence${dot}2" }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect packet interval +0.000 to +1.048576 s'
    $null = Wait-Until 'both endpoints restored without offering a duplicate' {
        (Find-Element "After interval${dot}2 packets${dot}116 captured bytes${dot}31 of 32 intervals with timestamped coverage") -and
            !(Find-Element $attach $button)
    }
    Select-NativeComboItem 'Compared timeline range end' '+0.065536 s' -Close
    Click $attach
    $evidence = Wait-Until 'second, shorter range draft' {
        $text = Get-Draft
        if ($text -match 'packet-range:1-2\]') { $text }
    }
    Set-Field $preview $evidence.Replace('116 captured bytes', '[redacted]')
    Set-Field 'Ask a follow-up' 'What about the beginning?'
    Click 'Review follow-up'
    Send-Evidence 2
    $null = Wait-Until 'edited intervals do not link or get included again' {
        (Find-Element "Cited evidence${dot}1") -and
            (Find-Element 'This selection overlaps edited or removed readings. Select a different interval to attach.') -and
            !(Find-Element $attach $button)
    }
} finally { Close-FixtureApp $app }
