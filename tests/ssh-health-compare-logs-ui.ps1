[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_HEALTH_PICKER_SMOKE_DIR = $State
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-archived-log-entry.txt'
$before = Join-Path $State 'before-log.txt'
$after = Join-Path $State 'after-log.txt'
$bundle = Join-Path $State 'offline-comparison.w11log'
$dot = ' ' + [char]0xb7 + ' '
$dash = [char]0x2013
$minus = [char]0x2212
$arrow = [char]0x2192
$tick = [char]0x60
$summary = "25 new${dot}1 missing${dot}1 frequency changes${dot}1 unchanged"
$invariant = [Globalization.CultureInfo]::InvariantCulture
$timeFormat = 'yyyy-MM-dd HH:mm:ss zzz'
$start = [DateTimeOffset]::Parse('2026-11-01T00:05:00Z', $invariant).ToLocalTime().ToString($timeFormat, $invariant)
$end = [DateTimeOffset]::Parse('2026-11-01T09:30:00Z', $invariant).ToLocalTime().ToString($timeFormat, $invariant)
$range = "From $start${dot}Before $end"

function Click-Comparison([string]$Name, [switch]$Link) {
    $kind = if ($Link) { [System.Windows.Automation.ControlType]::Hyperlink } else { $button }
    try {
        $null = Wait-ProfileControl $Name $kind -Invoke
    } catch {
        $failure = $_
        $item = Find-Element $Name $kind
        if ($item) {
            $scroll = Find-NativeVerticalScroll $item
            throw "$failure. Button enabled=$($item.Current.IsEnabled) offscreen=$($item.Current.IsOffscreen) bounds=$($item.Current.BoundingRectangle) scroll=$($scroll.Current.VerticalScrollPercent), viewport=$($scroll.Current.VerticalViewSize)"
        }
        throw
    }
}

function Wait-Comparison {
    $null = Wait-Until 'both sources and the comparison counts are visible' {
        (Find-Element 'SSH log comparison') -and (Find-Element $summary) -and
            (Find-Element "Before${dot}before-log.txt") -and (Find-Element "After${dot}after-log.txt")
    }
}

function Set-MessageFilter([string]$Text) {
    $filter = Wait-Until 'enabled message filter' {
        $field = Find-Element 'Filter log messages'
        if ($field -and $field.Current.IsEnabled) { $field }
    }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Text)
}

function Set-GroupingRegex([string]$Text) {
    $field = Wait-Until 'enabled grouping regex' {
        $item = Find-Element 'Grouping regex'
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Text)
}

function Save-Comparison([string]$Choice, [string]$Title, [string]$File) {
    Invoke-NativeMenuAction 'Export log comparison' ($Choice + [char]0x2026)
    $entered = $File
    $format = switch ([IO.Path]::GetExtension($File)) {
        '.md' { 'Markdown report (*.md)' }
        '.json' {
            # Exercise the extension selected by the native dialog.
            $entered = Join-Path ([IO.Path]::GetDirectoryName($File)) ([IO.Path]::GetFileNameWithoutExtension($File))
            'JSON report (*.json)'
        }
        '.w11log' { '' }
        default { throw "Unexpected log comparison extension for $File" }
    }
    Save-ComparisonDialog $Title $entered $format
    try {
        $null = Wait-Until "comparison file '$([IO.Path]::GetFileName($File))' is written" { [IO.File]::Exists($File) }
    } catch {
        $base = [IO.Path]::GetFileNameWithoutExtension($File)
        $outputs = @(Get-ChildItem -LiteralPath $State -Filter "$base*" -Name)
        throw "$_ Matching files=[$outputs]"
    }
}

function Export-Comparison([string]$Choice, [string]$Name) {
    $file = Join-Path $State $Name
    Save-Comparison $Choice 'Export SSH log comparison' $file
    [IO.File]::ReadAllText($file)
}

function Export-ComparisonJson([string]$Choice, [string]$Name) {
    $file = Join-Path $State $Name
    Save-Comparison $Choice 'Export SSH log comparison' $file
    [IO.File]::ReadAllText($file) | ConvertFrom-Json
}

function Wait-ReopenedBundle {
    $archiveSuffix = '[\\/]' + [regex]::Escape([IO.Path]::GetFileName($bundle)) + '$'
    $null = Wait-Until 'the bundle restores the swapped comparison and original source labels' {
        (Get-NativeTextLabels | Where-Object { $_ -match $archiveSuffix }) -and
            (Find-Element "1 new${dot}25 missing${dot}1 frequency changes${dot}1 unchanged") -and
            (Find-Element "Before${dot}after-log.txt") -and (Find-Element "After${dot}before-log.txt")
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $before + '"'),
      '--compare-with',('"' + $after + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    Wait-Comparison
    $null = Wait-Until 'the comparison retains the source and capture coverage' {
        (Find-Element 'SSH before@example:22') -and (Find-Element 'SSH after@example:2222') -and (Find-Element $range) -and
            (Find-Element "3 lines compared${dot}2 earlier lines dropped") -and
            (Find-Element "Messages 1${dash}20 of 25")
    }
    $order = 'Log order and step timing'
    Set-NativeExpansion $order $true
    $null = Wait-Until 'the first difference uses retained file order and original numbering' {
        (Find-Element "Matched pairs before the difference${dot}1") -and
            (Find-Element "Before line 4${dot}missing response") -and (Find-Element "After line 2${dot}retry operation")
    }
    Click-Comparison 'Open Before difference'
    $null = Wait-Until 'the differing Before entry opens in context' {
        (Find-Element 'Opened at line 4') -and (Find-Element 'SSH before@example:22') -and
            (Read-DisplayedHealthLog $window) -like '*missing response*'
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'Back keeps the first difference expanded' { Find-Element 'Open After difference' $button }
    Click-Comparison 'Open After difference'
    $null = Wait-Until 'the differing After entry opens in context' {
        (Find-Element 'Opened at line 2') -and (Find-Element 'SSH after@example:2222') -and
            (Read-DisplayedHealthLog $window) -like '*retry operation*'
    }
    Click-Comparison 'Return to SSH log comparison'
    Wait-Comparison
    Set-NativeExpansion $order $false
    Click-Comparison 'Next page'
    $null = Wait-Until 'all new messages are reachable' {
        (Find-Element "Messages 21${dash}25 of 25") -and (Find-Element 'special final alert')
    }
    Set-NativeExpansion 'special final alert' $true
    if (Find-Element 'Open Before log entry' $button) { throw 'A new message has no Before log entry' }
    Click-Comparison 'Open After log entry'
    $null = Wait-Until 'the After snapshot opens near the exact line on page two' {
        (Find-Element 'Saved SSH log snapshot') -and (Find-Element 'Opened at line 28') -and
            (Find-Element "Lines 25${dash}34 of 34") -and
            (Read-DisplayedHealthLog $window) -like '*special final alert*'
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'the comparison restores its page and expanded message' {
        (Find-Element "Messages 21${dash}25 of 25") -and (Find-Element 'Open After log entry' $button)
    }
    Select-NativeComboItem 'Log message sort order' 'Largest change first' -Close
    $null = Wait-Until 'the biggest count change moves from page two onto page one' {
        (Find-Element "Messages 1${dash}20 of 25") -and (Find-Element 'new message 23') -and
            (Find-Element "Before 0${dot}After 7${dot}Change +7")
    }
    Set-MessageFilter 'new message'
    Submit-LogField 'Filter log messages'
    $null = Wait-Until 'the current filter keeps the count-change ranking' {
        (Find-Element "Messages 1${dash}20 of 24") -and (Find-Element 'new message 23')
    }
    Set-NativeExpansion $order $true
    $null = Wait-Until 'the ordered comparison respects the applied filter regardless of sort' {
        (Find-Element "Before${dot}No matching entries") -and (Find-Element "After line 4${dot}new message 00") -and
            !(Find-Element 'Open Before difference' $button)
    }
    Set-NativeExpansion $order $false
    $ranked = Export-Comparison 'Export current results' 'comparison-ranked.md'
    $topRow = $ranked.IndexOf('new message 23', [StringComparison]::Ordinal)
    $alphabeticalRow = $ranked.IndexOf('new message 00', [StringComparison]::Ordinal)
    if ($topRow -lt 0 -or $alphabeticalRow -lt 0 -or $topRow -ge $alphabeticalRow -or
        !$ranked.Contains("Sort${dot}Largest change first") -or $ranked.Contains('special final alert')) {
        throw 'The filtered Markdown report lost the count-change sort order'
    }
    Select-NativeComboItem 'Log message sort order' 'Message text' -Close
    $null = Wait-Until 'message-text sorting restores the alphabetical first page' {
        (Find-Element "Messages 1${dash}20 of 24") -and (Find-Element 'new message 00') -and
            !(Find-Element 'new message 23')
    }
    Set-MessageFilter 'message 2'
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'the literal prefix matches messages 20 through 23' {
        (Find-Element "Messages 1$($dash)4 of 4") -and (Find-Element 'new message 23')
    }
    (Wait-CheckBox 'Whole word' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    Click-Comparison 'Saved searches'
    Click-Comparison ('Save current' + [char]0x2026)
    $name = Wait-Until 'name the comparison filter' { Find-Element 'Saved search name' }
    $name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Specific message')
    Click-Comparison 'Save search'
    $null = Wait-Until 'saved the comparison search' { Find-Element 'Use saved search Specific message' $button }
    Click-Comparison 'Close saved searches'
    (Wait-CheckBox 'Whole word' ([System.Windows.Automation.ToggleState]::On)).Toggle()
    Set-MessageFilter 'other text'
    Click-Comparison 'Saved searches'
    Click-Comparison 'Use saved search Specific message'
    $null = Wait-CheckBox 'Whole word' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-Until 'the saved filter is staged until Apply' {
        $filter = Find-Element 'Filter log messages'
        $filter -and $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'message 2' -and
            (Find-Element 'Showing the previous filter results') -and (Find-Element 'new message 23')
    }
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'applying just the whole word flag excludes longer codes' {
        Find-Element 'No changed messages match the filter'
    }
    (Wait-CheckBox 'Whole word' ([System.Windows.Automation.ToggleState]::On)).Toggle()
    Set-MessageFilter 'FINAL ALERT'
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'the filter searches the whole category' {
        (Find-Element "Messages 1${dash}1 of 1") -and (Find-Element 'special final alert') -and
            !(Find-Element 'new message 23')
    }
    $current = Export-Comparison 'Export current results' 'comparison-filtered.md'
    if (!$current.Contains("Applied filter $tick FINAL ALERT $tick") -or
        !$current.Contains("Filter options${dot}Literal${dot}Ignore case") -or !$current.Contains('special final alert') -or
        $current.Contains('new message 23') -or $current.Contains('missing response')) {
        throw 'The export did not honor the applied comparison filter'
    }
    $all = Export-Comparison 'Export all changes' 'comparison-all.md'
    foreach ($expected in 'new message 23', 'retry operation', 'missing response', '2 earlier lines dropped',
                          'SSH log comparison', "Scope${dot}$range") {
        if (!$all.Contains($expected)) { throw "The full report omitted '$expected'" }
    }
    if ($all.Contains('Applied filter')) { throw 'The full report inherited the applied comparison filter' }
    # The Shell gets an extensionless path for JSON. Give it a distinct
    # stem so autocomplete cannot offer the Markdown report we just saved.
    $jsonAll = Export-ComparisonJson 'Export all changes' 'json-all-changes.json'
    if ($jsonAll.kind -cne 'w11term-ssh-log-comparison' -or $jsonAll.version -ne 1 -or
        $jsonAll.metadata.view.scope -cne 'all' -or $null -ne $jsonAll.metadata.view.filter -or
        $jsonAll.rows.Count -ne 27 -or $jsonAll.metadata.before.dropped_lines -ne 2 -or
        $jsonAll.metadata.after.scope.kind -cne 'time_range' -or $jsonAll.metadata.counts.unchanged -ne 1) {
        throw 'The full JSON report lost unfiltered rows or source coverage'
    }

    $off = [System.Windows.Automation.ToggleState]::Off
    $regex = '^NEW MESSAGE 2[0-3]$'
    Set-MessageFilter $regex
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'regex metacharacters are literal by default' {
        Find-Element 'No changed messages match the filter'
    }
    (Wait-CheckBox 'Regex' $off).Toggle()
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'regex finds off-page rows by default without case sensitivity' {
        (Find-Element "Messages 1${dash}4 of 4") -and (Find-Element 'new message 23') -and
            !(Find-Element 'new message 19')
    }
    (Wait-CheckBox 'Match case' $off).Toggle()
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'case-sensitive regex excludes lowercase messages' {
        Find-Element 'No changed messages match the filter'
    }

    $regex = $regex.ToLowerInvariant()
    Set-MessageFilter $regex
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'case-sensitive regex matches lowercase messages' {
        (Find-Element "Messages 1${dash}4 of 4") -and (Find-Element 'new message 23')
    }
    Select-NativeComboItem 'Log change category' 'Missing messages' -Close
    $null = Wait-Until 'changing category keeps the applied filter' {
        Find-Element 'No changed messages match the filter'
    }
    Select-NativeComboItem 'Log change category' 'New messages' -Close
    $null = Wait-Until 'returning to the category reapplies its filter' { Find-Element "Messages 1${dash}4 of 4" }

    Set-MessageFilter '['
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'a bad regex leaves the last valid results visible' {
        (Find-Element "Messages 1${dash}4 of 4") -and (Find-Element 'Showing the previous filter results') -and
            (@(Get-NativeTextLabels) -like 'Invalid message filter*')
    }
    $current = Export-Comparison 'Export current results' 'comparison-regex.md'
    if (!$current.Contains("Applied filter $tick $regex $tick") -or
        !$current.Contains("Filter options${dot}Regex${dot}Match case") -or
        !$current.Contains('new message 23') -or $current.Contains('new message 19')) {
        throw 'Export did not keep the last applied regex, case option, and matching rows'
    }

    Set-MessageFilter ''
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'clearing the filter restores the new messages' { Find-Element "Messages 1${dash}20 of 25" }

    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'the combined category contains all 27 changed messages' {
        (Find-Element "Messages 1${dash}20 of 27") -and (Find-Element 'missing response')
    }
    Set-MessageFilter '^(missing response|new message 23|retry operation)$'
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'one filter matches all three change types' {
        (Find-Element "Messages 1${dash}3 of 3") -and
            (Find-Element "New message${dot}Before 0${dot}After 7${dot}Change +7") -and
            (Find-Element "Missing message${dot}Before 1${dot}After 0${dot}Change ${minus}1") -and
            (Find-Element "Frequency changed${dot}Before 1${dot}After 2${dot}Change +1")
    }
    Select-NativeComboItem 'Log message sort order' 'Largest change first' -Close
    Click-Comparison 'Swap Before and After logs'
    $null = Wait-Until 'the combined results are relabeled in swapped order' {
        (Find-Element "Messages 1${dash}3 of 3") -and
            (Find-Element "Missing message${dot}Before 7${dot}After 0${dot}Change ${minus}7") -and
            (Find-Element "New message${dot}Before 0${dot}After 1${dot}Change +1")
    }
    $combined = Export-Comparison 'Export current results' 'comparison-combined.md'
    $top = $combined.IndexOf("$tick new message 23 $tick${dot}Missing message", [StringComparison]::Ordinal)
    $next = $combined.IndexOf("$tick missing response $tick${dot}New message", [StringComparison]::Ordinal)
    if (!$combined.Contains("Current results${dot}All changes") -or
        !$combined.Contains("Sort${dot}Largest change first") -or
        !$combined.Contains("$tick retry operation $tick${dot}Frequency changed") -or
        $top -lt 0 -or $next -le $top -or $combined.Contains('special final alert')) {
        throw 'Combined export lost the filter, ranking, or swapped classifications'
    }
    $json = Export-ComparisonJson 'Export current results' 'json-combined-results.json'
    if ($json.metadata.view.category -cne 'all_changes' -or $json.metadata.view.order -cne 'largest_change' -or
        !$json.metadata.view.filter.regex -or !$json.metadata.view.filter.match_case -or $json.rows.Count -ne 3 -or
        $json.metadata.before.file_name -cne 'after-log.txt' -or $json.rows[0].message -cne 'new message 23' -or
        $json.rows[0].category -cne 'missing' -or $json.rows[0].delta -ne -7 -or
        $json.rows[0].before_count -ne 7 -or $json.rows[0].after_count -ne 0 -or
        $json.rows[0].before_line -ne 27 -or $null -ne $json.rows[0].after_line) {
        throw 'The filtered JSON report lost the ranked rows, signs, or source line numbers'
    }
    Click-Comparison 'Swap Before and After logs'
    $null = Wait-Until 'the combined view restores the original role labels' {
        Find-Element "New message${dot}Before 0${dot}After 7${dot}Change +7"
    }
    Select-NativeComboItem 'Log message sort order' 'Message text' -Close
    Set-MessageFilter ''
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'clearing the filter restores the combined view' { Find-Element "Messages 1${dash}20 of 27" }

    Select-NativeComboItem 'Log message sort order' 'Last occurrence first' -Close
    $null = Wait-Until 'the last lines move to the first page' {
        (Find-Element 'special final alert') -and (Find-Element 'new message 23') -and
            !(Find-Element 'new message 00')
    }
    Set-NativeExpansion 'new message 23' $true
    $null = Wait-Until 'latest-first sorting selects the matching final line' {
        Find-Element "Last entry${dot}Before line $([char]0x2014)${dot}After line 34"
    }
    Click-Comparison 'Swap Before and After logs'
    $null = Wait-Until 'swap rebuilds the combined order against the new After file' {
        (Find-Element "After${dot}before-log.txt") -and (Find-Element 'retry operation') -and
            (Find-Element 'missing response')
    }
    Click-Comparison 'Swap Before and After logs'
    $null = Wait-Until 'swapping back returns the original final rows' {
        (Find-Element "After${dot}after-log.txt") -and !(Find-Element 'retry operation')
    }
    Select-NativeComboItem 'Log message sort order' 'Message text' -Close
    $null = Wait-Until 'restore alphabetical sorting' { Find-Element 'new message 00' }

    Select-NativeComboItem 'Log change category' 'Missing messages' -Close
    $null = Wait-Until 'the missing message is reported' {
        (Find-Element 'missing response') -and (Find-Element "Before 1${dot}After 0${dot}Change ${minus}1")
    }
    Select-NativeComboItem 'Log change category' 'Frequency changes' -Close
    $null = Wait-Until 'different time formats still group the same message' {
        (Find-Element 'retry operation') -and (Find-Element "Before 1${dot}After 2${dot}Change +1")
    }
    Set-MessageFilter '^retry'
    Click-Comparison 'Apply message filter'
    $null = Wait-Until 'frequency results are filtered' {
        $field = Find-Element 'Filter log messages'
        $apply = Find-Element 'Apply message filter' $button
        $field -and $field.Current.IsEnabled -and $apply -and !$apply.Current.IsEnabled -and
            (Find-Element "Messages 1${dash}1 of 1") -and (Find-Element 'retry operation')
    }
    Set-NativeExpansion 'retry operation' $true
    $null = Wait-Until 'the first source line numbers are retained' {
        Find-Element "First entry${dot}Before line 5${dot}After line 2"
    }
    Click-Comparison 'Open Before log entry'
    $null = Wait-Until 'Before inspection accounts for dropped records' {
        (Find-Element 'SSH before@example:22') -and (Find-Element 'Opened at line 5') -and
            (Find-Element "Lines 3${dash}5 of 5") -and (Read-DisplayedHealthLog $window) -like '*retry operation*'
    }
    if (Find-Element 'Next occurrence of compared message' $button) {
        throw 'A singleton should have no occurrence navigation'
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'Back keeps the category, filter, and selected message' {
        $field = Find-Element 'Filter log messages'
        $apply = Find-Element 'Apply message filter' $button
        if (!$field -or !$apply) { return }
        $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
        ($value -ceq '^retry') -and !$apply.Current.IsEnabled -and
            (Find-Element "First entry${dot}Before line 5${dot}After line 2")
    }
    (Wait-CheckBox 'Last occurrence' $off).Toggle()
    $null = Wait-Until 'the single Before entry stays put while After advances' {
        Find-Element "Last entry${dot}Before line 5${dot}After line 3"
    }
    Click-Comparison 'Open After log entry'
    $null = Wait-Until 'open the final retry on the After side' {
        (Find-Element 'Opened at line 3') -and (Find-Element 'SSH after@example:2222')
    }
    Click-Comparison 'Previous occurrence of compared message'
    $null = Wait-Until 'two retries can be inspected without passing the first' {
        $previous = Find-Element 'Previous occurrence of compared message' $button
        (Find-Element "Occurrence 1 of 2${dot}line 2") -and (Find-Element 'Showing line 2') -and
            $previous -and !$previous.Current.IsEnabled
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'the expanded message remembers the last occurrence' {
        Find-Element "Last entry${dot}Before line 5${dot}After line 3"
    }
    $null = Wait-CheckBox 'Last occurrence' ([System.Windows.Automation.ToggleState]::On)
    Click-Comparison 'Swap Before and After logs'
    $null = Wait-Until 'swap reverses sources and frequency deltas' {
        (Find-Element "Before${dot}after-log.txt") -and (Find-Element "After${dot}before-log.txt") -and
            (Find-Element "Before 2${dot}After 1${dot}Change ${minus}1")
    }
    Set-NativeExpansion 'retry operation' $true
    Click-Comparison 'Open Before log entry'
    $null = Wait-Until 'opening Before follows the swapped source order' {
        (Find-Element 'Opened at line 2') -and (Find-Element 'SSH after@example:2222') -and
            (Read-DisplayedHealthLog $window) -like '*retry operation*'
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'the swapped comparison is restored' {
        (Find-Element "Before${dot}after-log.txt") -and (Find-Element "After${dot}before-log.txt")
    }
    $swapped = Export-Comparison 'Export current results' 'comparison-swapped.md'
    if (!$swapped.Contains("## Before`n`n- File $tick after-log.txt $tick") -or
        !$swapped.Contains("## After`n`n- File $tick before-log.txt $tick") -or
        !$swapped.Contains("Before 2${dot}After 1${dot}Change ${minus}1${dot}First entry${dot}Before line 2${dot}After line 5") -or
        !$swapped.Contains("Last entry${dot}Before line 3${dot}After line 5")) {
        throw 'The exported report lost the swapped source order, counts, or line numbers'
    }
    Save-Comparison 'Save reopenable log comparison' 'Save SSH log comparison' $bundle

    Click-Comparison 'Return to diagnostics overview'
    Click-Comparison "Reopen comparison SSH log snapshots${dot}before-log.txt $arrow after-log.txt"
    Wait-Comparison

    Click-Comparison 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026)
    foreach ($source in @(@{ Title = 'Choose baseline diagnostic'; Path = $before },
                          @{ Title = 'Choose after SSH log snapshot'; Path = $after })) {
        $picker = Wait-OwnedDialog $source.Title
        Enter-OpenDialogPath $picker $source.Path
        $null = Wait-Until "select the $($source.Title) file" { [FixtureDialog]::ClickButton($picker, 1) }
    }
    Wait-Comparison

    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $reply = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$before,'--compare-with',$after)
    if ($reply.kind -cne 'health-log' -or !$reply.comparison) { throw 'The control pipe did not report the log comparison' }
    Wait-Comparison

    Click-Comparison 'Return to diagnostics overview'
    Rename-Item -LiteralPath $before -NewName 'moved-before.txt'
    Rename-Item -LiteralPath $after -NewName 'moved-after.txt'
    Click-Comparison ('Open saved diagnostic' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $picker $bundle
    $null = Wait-Until 'open the comparison bundle file' { [FixtureDialog]::ClickButton($picker, 1) }
    Wait-ReopenedBundle
    Click-Comparison 'Open complete Before log'
    $null = Wait-Until 'the swapped Before source comes from the archive after both files moved' {
        (Find-Element 'SSH after@example:2222') -and
            (Read-DisplayedHealthLog $window) -like '*special final alert*'
    }
    if (Find-Element 'Next occurrence of compared message' $button) {
        throw 'Opening a full source selected a comparison row'
    }
    Click-Comparison 'Return to SSH log comparison'
    Wait-ReopenedBundle
    Set-NativeExpansion 'missing response' $true
    $null = Wait-Until 'open the archived singleton' { Find-Element 'Open After log entry' $button }
    if (Find-Element 'Last occurrence') { throw 'A singleton has no second occurrence to choose' }
    Click-Comparison 'Open After log entry'
    $null = Wait-Until 'the archived source still contains its original entries' {
        (Find-Element 'Opened at line 4') -and (Find-Element 'SSH before@example:22') -and
            (Read-DisplayedHealthLog $window) -like '*missing response*'
    }
    Click-Comparison 'Return to SSH log comparison'
    Wait-ReopenedBundle
    Click-Comparison 'Return to diagnostics overview'
    Click-Comparison 'Reopen offline-comparison.w11log'
    Wait-ReopenedBundle
    $reply = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log-comparison','--file',$bundle)
    if ($reply.kind -cne 'health-log-comparison' -or !$reply.comparison) {
        throw 'The control pipe did not report a reopenable comparison'
    }
    Wait-ReopenedBundle
    $openBundle = @('open-diagnostic','--window',"$windowId",'--kind','health-log-comparison','--file',$bundle)
    $search = & $Cli search-ssh-log $bundle --side after 'missing response' | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$search.ok) { throw 'Unable to search the archived After log' }
    $reply = Control ($openBundle + @('--side',$search.result.archive.side,'--line',"$($search.result.matches[0].line)"))
    if ($reply.side -cne 'after' -or $reply.line -ne 4 -or !$reply.comparison -or $reply.kind -cne 'health-log-comparison') {
        throw "Unexpected archived line receipt $($reply | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'a search hit opens in the archived After log' {
        (Find-Element 'Opened at line 4') -and (Find-Element 'SSH before@example:22') -and
            (Find-Element "Saved After${dot}before-log.txt${dot}offline-comparison.w11log") -and
            (Read-DisplayedHealthLog $window) -like '*missing response*'
    }
    Click-Comparison 'Copy log entry'
    $null = Wait-Until 'the copied reference identifies the archived member and original line' {
        $copied = Read-ClipboardFixture
        if (!$copied) { return }
        $parts = $copied -split '\r\n'
        $parts.Count -eq 7 -and $parts[0] -ceq 'SSH before@example:22' -and
            $parts[1] -ceq 'System journal' -and $parts[2].StartsWith('Comparison ') -and
            [FixtureDialog]::SameFile($bundle, $parts[2].Substring(11)) -and
            $parts[3] -ceq 'Saved side After' -and $parts[4] -ceq 'Snapshot before-log.txt' -and
            $parts[5] -ceq 'Line 4' -and $parts[6].EndsWith('missing response')
    }
    Click-Comparison 'Return to SSH log comparison'
    Wait-ReopenedBundle
    $reply = Control ($openBundle + @('--side','before','--at-time','2026-11-01T01:20:00-08:00'))
    $resolved = [DateTimeOffset]::Parse($reply.timestamp, $invariant)
    $expected = [DateTimeOffset]::Parse('2026-11-01T09:20:00Z', $invariant).ToLocalTime()
    if ($reply.side -cne 'before' -or $reply.line -ne 3 -or $resolved.UtcDateTime -ne $expected.UtcDateTime -or
        $resolved.Offset -ne $expected.Offset) {
        throw "Unexpected archived timestamp receipt $($reply | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'an exact instant selects the second occurrence of the repeated hour' {
        (Find-Element 'Opened at line 3') -and (Find-Element "Opened at timestamp $($reply.timestamp)") -and
            (Find-Element "Saved Before${dot}after-log.txt${dot}offline-comparison.w11log") -and
            (Find-Element 'SSH after@example:2222')
    }
    Click-Comparison 'Return to SSH log comparison'
    Wait-ReopenedBundle
    $groupBefore = Join-Path $State 'group-before.txt'
    $groupAfter = Join-Path $State 'group-after.txt'
    $groupBundle = Join-Path $State 'grouped-comparison.w11log'
    $header = "w11term SSH log snapshot`nSSH group@example:22`nSystem journal`nRecent entries`nOriginal log timestamps`n`n"
    $utf8 = [Text.UTF8Encoding]::new($false)
    [IO.File]::WriteAllText($groupBefore, $header + "request 100 failed`nrequest 101 failed`nhealthy`n", $utf8)
    [IO.File]::WriteAllText($groupAfter, $header + "request 201 failed`nrequest 202 failed`nrequest 203 failed`nhealthy`n", $utf8)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$groupBefore,'--compare-with',$groupAfter)
    $baseCounts = "3 new${dot}2 missing${dot}0 frequency changes${dot}1 unchanged"
    $groupedCounts = "0 new${dot}0 missing${dot}1 frequency changes${dot}1 unchanged"
    $null = Wait-Until 'different request IDs are initially separate' { Find-Element $baseCounts }
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'all ungrouped changes are visible' { Find-Element "Messages 1${dash}5 of 5" }
    Set-NativeExpansion 'Message grouping' $true
    $groupPattern = '[0-9]+'
    Set-GroupingRegex $groupPattern
    Submit-LogField 'Grouping regex'
    $null = Wait-Until 'different request IDs group into a frequency change' {
        (Find-Element $groupedCounts) -and (Find-Element 'request * failed') -and
            (Find-Element "Frequency changed${dot}Before 2${dot}After 3${dot}Change +1")
    }
    Set-GroupingRegex '['
    Click-Comparison 'Apply message grouping'
    $null = Wait-Until 'an invalid rule keeps the applied grouping' {
        (Find-Element $groupedCounts) -and (@(Get-NativeTextLabels) -like 'Invalid grouping regex*')
    }
    $groupReport = Export-Comparison 'Export current results' 'grouped-comparison.md'
    if (!$groupReport.Contains("Grouping regex $tick $groupPattern $tick") -or
        !$groupReport.Contains('request * failed') -or $groupReport.Contains('request 100 failed')) {
        throw 'Markdown lost the applied grouping or exposed a raw message as a group key'
    }
    $groupJson = Export-ComparisonJson 'Export current results' 'json-grouped-results.json'
    if ($groupJson.metadata.grouping_regex -cne $groupPattern -or $groupJson.rows.Count -ne 1 -or
        $groupJson.rows[0].before_last_line -ne 2 -or $groupJson.rows[0].after_last_line -ne 3 -or
        $groupJson.rows[0].message -cne 'request * failed' -or $groupJson.rows[0].delta -ne 1) {
        throw 'The JSON report lost the applied grouping or the grouped count change'
    }
    Save-Comparison 'Save reopenable log comparison' 'Save SSH log comparison' $groupBundle
    $reply = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log-comparison','--file',$groupBundle)
    if (!$reply.comparison) { throw 'The grouped archive did not reopen as a comparison' }
    $null = Wait-Until 'the saved archive restores the regex and grouped results' {
        (Find-Element $groupBundle) -and (Find-Element $groupedCounts) -and (Find-Element 'request * failed')
    }
    Set-NativeExpansion 'request * failed' $true
    Click-Comparison 'Open Before log entry'
    $null = Wait-Until 'a grouped result opens its original source text' {
        (Find-Element 'Opened at line 1') -and (Read-DisplayedHealthLog $window) -like '*request 100 failed*'
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'the grouped archive is restored' { Find-Element $groupBundle }
    (Wait-CheckBox 'Last occurrence' $off).Toggle()
    $null = Wait-Until 'both grouped sides point at the final matching source lines' {
        Find-Element "Last entry${dot}Before line 2${dot}After line 3"
    }
    Click-Comparison 'Open Before log entry'
    $null = Wait-Until 'the grouped archive opens its final unmasked request' {
        (Find-Element 'Opened at line 2') -and (Read-DisplayedHealthLog $window) -like '*request 101 failed*'
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'returning keeps the grouped comparison' { Find-Element $groupBundle }
    Click-Comparison 'Open After log entry'
    $field = Wait-Until 'find in the compared log' { Find-Element 'Find in ssh log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('healthy')
    Click-Comparison 'Find'
    $null = Wait-Until 'find a different message' { Find-Element "Match 1 of 1${dot}line 4" }
    Click-Comparison 'Previous occurrence of compared message'
    $null = Wait-Until 'the middle occurrence retains the independent search' {
        (Find-Element "Occurrence 2 of 3${dot}line 2") -and (Find-Element 'Showing line 2') -and
            (Find-Element "Match 1 of 1${dot}line 4") -and (Read-DisplayedHealthLog $window) -like '*request 202 failed*'
    }
    Click-Comparison 'Next occurrence of compared message'
    $null = Wait-Until 'the last occurrence stops at the end of the group' {
        $next = Find-Element 'Next occurrence of compared message' $button
        (Find-Element "Occurrence 3 of 3${dot}line 3") -and (Find-Element 'Showing line 3') -and
            $next -and !$next.Current.IsEnabled
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'the comparison still selects last entries' {
        Find-Element "Last entry${dot}Before line 2${dot}After line 3"
    }
    Set-NativeExpansion 'Message grouping' $true
    Set-GroupingRegex ''
    Click-Comparison 'Apply message grouping'
    $null = Wait-Until 'clearing the regex restores exact grouping' {
        (Find-Element $baseCounts) -and !(Find-Element 'request * failed')
    }

    $cliBundle = Join-Path $State 'cli comparison.w11log'
    $receipt = & $Cli compare-ssh-logs $groupBefore $groupAfter --archive --swap --group-regex $groupPattern --output-file $cliBundle | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$receipt.ok -or $receipt.result.path -ne $cliBundle) {
        throw 'The CLI did not save the reopenable comparison'
    }
    [IO.File]::Move($groupBefore, (Join-Path $State 'moved-group-before.txt'))
    [IO.File]::Move($groupAfter, (Join-Path $State 'moved-group-after.txt'))
    $reply = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log-comparison','--file',$cliBundle)
    if (!$reply.comparison) { throw 'The CLI archive did not reopen as a comparison' }
    $null = Wait-Until 'the CLI archive displays the saved message grouping' {
        (Find-Element $cliBundle) -and (Find-Element $groupedCounts)
    }
    Set-NativeExpansion $order $true
    $null = Wait-Until 'swapped archived logs diverge after the grouped requests' {
        (Find-Element "Matched pairs before the difference${dot}2") -and
            (Find-Element "Before line 3${dot}request * failed") -and (Find-Element "After line 3${dot}healthy")
    }
    Set-NativeExpansion $order $false
    Select-NativeComboItem 'Log change category' 'All changes' -Close
    $null = Wait-Until 'the CLI bundle restores the grouped changes in swapped order' {
        (Find-Element "Frequency changed${dot}Before 3${dot}After 2${dot}Change ${minus}1")
    }
    Set-NativeExpansion 'request * failed' $true
    Click-Comparison 'Open Before log entry'
    $null = Wait-Until 'the CLI bundle retains the original raw log text' {
        (Find-Element 'Opened at line 1') -and (Read-DisplayedHealthLog $window) -like '*request 201 failed*'
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'restored the grouped CLI archive' { Find-Element $cliBundle }
    [IO.File]::WriteAllText($groupBefore, $header + "same entry`n", $utf8)
    [IO.File]::WriteAllText($groupAfter, $header.Replace('group@example', 'other@example') + "same entry`n", $utf8)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$groupBefore,'--compare-with',$groupAfter)
    $none = "0 new${dot}0 missing${dot}0 frequency changes${dot}1 unchanged"
    $null = Wait-Until 'two identical log bodies have no changed messages' { Find-Element $none }
    Set-NativeExpansion $order $true
    $null = Wait-Until 'identical sequences report their matched pair' {
        (Find-Element "Same message order${dot}1 matched pair") -and !(Find-Element 'Open Before difference' $button)
    }
    Set-NativeExpansion $order $false
    Click-Comparison 'Open complete After log'
    $null = Wait-Until 'a log can be inspected without any changed rows' {
        (Find-Element 'SSH other@example:22') -and (Read-DisplayedHealthLog $window) -like '*same entry*'
    }
    Click-Comparison 'Return to SSH log comparison'
    $null = Wait-Until 'Back restores the empty comparison' { Find-Element $none }
    $timedBefore = Join-Path $State 'timed-before.txt'
    $timedAfter = Join-Path $State 'timed-after.txt'
    [IO.File]::WriteAllText($timedBefore, $header + "2026-02-01T00:00:00Z start`n2026-02-01T00:00:00.2Z retry`n2026-02-01T00:00:00.4Z retry`n2026-02-01T00:00:00.7Z ready`n", $utf8)
    [IO.File]::WriteAllText($timedAfter, $header.Replace('group@example', 'other@example') + "2026-05-01T12:00:00Z start`n2026-05-01T12:00:00.2Z retry`n2026-05-01T12:00:01.2Z retry`n2026-05-01T12:00:01.3Z ready`n", $utf8)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$timedBefore,'--compare-with',$timedAfter)
    $null = Wait-Until 'timed sources have identical counts' {
        (Find-Element "0 new${dot}0 missing${dot}0 frequency changes${dot}3 unchanged") -and
            (Find-Element "Before${dot}timed-before.txt")
    }
    Set-NativeExpansion $order $true
    $null = Wait-Until 'duration changes are visible even when message order matches' {
        (Find-Element "Same message order${dot}4 matched pairs") -and
            (Find-Element "Timed steps${dot}3 of 3") -and
            (Find-Element "Largest delay${dot}+800 ms${dot}Step 2") -and
            (Find-Element "Largest speedup${dot}${minus}200 ms${dot}Step 3")
    }
    Click-Comparison 'Open After end of step 2 at line 3' -Link
    $null = Wait-Until 'the slow retry opens its After endpoint' {
        (Find-Element 'SSH other@example:22') -and (Find-Element 'Opened at line 3')
    }
    Click-Comparison 'Return to SSH log comparison'
    Click-Comparison 'Open Before start of step 2 at line 2' -Link
    $null = Wait-Until 'the same step can be opened at its Before start after returning' {
        (Find-Element 'SSH group@example:22') -and (Find-Element 'Opened at line 2')
    }
    Click-Comparison 'Return to SSH log comparison'
    Click-Comparison 'Swap Before and After logs'
    $null = Wait-Until 'swapping sources drops the old timing links' {
        (Find-Element "Before${dot}timed-after.txt") -and !(Find-Element 'Open After end of step 2 at line 3')
    }
    Set-NativeExpansion $order $true
    $null = Wait-Until 'the old delay is now a speedup' { Find-Element "Largest speedup${dot}${minus}800 ms${dot}Step 2" }
    Click-Comparison 'Open After end of step 2 at line 3' -Link
    $null = Wait-Until 'the step link follows the swapped source' {
        (Find-Element 'SSH group@example:22') -and (Find-Element 'Opened at line 3')
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Comparing saved logs started a terminal session' }

    Close-FixtureApp $app
    $app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log-comparison',('"' + $bundle + '"'),
          '--side','after','--line','4') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'archived-line.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'archive control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $null = Wait-Until 'startup selects the original line in the archived After log' {
        (Find-Element 'Opened at line 4') -and (Find-Element 'SSH before@example:22') -and
            (Read-DisplayedHealthLog $window) -like '*missing response*'
    }
    Set-NativeExpansion 'Log bookmarks' $true
    Click-Comparison 'Bookmark highlighted line'
    $name = Wait-Until 'name the archived bookmark' { Find-Element 'Bookmark name' $edit }
    $name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Lost reply')
    Click-Comparison 'Save bookmark'
    $null = Wait-Until 'the archived bookmark is saved' { Find-Element 'Open bookmark line 4' $button }
    Set-NativeExpansion 'Log bookmarks' $false
    Click-Comparison 'Return to SSH log comparison'
    Wait-ReopenedBundle
    Rename-Item -LiteralPath $bundle -NewName 'relocated pair.w11log'
    Copy-Item -LiteralPath $groupBundle -Destination $bundle
    Search-LogBookmarks 'Lost reply'
    Click-Comparison "Lost reply    offline-comparison.w11log${dot}After${dot}before@example:22${dot}Line 4"
    $null = Wait-Until 'a different archive at the old path fails the member digest check' {
        (Get-NativeTextLabels) -match 'The snapshot changed since this line was bookmarked'
    }
    Click-Comparison ('Locate matching comparison' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Locate matching SSH log comparison'
    $bundle = Join-Path $State 'relocated pair.w11log'
    Enter-OpenDialogPath $picker $bundle
    $null = Wait-Until 'select the relocated archive' { [FixtureDialog]::ClickButton($picker, 1) }
    $null = Wait-Until 'recovery verifies the same side and original line' {
        (Find-Element 'Opened at line 4') -and (Find-Element 'SSH before@example:22') -and
            (Read-DisplayedHealthLog $window) -like '*missing response*'
    }
    Click-Comparison 'Return to SSH log comparison'
    Wait-ReopenedBundle
    Search-LogBookmarks 'relocated pair'
    Click-Comparison "Lost reply    relocated pair.w11log${dot}After${dot}before@example:22${dot}Line 4"
    $null = Wait-Until 'the palette reopens the verified archive' {
        (Find-Element 'Opened at line 4') -and (Find-Element 'SSH before@example:22')
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening an archived log launched a session' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
