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
    Click ('Review comparison with aliases' + [char]0x2026)
    $null = Wait-Until 'numbered change with the chosen pair' {
        $draft = Read-Draft
        $draft -and $draft.Contains('[change:2:1]') -and $draft.Contains('Resource R1') -and
            $draft -notmatch 'private-|/tmp/|/bin/|PID 21|PID 77'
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
    $pidLabel = "Working process W1${dot}PID 21"
    $null = Wait-Until 'the key starts closed' {
        (Find-Element 'Local alias key') -and !(Find-Element $pidLabel)
    }
    Set-NativeExpansion 'Local alias key' $true
    $null = Wait-Until 'only reviewed aliases are available locally' {
        $labels = @(Get-NativeTextLabels)
        ($labels -contains $pidLabel) -and ($labels -contains "Failing process F1${dot}PID 77") -and
            ($labels -like "Resource R1${dot}*/tmp/chart*") -and !($labels -like "Resource R2${dot}*")
    }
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
        (Find-Element 'Ask a follow-up' $edit) -and !(Find-Element 'Cited evidence') -and !(Find-Element $inspect $button) -and !(Find-Element 'Local alias key')
    }
    $attach = "Attach syscall change 1${dot}Pair 1 to follow-up"
    $question = 'Does this failure explain the missing read?'
    Set-Field 'Ask a follow-up' $question
    Click 'Back to syscall viewer'
    Click $attach
    $null = Wait-Until 'private values excluded from a removable pair attachment' {
        $text = Read-Draft
        $text -and $text.Contains('[change:1:1]') -and $text.Contains('ENOENT') -and $text.Contains('Resource R2') -and
            $text -notmatch 'private-|/tmp/|/bin/|PID 21|PID 77' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -eq $question
    }
    Click 'Remove syscall evidence pair'
    Click 'Back to syscall viewer'
    Click $attach
    Click 'Back to syscall viewer'
    $null = Wait-Until 'an existing attachment cannot be replaced from the viewer' {
        (Find-Element $review $button) -and !(Find-Element $attach $button)
    }
    Filter-Calls ''
    $null = Wait-Until 'both rows available again' { Find-Element "2 change rows${dot}Page 1 of 1" }
    Return-Analysis
    $null = Wait-Until 'the staged pair stays fixed while filters change' {
        (Read-Draft).Contains('[change:1:1]') -and (Find-Element "Cited evidence${dot}1")
    }
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-follow-up'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'completed attachment adds a second validated citation' {
        Find-Element "Cited evidence${dot}2"
    }
    $null = Wait-Until 'a new answer closes the key' {
        (Find-Element 'Local alias key') -and !(Find-Element $pidLabel)
    }
    Set-NativeExpansion 'Local alias key' $true
    $null = Wait-Until 'the second resource joined the local key' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like "Resource R2${dot}*/tmp/other*") -and ($labels -like "Resource R1${dot}*/tmp/chart*")
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click $inspect
    $null = Wait-Until 'original pair is still linked after the follow-up' { Find-Element 'Evidence 1 of 2' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
