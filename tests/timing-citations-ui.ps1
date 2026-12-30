param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$select = [System.Windows.Automation.SelectionItemPattern]::Pattern
$items = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
    [System.Windows.Automation.ControlType]::ListItem)
$original = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'syscall-summary-original-text')
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$preview = 'OpenRouter request preview'

function Find-TimingRow([string]$Name) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $items)) {
        if ($item.Current.Name -like $Name) { return $item }
    }
}

function Read-Original {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $text = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $original)
    if ($text) { $text.Current.Name }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '145', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','syscall-trace','--file',(Join-Path $State 'timing.strace'))
    Click 'Syscall timing summary'
    Set-Field 'Summary PID' '501'
    Click 'Apply summary PID'
    $scope = "PID 501${dot}3 calls${dot}3 timed*"
    $total = 'read*1 calls*1 timed*total 5.000 ms*max 5.000 ms'
    $null = Wait-Until 'total duration puts the two polls ahead of read' {
        ((Get-NativeTextLabels) -like $scope) -and (Find-TimingRow $total) -and (Read-Original) -like '*poll(*'
    }

    Click ('Review timing summary' + [char]0x2026)
    $draft = Wait-Until 'two numbered rows in the editable draft' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($text.Contains('[syscall:1] poll') -and $text.Contains('[syscall:2] read')) { $text }
        }
    }
    # Removing a complete row also removes the right to cite it.
    $edited = ($draft -split '[\r\n]+' | Where-Object { !$_.StartsWith('[syscall:1] ') }) -join [char]13
    Set-Field $preview $edited
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture credential saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'request awaiting approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'one unique reviewed citation' { Find-Element "Cited evidence${dot}1" }

    $question = 'What does the slow read tell us?'
    Set-Field 'Ask a follow-up' $question
    Click 'Back to syscall viewer'
    Select-NativeComboItem 'Syscall summary sort' '95th percentile' -Close
    $poll = Wait-Until 'p95 ranks read ahead of poll' {
        $read = Find-TimingRow 'read*1 calls*p95 5.000 ms*'
        $other = Find-TimingRow 'poll*2 calls*p95 3.000 ms*'
        if ($read -and $other -and $read.GetCurrentPattern($select).Current.IsSelected -and
            !$other.GetCurrentPattern($select).Current.IsSelected -and (Read-Original) -like '*private-buffer*') {
            $other
        }
    }
    $poll.GetCurrentPattern($select).Select()
    $null = Wait-Until 'a different row is selected in the new ordering' { (Read-Original) -like '*poll(*' }
    $attach = 'Attach slow calls to follow-up'
    Click 'Calls at or above p95'
    $null = Wait-Until 'removed poll is ineligible even though it now has rank 2' {
        (Find-Element "poll${dot}PID 501${dot}2 of 2 timed calls at or above p95${dot}3.000 ms") -and
            !(Find-Element $attach $button)
    }
    Click 'Back to timing summary'
    $read = Wait-Until 'read is still ranked first by p95' { Find-TimingRow 'read*1 calls*p95 5.000 ms*' }
    $read.GetCurrentPattern($select).Select()
    $null = Wait-Until 'private read is selected locally' { (Read-Original) -like '*private-buffer*' }
    Click 'Calls at or above p95'
    Click $attach
    $sample = Wait-Until 'editable slow call uses the original rank and a relative offset' {
        $field = Find-Element $preview $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($text.StartsWith('[syscall:2] read') -and $text.Contains('p95') -and
                $text.Contains('selected') -and $text.Contains('6000')) { $text }
        }
    }
    if ($sample -match 'private-|/tmp/|PID 50[12]|1740000000|timing\.strace|read\(|poll|write') {
        throw 'A private record or an out-of-scope syscall appeared in the preview'
    }
    if ((Read-AnalysisField 'Ask a follow-up') -cne $question) { throw 'Lost the drafted question' }
    Set-Field $preview (($sample -replace '\r?\n', [char]13) + [char]13 + 'Reviewed sample')
    Click 'Back to syscall viewer'
    $null = Wait-Until 'an existing attachment cannot be replaced' {
        (Find-Element "read${dot}PID 501${dot}1 of 1 timed calls at or above p95${dot}5.000 ms") -and
            !(Find-Element $attach $button)
    }
    Click 'Back to timing summary'
    $poll = Wait-Until 'another syscall can be selected' { Find-TimingRow 'poll*2 calls*p95 3.000 ms*' }
    $poll.GetCurrentPattern($select).Select()
    $null = Wait-Until 'poll selected after staging the read' { (Read-Original) -like '*poll(*' }
    $tab = Wait-Until 'original analysis tab' {
        Find-Element 'OpenRouter assistance' ([System.Windows.Automation.ControlType]::TabItem)
    }
    $tab.GetCurrentPattern($select).Select()
    Click 'Review follow-up'
    $null = Wait-Until 'the attachment requires fresh approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-follow-up'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the second answer can still cite only the reviewed read' {
        (Find-Element 'Attached slow calls') -and (Find-Element "Cited evidence${dot}1")
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click "Inspect syscall timing 2${dot}read"
    $null = Wait-Until 'citation restores the reviewed order and selects the local read record' {
        $item = Find-TimingRow $total
        $raw = Read-Original
        $item -and $item.GetCurrentPattern($select).Current.IsSelected -and
            ((Get-NativeTextLabels) -like $scope) -and $raw -and $raw.Contains('Line 3') -and
            $raw.Contains('read(3</tmp/private-file>, "private-buffer", 14)') -and !$raw.Contains('poll(')
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
