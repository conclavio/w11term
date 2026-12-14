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
$inspect = "Inspect syscall change 2${dot}Pair 1"

function Return-Analysis {
    $tab = Wait-Until 'the original analysis tab' {
        Find-Element 'OpenRouter assistance' ([System.Windows.Automation.ControlType]::TabItem)
    }
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
}
function Filter-Calls([string]$query) {
    Set-Field 'Filter syscall changes' $query
    Click 'Apply change filter'
}
function Read-Draft {
    $field = Find-Element $preview $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '145', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','syscall-trace','--file',(Join-Path $State 'working.strace'),'--compare-with',(Join-Path $State 'failing.strace'))
    Filter-Calls 'read /tmp/chart'
    $null = Wait-Until 'only the changed read count' {
        (Find-Element "1 matching change row${dot}Page 1 of 1") -and (Find-Element 'Evidence 2 of 2')
    }
    Click 'Previous comparison evidence'
    $null = Wait-Until 'first comparison pair' { Find-Element 'Evidence 1 of 2' }
    Click $review
    $null = Wait-Until 'numbered change with the chosen pair' {
        $draft = Read-Draft
        $draft -and $draft.Contains('[change:2:1]') -and !$draft.Contains('private-payload')
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'local fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'one validated citation' { Find-Element "Cited evidence${dot}1" }
    Click 'Back to syscall viewer'
    Click 'Next comparison evidence'
    $null = Wait-Until 'other read pair' { Find-Element 'Evidence 2 of 2' }
    Return-Analysis
    Set-NativeExpansion 'Cited evidence' $true
    Click $inspect
    $null = Wait-Until 'the citation returns to the exact calls on the filtered page' {
        (Find-Element 'Evidence 1 of 2') -and (Find-Element "1 matching change row${dot}Page 1 of 1")
    }
    Filter-Calls 'openat ENOENT'
    $null = Wait-Until 'only the open error is visible' { Find-Element 'Evidence 1 of 1' }
    Return-Analysis
    $null = Wait-Until 'a filtered-out change cannot be opened' {
        (Find-Element 'Ask a follow-up' $edit) -and !(Find-Element 'Cited evidence') -and !(Find-Element $inspect $button)
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
