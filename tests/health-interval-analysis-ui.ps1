param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$selector = 'SSH Health history interval'
$inspectOom = 'Inspect largest OOM increase in range'
$preview = 'OpenRouter request preview'
$review = 'Review interval with OpenRouter' + [char]0x2026
$comparison = 'Review interval comparison with OpenRouter' + [char]0x2026
function Local-Stamp([string]$Time) {
    $culture = [Globalization.CultureInfo]::InvariantCulture
    [DateTimeOffset]::Parse($Time, $culture).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
}
function Get-Draft {
    $field = Find-Element $preview $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '130', '--rows', '36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',(Join-Path $State 'private-health.json'))
    Set-NativeExpansion 'Inspect interval' $true
    Click 'Show CPU cores'
    Click 'Previous CPU group'
    $null = Wait-Until 'a low ranked core is selected' {
        Find-Element "CPU core history${dot}CPU 0${dot}2%${dot}Host 85%"
    }
    Click $review
    $null = Wait-Until 'single interval, anonymized devices and no terminal attachment' {
        $text = Get-Draft
        $text -and $text.Contains("Total CPU${dot}85%") -and $text.Contains('Interface 1') -and
            $text.Contains("CPU 0${dot}2%${dot}On chart") -and $text.Contains('8 of 10 shown') -and
            $text -notmatch 'Pinned baseline|private|2026-01' -and (Find-Element 'CPU and RAM interval history')
    }
    Select-NativeComboItem 'Timeline CPU' 'CPU 1' -Close
    $null = Wait-Until 'switching cores leaves the original draft untouched' {
        (Find-Element "CPU core history${dot}CPU 1${dot}49%${dot}Host 85%") -and
            (Get-Draft).Contains("CPU 0${dot}2%${dot}On chart")
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'first review ready' { Find-Element 'Send reviewed request' $button }
    Select-NativeComboItem $selector ("5 s before latest" + $dot + 'No sample') -Close
    $null = Wait-Until 'a gap disables new review without changing the frozen draft' {
        $item = Find-Element $review $button
        $item -and !$item.Current.IsEnabled -and (Get-Draft).Contains("Total CPU${dot}85%")
    }
    Select-NativeComboItem $selector ("10 s before latest" + $dot + (Local-Stamp '2026-01-01T00:07:30Z')) -Close
    Click 'Use interval as baseline'
    Select-NativeComboItem $selector ('Latest' + $dot + (Local-Stamp '2026-01-01T00:07:40Z')) -Close
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-CheckBox 'Changes only' On
    (Wait-CheckBox 'Full range' Off).Toggle()
    $null = Wait-Until 'the ten-second range excludes the earlier OOM increase' {
        (Find-Element "Plotted range${dot}2 of 3 sampled") -and !(Find-Element $inspectOom $button) -and
            !(Find-Element 'Jump to last OOM increase' $button)
    }
    (Wait-CheckBox 'Full range' On).Toggle()
    $null = Wait-CheckBox 'Full range' Off
    Click $comparison
    $null = Wait-Until 'the comparison replaces the review and honors the filter' {
        $text = Get-Draft
        $text -and $text.Contains("CPU 1${dot}Before 0%${dot}After 49%${dot}Change +49 pp${dot}On chart") -and
            $text.Contains('Change +85 pp') -and $text -notmatch 'RAM used|Interface|private' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Set-Field 'Question or context (optional)' 'What else should I measure?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'filtered review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'answered without acquiring a live shell' {
        (Find-Element 'Interval comparison received') -and !(Find-Element 'Attach latest command output' $button)
    }
    $minus = [char]0x2212
    $arrow = [char]0x2192
    $compare = "Attach interval comparison${dot}${minus}10 s ${arrow} Latest"
    $earlier = "Attach selected interval${dot}${minus}20 s"
    Click $compare
    $null = Wait-Until 'a comparison can be staged and removed without sending' {
        (Get-Draft) -like '*Change +85 pp*' -and (Find-Element 'Compare intervals' $button)
    }
    Click 'Remove Health interval'
    Click 'Clear interval baseline'
    Select-NativeComboItem $selector ("5 s before latest" + $dot + 'No sample') -Close
    $null = Wait-Until 'a gap has no interval attachment' {
        (Find-Element 'No readings were recorded in this interval.') -and
            !(Find-Element "Attach selected interval${dot}${minus}5 s" $button)
    }
    $null = Wait-Until 'the source controls can both be used' {
        (Find-Element 'Link terminal pane' $button) -and (Find-Element 'Restore comparison' $button)
    }
    Click 'Restore comparison'
    $null = Wait-Until 'restore recovers the baseline and selection without needing a citation' {
        (Find-Element $compare $button) -and !(Find-Element 'Restore comparison' $button)
    }
    $null = Wait-CheckBox 'Changes only' On
    Click 'Clear interval baseline'
    Set-Field 'Ask a follow-up' 'How does the earlier sample compare?'
    Click 'Review follow-up'
    $null = Wait-Until 'plain follow-up is ready' { Find-Element 'Send reviewed request' $button }
    $earlierTime = Local-Stamp '2026-01-01T00:07:20Z'
    Select-NativeComboItem $selector ("20 s before latest" + $dot + $earlierTime) -Close
    $net = "private1${dot}Interface index 3"
    $drive = "privateB${dot}Device 259:1${dot}Sequence 22"
    $netChart = "Network interval history${dot}$net${dot}RX 512 B/s${dot}TX 0 B/s"
    $driveChart = "Disk interval history${dot}$drive${dot}Read 1.0 KiB/s${dot}Write 0 B/s"
    Select-NativeComboItem 'Timeline network interface' $net -Close
    Select-NativeComboItem 'Timeline disk device' $drive -Close
    $null = Wait-Until 'the follow-up captures the quieter sources' {
        (Find-Element $netChart) -and (Find-Element $driveChart)
    }
    Click $earlier
    $null = Wait-Until 'the earlier sample keeps the question and revokes prior approval' {
        $text = Get-Draft
        $question = Find-Element 'Ask a follow-up' $edit
        $text -and $text.Contains("Total CPU${dot}15%") -and $text.Contains("CPU 1${dot}15%${dot}On chart") -and
            $text -notmatch 'Pinned baseline|private|2026-01' -and $question -and
            $question.GetCurrentPattern($value).Current.Value -ceq 'How does the earlier sample compare?' -and
            !(Find-Element $earlier $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    Select-NativeComboItem 'Timeline CPU' 'CPU 0' -Close
    Select-NativeComboItem 'Timeline network interface' "private0${dot}Interface index 2" -Close
    Select-NativeComboItem 'Timeline disk device' "privateA${dot}Device 259:0${dot}Sequence 21" -Close
    Select-NativeComboItem $selector ('Latest' + $dot + (Local-Stamp '2026-01-01T00:07:40Z')) -Close
    $null = Wait-Until 'selection changes leave the attachment frozen' {
        (Find-Element "CPU core history${dot}CPU 0${dot}2%${dot}Host 85%") -and
            (Find-Element 'Restore comparison' $button) -and !(Find-Element 'Restore interval' $button) -and
            !(Find-Element $netChart) -and !(Find-Element $driveChart) -and
            (Get-Draft).Contains("Total CPU${dot}15%")
    }
    Click 'Review follow-up'
    $null = Wait-Until 'review of both intervals is ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-follow-up'), 'yes')
    Click 'Send reviewed request'
    $latest = "Attach selected interval${dot}Latest"
    $null = Wait-Until 'the conversation continues with the original report' {
        (Find-Element 'Cited evidence') -and (Find-Element $latest $button) -and
            (Find-Element 'Restore interval' $button)
    }
    Set-NativeExpansion 'Cited evidence' $true
    $inspect = "Inspect interval${dot}20 s before latest${dot}$earlierTime"
    $inspectLatest = "Inspect interval${dot}Latest${dot}" + (Local-Stamp '2026-01-01T00:07:40Z')
    $inspectBaseline = "Inspect interval${dot}10 s before latest${dot}" + (Local-Stamp '2026-01-01T00:07:30Z')
    $null = Wait-Until 'only the three distinct reviewed columns are linked' {
        (Find-Element "Cited evidence${dot}3") -and (Find-Element $inspect $button) -and
            (Find-Element $inspectLatest $button) -and (Find-Element $inspectBaseline $button)
    }
    Click 'Use interval as baseline'
    Set-NativeExpansion 'Inspect interval' $false
    Click $inspect
    $null = Wait-Until 'a citation restores the local time and core while keeping the new baseline' {
        (Find-Element "CPU core history${dot}CPU 1${dot}15%${dot}Host 15%") -and
            (Find-Element $netChart) -and (Find-Element $driveChart) -and
            (Find-Element "Attach interval comparison${dot}Latest ${arrow} ${minus}20 s" $button)
    }
    Click $inspectBaseline
    $null = Wait-Until 'a link from the first exchange selects its actual sample' {
        (Find-Element "CPU core history${dot}CPU 1${dot}0%${dot}Host 0%") -and
            (Find-Element "Network interval history${dot}private0${dot}Interface index 2${dot}RX 1.0 KiB/s${dot}TX 0 B/s") -and
            (Find-Element "Disk interval history${dot}privateA${dot}Device 259:0${dot}Sequence 21${dot}Read 2.0 KiB/s${dot}Write 0 B/s") -and
            (Find-Element "Attach interval comparison${dot}Latest ${arrow} ${minus}10 s" $button)
    }
    Click 'Clear interval baseline'
    Click $inspectLatest
    $null = Wait-Until 'latest is a valid zero offset' { Find-Element $latest $button }
    Click 'Use interval as baseline'
    Click $inspect
    Click 'Show pressure stalls'
    $null = Wait-Until 'the oldest sample shows zero I/O pressure' {
        Find-Element "Pressure interval history${dot}I/O${dot}Some 0.00%${dot}Full 0.00%"
    }
    (Wait-CheckBox 'Changes only' Off).Toggle()
    (Wait-CheckBox 'Full range' Off).Toggle()
    $attachRange = "Attach full range${dot}Latest ${arrow} ${minus}20 s"
    $rangeReview = 'Review full range with OpenRouter' + [char]0x2026
    $null = Wait-Until 'the range explicitly replaces endpoint-only review' {
        (Find-Element $rangeReview $button) -and (Find-Element $attachRange $button) -and
            (Find-Element "Plotted range${dot}4 of 5 sampled") -and (Find-Element $inspectOom $button)
    }
    Click $inspectOom
    $null = Wait-Until 'the OOM increase opens the recorded interval between quiet endpoints' {
        (Find-Element 'Back to range' $button) -and !(Find-Element 'Full range') -and
            (Find-Element "Attach selected interval${dot}${minus}15 s" $button) -and
            (Find-Element "Observed kernel OOM kills${dot}3")
    }
    Click 'Back to range'
    $null = Wait-Until 'the OOM inspection restores the reversed range and pressure plot' {
        (Find-Element $attachRange $button) -and (Find-Element $inspectOom $button) -and
            (Find-Element 'Inspect PSI I/O some peak in range' $button) -and !(Find-Element 'Back to range' $button)
    }
    $null = Wait-CheckBox 'Changes only' On
    $null = Wait-CheckBox 'Full range' On
    Click 'Inspect PSI I/O some peak in range'
    $null = Wait-Until 'the pressure peak selects the intermediate reading by itself' {
        (Find-Element 'Back to range' $button) -and !(Find-Element 'Full range') -and
            (Find-Element "Attach selected interval${dot}${minus}15 s" $button) -and
            (Find-Element "CPU core history${dot}CPU 1${dot}70%${dot}Host 70%")
    }
    Click 'Hide pressure stalls'
    $null = Wait-Until 'the peak can be explored independently' { Find-Element 'Show pressure stalls' $button }
    Click 'Back to range'
    $null = Wait-Until 'the range restores the pressure chart and original endpoint order' {
        (Find-Element $attachRange $button) -and (Find-Element 'Inspect PSI I/O some peak in range' $button) -and
            !(Find-Element 'Back to range' $button)
    }
    $null = Wait-CheckBox 'Changes only' On
    $null = Wait-CheckBox 'Full range' On
    Click $attachRange
    $middle = "Range${dot}15 s before latest [interval:15]${dot}CPU 70%${dot}CPU 1 70%${dot}PSI I/O some 9.75%${dot}3 observed OOM kills"
    $null = Wait-Until 'range preview retains intermediate peaks, filters and gaps in chronological order' {
        $text = Get-Draft
        $text -and $text.Contains($middle) -and $text.Contains("Gap${dot}5 s before latest") -and
            $text -notmatch 'PSI I/O full|RAM|Interface|private|2026-01|\[interval:5\]' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Hide pressure stalls'
    $null = Wait-Until 'closing the pressure chart keeps the reviewed excerpt' {
        (Find-Element 'Show pressure stalls' $button) -and (Get-Draft).Contains($middle)
    }
    Click 'Clear interval baseline'
    $null = Wait-Until 'the range remains staged after the pin is cleared' {
        !(Find-Element 'Full range') -and (Get-Draft).Contains($middle)
    }
    Set-Field 'Ask a follow-up' 'What happened between the two readings?'
    Click 'Review follow-up'
    $null = Wait-Until 'the range is included in a fresh review' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-range'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the newly shared interior point now has a citation' {
        (Find-Element "Cited evidence${dot}1") -and (Find-Element $earlier $button)
    }
    Set-NativeExpansion 'Cited evidence' $true
    $middleTime = Local-Stamp '2026-01-01T00:07:25Z'
    Click "Inspect interval${dot}15 s before latest${dot}$middleTime"
    $null = Wait-Until 'the link restores the exact charts including the closed pressure plot' {
        (Find-Element "CPU core history${dot}CPU 1${dot}70%${dot}Host 70%") -and
            (Find-Element "Pressure interval history${dot}I/O${dot}Some 9.75%${dot}Full 0.00%") -and
            (Find-Element $netChart) -and (Find-Element $driveChart)
    }
    Set-Field 'Ask a follow-up' 'Keep this unsent question'
    Set-NativeExpansion 'Inspect interval' $false
    Click 'Restore range'
    $null = Wait-Until 'restore brings back the entire reversed range and preserves the draft' {
        $question = Find-Element 'Ask a follow-up' $edit
        (Find-Element $attachRange $button) -and (Find-Element "Plotted range${dot}4 of 5 sampled") -and
            !(Find-Element 'Restore range' $button) -and $question -and
            $question.GetCurrentPattern($value).Current.Value -ceq 'Keep this unsent question'
    }
    $null = Wait-CheckBox 'Changes only' On
    $null = Wait-CheckBox 'Full range' On
    Click 'Clear interval baseline'
    $null = Wait-Until 'restoring is offered again after changing the range' { Find-Element 'Restore range' $button }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',(Join-Path $State 'private-health.json'))
    Set-NativeExpansion 'Inspect interval' $true
    $null = Wait-Until 'reopening the same file cannot redirect a conversation' {
        (Find-Element 'Ask a follow-up' $edit) -and (Find-Element "Total CPU${dot}85%") -and
            !(Find-Element $latest $button) -and !(Find-Element 'Cited evidence') -and
            !(Find-Element 'Restore range' $button)
    }
} finally { Close-FixtureApp $app }
