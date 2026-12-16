param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$select = [System.Windows.Automation.SelectionItemPattern]::Pattern
$byListItem = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
    [System.Windows.Automation.ControlType]::ListItem)
$tailId = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'syscall-p95-original-text')
$dot = ' ' + [char]0xb7 + ' '
$trace = Join-Path $State 'tied reads.strace'
[IO.File]::WriteAllText($profiles, '{"profiles":{}}')
# Poll ranks ahead of read so returning to the first syscall would be incorrect.
[IO.File]::WriteAllText($trace, @'
501 1740000000.000000 poll([], 0, 1) = 0 <0.001000>
501 1740000000.001000 read(3</tmp/private-file>, "private-buffer", 14) = 14 <0.000002>
501 1740000000.002000 read(3,  <unfinished ...>
502 1740000000.002100 read(9, "x", 1) = 1 <0.000100>
501 1740000000.003000 <... read resumed>"b", 1) = 1 <0.000003>
501 1740000000.004000 read(3, "c", 1) = 1 <0.000003>
'@ + [char]10)
# One more tie than fits on a page, with distinct source text for each.
$writes = 1..49 | ForEach-Object {
    '503 1740000001.{0:D6} write(1, "{0:D2}", 2) = 2 <0.000000>' -f $_
}
[IO.File]::AppendAllLines($trace, [string[]]$writes)

function Find-TraceGroup([string]$Pattern) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $byListItem)) {
        if ($item.Current.Name -like $Pattern) { return $item }
    }
}

function Raw-Text($Which = $tailId) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $raw = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $Which)
    if ($raw) { $raw.Current.Name }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Click 'Command palette'
    Set-Field 'Search commands' 'Syscall trace viewer'
    Invoke-PaletteResult 'Syscall trace viewer'
    Click ('Open syscall trace' + [char]0x2026)
    $dialog = Wait-Until 'owned trace file dialog' { Find-OwnedDialog 'Open syscall trace' }
    $null = Wait-Until 'enter trace source path' { [FixtureDialog]::SetFilename($dialog, $trace, '') }
    $null = Wait-Until 'select trace source' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'trace groups loaded' { Find-TraceGroup '*PID 501*read*' }

    Click 'Syscall timing summary'
    Set-Field 'Summary PID' '501'
    Click 'Apply summary PID'
    $null = Wait-Until 'three scoped reads' { Find-TraceGroup 'read*3 calls*3 timed*' }
    Select-NativeComboItem 'Syscall summary sort' '95th percentile' -Close
    $ranking = 'read*3 calls*3 timed*p95 0.003 ms*max 0.003 ms'
    $read = Wait-Until 'ranked reads in PID 501' { Find-TraceGroup $ranking }
    $read.GetCurrentPattern($select).Select()
    $null = Wait-Until 'read selected before inspecting the tail' {
        (Get-NativeTextLabels) -like 'read*3 of 3 calls timed*p95 0.003 ms*'
    }
    # Editing the field does not change the applied scope until Apply.
    Set-Field 'Summary PID' '503'
    Click ('Review timing summary' + [char]0x2026)
    $preview = Wait-Until 'editable scoped timing review before any approval' {
        $field = Find-Element 'OpenRouter request preview' $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern($value).Current.Value
            if ($text -and $text.StartsWith('Linux syscall timing summary')) { $text }
        }
    }
    $rows = @($preview -split '[\r\n]+' | Where-Object { $_.StartsWith('[syscall:') })
    if (!$preview.Contains('One process') -or !$preview.Contains('95th percentile') -or
        $rows.Count -ne 2 -or !$rows[0].StartsWith('[syscall:1] poll') -or
        !$rows[1].StartsWith('[syscall:2] read') -or !$rows[1].Contains($dot + 'selected') -or
        !$rows[1].Contains('3 calls' + $dot + '3 timed' + $dot + '0 errors' + $dot + '0 incomplete') -or
        !$rows[1].Contains('p95 0.003 ms')) {
        throw 'Timing preview lost the applied scope, ranking, selected call or timing coverage'
    }
    if ($preview -match '\b50[123]\b|1740000000|tied reads\.strace|private-file|private-buffer|read\(|poll\(|\bwrite\b') {
        throw 'Timing preview included a PID, source detail or a call outside the applied scope'
    }
    if (Find-Element 'Send reviewed request' $button) { throw 'Opening timing evidence approved a request' }
    Set-Field 'OpenRouter request preview' 'Only the text I choose to keep'
    Click 'Back to syscall viewer'
    $null = Wait-Until 'return to selected read with the applied scope and pending PID intact' {
        $item = Find-TraceGroup $ranking
        $item -and $item.GetCurrentPattern($select).Current.IsSelected -and
            (Find-Element 'Summary PID' $edit).GetCurrentPattern($value).Current.Value -eq '503' -and
            (Get-NativeTextLabels) -like "PID 501${dot}4 calls${dot}4 timed*"
    }
    Click 'Calls at or above p95'
    $title = "read${dot}PID 501${dot}2 of 3 timed calls at or above p95${dot}0.003 ms"
    $second = Wait-Until 'two ties in trace order with both source records of the first' {
        $raw = Raw-Text
        if ((Find-Element $title) -and (Find-TraceGroup "1${dot}PID 501${dot}0.003 ms*") -and
            $raw -and $raw.Contains('read(3,  <unfinished ...>') -and $raw.Contains('<... read resumed>"b"') -and
            $raw -notmatch '0\.000002>|502 |"c"') {
            Find-TraceGroup "2${dot}PID 501${dot}0.003 ms*"
        }
    }
    $second.GetCurrentPattern($select).Select()
    $null = Wait-Until 'the second tie shows only its own source' {
        $raw = Raw-Text
        $raw -and $raw.Contains('read(3, "c", 1) = 1 <0.000003>') -and
            $raw -notmatch 'unfinished|resumed|0\.000002>|502 '
    }
    Click 'Back to timing summary'
    $null = Wait-Until 'the PID, p95 ranking and selected syscall survive inspection' {
        $item = Find-TraceGroup $ranking
        $item -and $item.GetCurrentPattern($select).Current.IsSelected -and
            (Get-NativeTextLabels) -like "PID 501${dot}4 calls${dot}4 timed*"
    }
    if ((Read-AnalysisField 'Summary PID') -ne '503') { throw 'Lost the unsubmitted PID' }
    Click 'Apply summary PID'
    $null = Wait-Until 'scoped zero-duration writes' { Find-TraceGroup 'write*49 calls*49 timed*p95 0.000 ms*' }
    Click 'Calls at or above p95'
    $null = Wait-Until 'first page of tied writes' {
        (Find-Element 'Page 1 of 2') -and (Raw-Text) -like '*write(1, "01",*'
    }
    Click 'Next p95 page'
    $null = Wait-Until 'last tie appears alone on the second page' {
        (Find-Element 'Page 2 of 2') -and (Find-TraceGroup "49${dot}PID 503${dot}0.000 ms*") -and
            (Raw-Text) -like '*write(1, "49",*'
    }
    Click 'Previous p95 page'
    $null = Wait-Until 'first call restored after paging back' {
        (Find-Element 'Page 1 of 2') -and (Raw-Text) -like '*write(1, "01",*'
    }
    Click 'Back to timing summary'
    Click 'Back to syscall groups'
    $null = Wait-Until 'the original groups are available' { Find-TraceGroup '*PID 501*read*' }
} finally { Close-FixtureApp $app }
