param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$env:LOCALAPPDATA = Join-Path $State 'LocalAppData'
$env:W11TERM_DATA_DIR = Join-Path $env:LOCALAPPDATA 'w11term'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'partial-reply.md'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR)
$launch = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '130', '--rows', '36')
$command = 'Draft a Bash command with OpenRouter'
$budgetStart = [DateTime]::Today

function Wait-IdleTimeout([string]$Expected) {
    $null = Wait-Until "review idle timeout $Expected" {
        try {
            $control = Find-Element 'Idle timeout for this request' ([System.Windows.Automation.ControlType]::ComboBox)
            if (!$control) { return }
            $selected = @($control.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq "Idle timeout $([char]0xb7) $Expected"
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Test-ReplyFile([string]$Name, [string]$Stem, [string]$Body, [switch]$Partial) {
    $title = 'Save reply as Markdown'
    $suggestion = 'analysis-reply.md'
    if ($Partial) {
        $title = 'Save incomplete reply as Markdown'
        $suggestion = 'analysis-reply-incomplete.md'
    }
    Click ($Name + ' as Markdown' + [char]0x2026)
    $dialog = Wait-OwnedDialog $title
    $path = Join-Path $State "export-$Stem.md"
    $null = Wait-Until 'timestamped Markdown suggestion' {
        [FixtureDialog]::SetTimestampedFilename($dialog, "export-$Stem", $suggestion)
    }
    $null = Wait-Until 'save the selected reply' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until "$Stem reply file with the default Markdown extension" { [IO.File]::Exists($path) }
    $text = [IO.File]::ReadAllText($path)
    if ($Partial) {
        if (!$text.StartsWith('> **Incomplete reply.** ') -or !$text.Contains("`n`n")) {
            throw 'Missing completion warning before partial reply'
        }
        $text = $text.Substring($text.IndexOf("`n`n") + 2)
    }
    if ($text -cne $Body) { throw "Unexpected content in $Stem" }
}

function Get-StreamControl([string]$Id) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
    Find-NativeFixtureElement $condition
}

function Test-BackgroundReply([string]$Stage, [string]$Status, [string]$Result) {
    $tabType = [System.Windows.Automation.ControlType]::TabItem
    $selectionItem = [System.Windows.Automation.SelectionItemPattern]::Pattern
    $suffix = ' ' + [char]0xb7 + ' OpenRouter assistance'
    $null = Wait-Until "switch away during $Stage" {
        try {
            $lab = Find-Element 'Terminal lab' $tabType
            if (!$lab) { return }
            $select = $lab.GetCurrentPattern($selectionItem)
            if (!$select.Current.IsSelected) { $select.Select(); return }
            Find-Element ($Status + $suffix) $tabType
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    $dot = ' ' + [char]0xb7 + ' '
    $prefix = "OpenRouter assistance    Tab 2$dot"
    if ($Stage -eq 'background') {
        Run-Palette 'Show tab activity' -Enter
        $null = Wait-Until 'the palette opens an editable activity query' {
            ([string](Read-AnalysisField 'Search tabs')).Trim() -ceq 'has:status'
        }
    } else {
        Run-Palette ('Find tab' + [char]0x2026)
        Set-Field 'Search tabs' 'has:status'
    }
    $null = Wait-Until 'the ongoing reply appears in Find tab' {
        (Find-Element ($prefix + 'Receiving reply') $button) -or (Find-Element ($prefix + 'Waiting for reply') $button)
    }
    [IO.File]::WriteAllText((Join-Path $State $Stage), '')
    $null = Wait-Until "Find tab follows the reply through $Result" {
        (Find-Element ($Result + $suffix) $tabType) -and (Find-Element ($prefix + $Result) $button)
    }
    $query = if ($Stage -eq 'interrupted') { 'is:error interrupted' } else { 'is:done ready' }
    Set-Field 'Search tabs' $query
    $null = Wait-Until 'the matching completion status is searchable' { Find-Element ($prefix + $Result) $button }
    Press-Key 27
    $null = Wait-Until 'close Find tab without acknowledging the result' {
        !(Find-Element 'Search tabs' $edit) -and (Find-Element ($Result + $suffix) $tabType)
    }
    $lab = Find-Element 'Terminal lab' $tabType
    if (!$lab.GetCurrentPattern($selectionItem).Current.IsSelected) {
        throw 'Background analysis took focus from the terminal'
    }
    $null = Wait-Until "returning clears $Result" {
        try {
            $selected = Find-Element 'OpenRouter assistance' $tabType
            if ($selected -and $selected.GetCurrentPattern($selectionItem).Current.IsSelected) { return $true }
            $ready = Find-Element ($Result + $suffix) $tabType
            if ($ready) { $ready.GetCurrentPattern($selectionItem).Select() }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Test-StreamViewport {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $viewport = Get-StreamControl 'openrouter-stream-viewport'
    $frame = $root.Current.BoundingRectangle
    $short = $viewport.Current.BoundingRectangle
    $origin = (Get-StreamControl 'openrouter-preview').Current.BoundingRectangle.Left
    if ($short.Width -lt $frame.Width * 0.88 -or $short.Height -lt $frame.Height * 0.55) {
        throw "The streaming viewport does not fill the tab. Frame $frame, viewport $short"
    }
    [IO.File]::WriteAllText((Join-Path $State 'short-visible'), '')
    $scroll = $viewport.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $null = Wait-Until 'long, wrapping preview retains its first line and follows the latest line' {
        $text = (Get-StreamControl 'openrouter-preview').Current.Name
        $text -like 'Discard this*Long reply marker*' -and $scroll.Current.VerticallyScrollable -and
            $scroll.Current.VerticalScrollPercent -ge 97
    }
    $long = (Get-StreamControl 'openrouter-stream-viewport').Current.BoundingRectangle
    $left = (Get-StreamControl 'openrouter-preview').Current.BoundingRectangle.Left
    if ([Math]::Abs($long.Left - $short.Left) -gt 1 -or [Math]::Abs($left - $origin) -gt 1 -or
        [Math]::Abs($long.Width - $short.Width) -gt 1 -or [Math]::Abs($long.Height - $short.Height) -gt 1 -or
        [Math]::Abs($long.Top - $short.Top) -gt 1 -or $scroll.Current.HorizontallyScrollable) {
        throw "Preview moved or overflowed horizontally. $short / $origin changed to $long / $left"
    }
    # Growing the viewport can lower its maximum offset without user scrolling.
    $transform = $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern)
    $transform.Resize($frame.Width, [Math]::Round($frame.Height * 0.8))
    $null = Wait-Until 'the preview gets shorter' {
        $viewport.Current.BoundingRectangle.Height -lt $short.Height - 20
    }
    $scroll.SetScrollPercent(-1, 100)
    $null = Wait-Until 'the smaller viewport is at its end' { $scroll.Current.VerticalScrollPercent -ge 99 }
    $transform.Resize($frame.Width, $frame.Height)
    $null = Wait-Until 'restoring the viewport keeps automatic scrolling on' {
        $viewport.Current.BoundingRectangle.Height -gt $short.Height - 10 -and
            (Find-Element 'Pause scrolling' $button)
    }
    Click 'Find in streaming reply'
    $null = Wait-Until 'search pauses the reader and focuses its field' {
        (Find-Element 'Resume scrolling' $button) -and
            (Find-Element 'Find in analysis' $edit).Current.HasKeyboardFocus
    }
    Set-Field 'Find in analysis' 'short line'
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'the last matching line in the paused prefix' {
        Find-Element "Match 85 of 85${dot}Paused reply${dot}Line 87"
    }
    if ((Find-Element 'Search analysis in') -or (Find-Element 'New analysis from match' $button)) {
        throw 'A partial reply exposed conversation tools'
    }
    $null = Press-FocusedKey 0x0d
    $null = Wait-Until 'Enter wraps to the first match' {
        Find-Element "Match 1 of 85${dot}Paused reply${dot}Line 3"
    }
    $null = Press-FocusedKey 0x1b
    $null = Wait-Until 'Esc closes search but leaves scrolling paused' {
        !(Find-Element 'Find in analysis' $edit) -and (Find-Element 'Resume scrolling' $button)
    }
    Click 'Resume scrolling'
    $null = Wait-Until 'the reply follows again after closing search' {
        (Find-Element 'Pause scrolling' $button) -and $scroll.Current.VerticalScrollPercent -ge 97
    }
    $scroll.SetScrollPercent(-1, 0)
    $null = Wait-Until 'scrolling back pauses before another chunk arrives' {
        $scroll.Current.VerticalScrollPercent -le 1 -and (Find-Element 'Resume scrolling' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'advance'), '')
    $null = Wait-Until 'the reader can reveal the first update' {
        (Find-Element 'Read new text' $button).Current.IsEnabled -and
            (Get-StreamControl 'openrouter-preview').Current.Name -notlike '*First update while reading*'
    }
    Click 'Read new text'
    $null = Wait-Until 'the first update is visible without following the end' {
        (Get-StreamControl 'openrouter-preview').Current.Name -like '*First update while reading*' -and
            !(Find-Element 'Read new text' $button).Current.IsEnabled -and
            (Find-Element 'Resume scrolling' $button) -and $scroll.Current.VerticalScrollPercent -le 1
    }
    [IO.File]::WriteAllText((Join-Path $State 'reading'), '')
    $bufferedBytes = ("`n" + ("another line`n" * 22) + 'Buffered marker').Length
    $null = Wait-Until 'the status counts the exact update held behind the paused reader' {
        (Get-StreamControl 'openrouter-stream-status').Current.Name -like "* $bufferedBytes B buffered"
    }
    if ($scroll.Current.VerticalScrollPercent -gt 1 -or
        (Get-StreamControl 'openrouter-preview').Current.Name -like '*Buffered marker*') {
        throw 'Reading was interrupted by an incoming chunk'
    }
    Click 'Find in streaming reply'
    Set-Field 'Find in analysis' 'Buffered marker'
    $null = Wait-Until 'buffered lines stay outside paused search' {
        Find-Element 'No matches in the paused reply'
    }
    Click 'Search new text'
    $null = Wait-Until 'one refresh searches buffered lines without resuming the stream' {
        (Get-NativeTextLabels) -like 'Match 1 of 1 * Paused reply *' -and
            (Find-Element 'Find in analysis' $edit).Current.HasKeyboardFocus -and
            !(Find-Element 'Search new text' $button).Current.IsEnabled -and
            (Find-Element 'Resume scrolling' $button)
    }
    Click 'Resume scrolling'
    $null = Wait-Until 'resume reveals all the intervening text and follows the reply again' {
        (Get-StreamControl 'openrouter-preview').Current.Name -like 'Discard this*Long reply marker*Buffered marker*' -and
            $scroll.Current.VerticalScrollPercent -ge 97 -and (Find-Element 'Stop and keep' $button -Visible)
    }
}

function Wait-ReaderHeading([string]$Name) {
    $stateInfo = @{ Heading = $Name }
    try {
        $null = Wait-Until "reader scrolls to $Name" {
            $reader = Get-StreamControl 'analysis-match-reader'
            if (!$reader) { return }
            $pattern = $reader.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
            $box = $reader.Current.BoundingRectangle
            $stateInfo.View = $box.ToString()
            $stateInfo.Scroll = $pattern.Current.VerticalScrollPercent
            $stateInfo.Size = $pattern.Current.VerticalViewSize
            $elements = $reader.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
            foreach ($element in $elements) {
                if (([string]$element.Current.Name).TrimEnd() -cne $Name) { continue }
                $bounds = $element.Current.BoundingRectangle
                $stateInfo.Bounds = $bounds.ToString()
                if ($pattern.Current.VerticallyScrollable -and !$element.Current.IsOffscreen -and
                    $bounds.Height -gt 0 -and $bounds.Top -ge $box.Top - 1 -and $bounds.Bottom -le $box.Bottom + 1) {
                    return $true
                }
            }
        }
    } catch {
        $stateInfo.Match = (Get-NativeTextLabels) -like 'Match * of *'
        throw "$_ Reader details $($stateInfo | ConvertTo-Json -Compress)"
    }
}

function Test-ReplyJumps {
    $menu = 'Jump in analysis'
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $start = (Find-Element $menu $button -Visible).Current.BoundingRectangle.Top
    $dot = ' ' + [char]0xb7 + ' '
    Invoke-NativeMenuAction $menu "2${dot}Next steps"
    $null = Wait-Until 'the selected Markdown heading and navigation button are visible' {
        $elements = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
        $elements | Where-Object { !$_.Current.IsOffscreen -and ([string]$_.Current.Name).TrimEnd() -eq 'Next steps' } | Select-Object -First 1
    }
    Invoke-NativeMenuAction $menu 'Ask a follow-up'
    $null = Wait-Until 'jumping to the follow-up focuses the editable question' {
        $field = Find-Element 'Ask a follow-up' $edit -Visible
        $field -and $field.Current.HasKeyboardFocus
    }
    $end = (Find-Element $menu $button -Visible).Current.BoundingRectangle.Top
    if ([Math]::Abs($start - $end) -gt 1) { throw 'Jump menu moved with the document' }
    Set-Field 'Ask a follow-up' 'draft remains here'
    Invoke-NativeMenuAction $menu 'Top of analysis'
    $null = Wait-Until 'the original controls and jump button are reachable again' {
        (Find-Element 'Model settings' $button -Visible) -and (Find-Element $menu $button -Visible)
    }
    Invoke-NativeMenuAction $menu 'Latest reply'
    $null = Wait-Until 'latest response controls are in the viewport' {
        Find-Element 'Find in analysis' $button -Visible
    }
    if ((Read-AnalysisField 'Ask a follow-up') -cne 'draft remains here') {
        throw 'Local navigation changed the unsent follow-up'
    }
    Click 'Find in analysis'
    $null = Wait-Until 'analysis search field receives keyboard focus' {
        (Find-Element 'Find in analysis' $edit).Current.HasKeyboardFocus
    }
    Set-Field 'Find in analysis' '##'
    Wait-ReaderHeading 'Next steps'
    if (!(Find-Element 'Find in analysis' $edit).Current.HasKeyboardFocus) {
        throw 'Revealing the matching block stole focus from the search field'
    }
    $null = Press-FocusedKey 0x0d
    Wait-ReaderHeading 'New answer'
    if (!(Find-Element 'Find in analysis' $edit).Current.HasKeyboardFocus) {
        throw 'Stepping between matches lost keyboard focus'
    }
    Click 'Next analysis match'
    Wait-ReaderHeading 'Next steps'
    Select-NativeComboItem 'Search analysis in' 'Original input' -Close
    $null = Wait-Until 'restricting search hides the matching reply and retains the phrase' {
        (Find-Element 'No matches in this selection') -and
            (Read-AnalysisField 'Find in analysis') -ceq '##' -and
            !(Find-Element 'New analysis from match' $button)
    }
    Set-Field 'Find in analysis' 'show the uptime'
    $null = Wait-Until 'original input is searchable in isolation' {
        !(Find-Element 'Show in reply' $button) -and
            (Get-NativeTextLabels) -like 'Match 1 of 1 * Original input * Line 1'
    }
    Select-NativeComboItem 'Search analysis in' 'Replies' -Close
    $null = Wait-Until 'replies exclude the original request' { Find-Element 'No matches in this selection' }
    Set-Field 'Find in analysis' '##'
    Wait-ReaderHeading 'Next steps'
    Click 'Show in reply'
    $null = Wait-Until 'the selected heading is in view in the conversation' {
        if ((Find-Element 'Find in analysis' $edit) -or !(Find-Element $menu $button -Visible)) { return }
        $elements = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
        $elements | Where-Object { !$_.Current.IsOffscreen -and ([string]$_.Current.Name).TrimEnd() -eq 'Next steps' } | Select-Object -First 1
    }
    $null = Wait-Until 'the unsent follow-up survives search navigation' {
        (Read-AnalysisField 'Ask a follow-up') -ceq 'draft remains here'
    }
    Click 'Back to search results'
    Wait-ReaderHeading 'Next steps'
    $null = Wait-Until 'the original match and phrase return with focus in Find' {
        (Get-NativeTextLabels) -like 'Match 2 of 2 * Reply 1 *' -and
            (Read-AnalysisField 'Find in analysis') -ceq '##' -and
            (Find-Element 'Find in analysis' $edit).Current.HasKeyboardFocus
    }
    $null = Press-FocusedKey 0x0d
    Wait-ReaderHeading 'New answer'
    Click 'Show in reply'
    Click 'Back to search results'
    Wait-ReaderHeading 'New answer'
    $null = Wait-Until 'returning keeps the first occurrence selected' {
        (Get-NativeTextLabels) -like 'Match 1 of 2 * Reply 1 * Line 1'
    }
    Click 'Close analysis search'
    $null = Wait-Until 'closing the restored search returns to the draft once' {
        !(Find-Element 'Back to search results' $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'draft remains here'
    }
    Set-Field 'Ask a follow-up' ''
}

function Test-BudgetMonth {
    $today = [DateTime]::Today
    $today.Month -eq $budgetStart.Month -and $today.Year -eq $budgetStart.Year
}

function Wait-BudgetStatus([switch]$Reached) {
    $null = Wait-Until 'monthly reminder reflecting completed charges' {
        $labels = Get-NativeTextLabels
        # A local month boundary may split our two paid replies.
        if ($Reached -and !(Test-BudgetMonth)) { return $labels -like 'Monthly budget *$0.02*' }
        if ($Reached) { return $labels -like 'Monthly budget reached*$0.02*' }
        $labels -like 'Monthly budget remaining*$0.02*'
    }
}

function Assert-CliBudget([switch]$Enabled, [switch]$Reached) {
    $json = (& $Cli analysis-usage --budget) -join [Environment]::NewLine
    if ($LASTEXITCODE -ne 0) { throw 'Offline analysis-usage --budget failed' }
    $response = $json | ConvertFrom-Json
    if ($response.ok -ne $true -or $response.result.PSObject.Properties.Name -cnotcontains 'budget') {
        throw 'Expected a monthly budget field in the usage report'
    }
    $budget = $response.result.budget
    if (!$Enabled) {
        if ($null -ne $budget) { throw 'Expected a null budget when reminders are off' }
        return
    }
    if ($budget.target_usd -isnot [string] -or $budget.target_usd -cne '0.020000000' -or
        $budget.reached -isnot [bool] -or
        ((Test-BudgetMonth) -and $budget.reached -ne $Reached.IsPresent)) {
        throw 'Offline monthly budget disagrees with the fixture charges'
    }
}

function Assert-DeviceUsage([int]$Replies) {
    Click 'Usage on this device'
    $prefix = "OpenRouter $([char]0xb7) $Replies replies"
    $null = Wait-Until "one charge per completed reply across $Replies replies" {
        foreach ($label in Get-NativeTextLabels) {
            if (!$label.Contains($prefix) -or !$label.Contains('$0.022345')) { continue }
            if ($Replies -eq 2) { return $label.Contains('100 tokens (80 input, 20 output)') }
            return !$label.Contains(' input, ')
        }
    }
}

function Wait-UsagePeriod([string]$Expected) {
    $null = Wait-Until "14 replies under $Expected with reset available only for the full ledger" {
        try {
            $combo = Find-Element 'Usage period' ([System.Windows.Automation.ControlType]::ComboBox)
            if (!$combo -or !$combo.Current.IsEnabled) { return }
            $selected = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            if ($selected.Count -ne 1 -or $selected[0].Current.Name -cne $Expected) { return }
            $reset = Find-Element ('Reset usage' + [char]0x2026) $button
            if ([bool]$reset -ne ($Expected -ceq 'Since reset')) { return }
            $labels = Get-NativeTextLabels
            $totals = '*14 replies*130 known tokens*11 without a token total*Charged $0.022345*11 unpriced'
            ($labels -like ('All providers' + $totals)) -and
                ($labels -like ('OpenRouter' + $totals + '*Average $0.007448333 across 3 priced replies'))
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Assert-CustomUsagePeriod {
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $before = [DateTime]::Today
    Select-NativeComboItem 'Usage period' 'Custom dates' -Close
    Wait-UsagePeriod 'Custom dates'
    $from = Read-AnalysisField 'Usage from'
    $through = [DateTime]::ParseExact((Read-AnalysisField 'Usage through'), 'yyyy-MM-dd', $culture)
    $today = [DateTime]::Today
    if ($through -lt $before -or $through -gt $today -or
        $from -cne $through.AddDays(-6).ToString('yyyy-MM-dd', $culture)) {
        throw 'Custom usage dates should start with the last seven local dates'
    }

    Set-Field 'Usage through' '2025-02-29'
    $null = Wait-Until 'invalid dates hide stale totals and reset' {
        $labels = Get-NativeTextLabels
        ($labels -contains 'Enter both dates as YYYY-MM-DD.') -and
            !($labels -like 'All providers *') -and !(Find-Element ('Reset usage' + [char]0x2026) $button)
    }
    $date = $today.ToString('yyyy-MM-dd', $culture)
    Set-Field 'Usage from' $date
    Set-Field 'Usage through' $date
    $null = Wait-Until 'valid single day restores totals without the multi-day chart' {
        $labels = Get-NativeTextLabels
        ($labels -like 'All providers *') -and !($labels -contains 'Enter both dates as YYYY-MM-DD.') -and
            !(Find-Element 'Daily usage') -and !(Find-Element ('Reset usage' + [char]0x2026) $button)
    }
    if ($today -eq $budgetStart) {
        Wait-UsagePeriod 'Custom dates'
    } else {
        # Midnight can split the fixture charges. Compare just the selected date.
        $json = (& $Cli analysis-usage --from $date --through $date) -join [Environment]::NewLine
        if ($LASTEXITCODE -ne 0) { throw 'Offline single-day usage failed' }
        $totals = ($json | ConvertFrom-Json).result.totals
        $pattern = "All providers $([char]0xb7) $($totals.replies) repl*"
        if ($totals.priced_replies -gt 0) {
            $pattern += 'Charged $' + ([decimal]$totals.charged_usd).ToString('0.00#######', $culture) + '*'
        }
        $null = Wait-Until 'custom date matches the local portion since midnight' {
            (Get-NativeTextLabels) -like $pattern
        }
    }
}

function Assert-UsageRow($Row, [int]$Replies, [int]$Tokens, [int]$CostNanos, [int]$Unpriced = 0) {
    $charged = if ($Replies -gt $Unpriced) { '0.022345000' }
    # Only the first two replies in this fixture include both token counts.
    $splitReplies = [Math]::Min($Replies, 2)
    if ($Row.replies -ne $Replies -or $Row.priced_replies -ne ($Replies - $Unpriced) -or
        $Row.split_replies -ne $splitReplies -or
        $Row.total_tokens -ne $Tokens -or $Row.cost_usd_nanos -ne $CostNanos -or
        $Row.charged_usd -cne $charged -or $null -ne $Row.estimated_usd -or
        $Row.estimated_replies -ne 0 -or $Row.estimated_usd_nanos -ne 0 -or $Row.unpriced_replies -ne $Unpriced) {
        throw 'CLI usage totals disagree with the device usage panel'
    }
}

function Assert-CliUsage([int]$Replies, [int]$Tokens, [int]$CostNanos, [int]$Unpriced = 0, [switch]$LastSevenDays) {
    if ($env:LOCALAPPDATA -ne (Join-Path $State 'LocalAppData') -or
        $env:W11TERM_DATA_DIR -ne (Join-Path $State 'LocalAppData\w11term') -or
        ($Replies -gt 0 -and ![IO.File]::Exists((Join-Path $env:W11TERM_DATA_DIR 'analysis-usage.dpapi')))) {
        throw 'Expected a private fixture ledger before checking offline usage'
    }
    # This command reads the same device ledger directly, without a GUI PID.
    $options = @()
    if ($LastSevenDays) { $options = @('--period', 'last-7-days', '--daily', '--compare') }
    $before = [DateTime]::Today
    $json = (& $Cli analysis-usage @options) -join [Environment]::NewLine
    $after = [DateTime]::Today
    if ($LASTEXITCODE -ne 0) { throw 'Offline analysis-usage failed' }
    $response = $json | ConvertFrom-Json
    $report = $response.result
    if ($response.ok -ne $true -or $report.version -ne 1 -or $report.providers.Count -ne 4 -or
        @($report.providers.provider | Sort-Object -Unique).Count -ne 4 -or
        $report.providers.provider -cnotcontains 'OpenRouter') {
        throw 'Expected a versioned usage report with four distinct providers'
    }
    if ($LastSevenDays) {
        # The command can straddle local midnight or a month boundary.
        $culture = [Globalization.CultureInfo]::InvariantCulture
        $through = [DateTime]::ParseExact($report.through, 'yyyy-MM-dd', $culture)
        if ($report.period -cne 'last-7-days' -or $report.undated_replies -ne 0 -or
            $through -lt $before -or $through -gt $after -or
            $report.from -cne $through.AddDays(-6).ToString('yyyy-MM-dd', $culture)) {
            throw 'Expected seven inclusive local calendar dates and no undated replies'
        }
        $prior = $report.previous
        if ($prior.from -cne $through.AddDays(-13).ToString('yyyy-MM-dd', $culture) -or
            $prior.through -cne $through.AddDays(-7).ToString('yyyy-MM-dd', $culture) -or
            $prior.daily.Count -ne 7 -or $prior.totals.replies -ne 0 -or $null -ne $prior.totals.charged_usd) {
            throw 'Expected an adjacent week with no replies or reported charges'
        }
        $days = $report.daily
        if ($days.Count -ne 7 -or ($days | Measure-Object replies -Sum).Sum -ne $Replies -or
            ($days | Measure-Object total_tokens -Sum).Sum -ne $Tokens -or
            ($days | Measure-Object cost_usd_nanos -Sum).Sum -ne $CostNanos -or
            ($days | Measure-Object unpriced_replies -Sum).Sum -ne $Unpriced) {
            throw 'The seven daily rows do not add up to the period totals'
        }
        for ($i = 0; $i -lt 7; $i++) {
            if ($days[$i].date -cne $through.AddDays($i - 6).ToString('yyyy-MM-dd', $culture)) {
                throw 'The usage dates are missing or out of order'
            }
            $day = $days[$i]
            $byProvider = @($day.providers)
            if (($byProvider.provider -join ',') -cne 'OpenRouter,OpenAI,Compatible,WebUI' -or
                $byProvider[0].replies -ne $day.replies -or
                $byProvider[0].total_tokens -ne $day.total_tokens -or
                $byProvider[0].charged_usd -cne $day.charged_usd -or
                $byProvider[0].unpriced_replies -ne $day.unpriced_replies -or
                ($byProvider[1..3] | Measure-Object replies -Sum).Sum -ne 0) {
                throw 'The daily provider rows disagree with this OpenRouter-only fixture'
            }
        }
        if ($Replies -gt 0) {
            $charge = [decimal]($days | Measure-Object cost_usd_nanos -Maximum).Maximum / 1000000000
            $dollars = '$' + $charge.ToString('0.00#######', $culture)
            $maxTokens = ($days | Measure-Object total_tokens -Maximum).Maximum
            $maxReplies = ($days | Measure-Object replies -Maximum).Maximum
            $null = Wait-Until 'matching daily peaks for reported charges, tokens and replies' {
                $labels = Get-NativeTextLabels
                ($labels -like "OpenRouter charges*Daily peak $dollars") -and
                    ($labels -like "Tokens*Daily peak $maxTokens") -and
                    ($labels -like "Replies*Daily peak $maxReplies") -and
                    !($labels -like 'OpenAI estimates*Daily peak*')
            }
            $null = Wait-Until 'only OpenRouter appears in the provider table for the active day' {
                $labels = Get-NativeTextLabels
                ($labels -contains 'Provider') -and ($labels -contains 'OpenRouter') -and
                    !($labels -contains 'OpenAI compatible')
            }
            # The oldest day is always empty in this short-lived fixture.
            Select-NativeComboItem 'Usage date' $days[0].date -Close
            $null = Wait-Until 'empty dates remove the previous daily provider rows' {
                (Find-Element 'No replies recorded') -and !((Get-NativeTextLabels) -contains 'Provider')
            }
        }
    }
    $output = $response | ConvertTo-Json -Depth 6 -Compress
    foreach ($marker in @($providerKey, 'fixture/model', 'show the uptime', 'check 2', 'New answer', 'Complete text')) {
        if ($output.Contains($marker)) { throw 'Usage output included private analysis content' }
    }
    Assert-UsageRow $report.totals $Replies $Tokens $CostNanos $Unpriced
    foreach ($row in $report.providers) {
        if ($row.provider -ceq 'OpenRouter') {
            Assert-UsageRow $row $Replies $Tokens $CostNanos $Unpriced
        } else {
            Assert-UsageRow $row 0 0 0
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Assert-CliBudget
    Click 'Usage on this device'
    Click 'Set monthly reminder'
    Set-Field 'Monthly budget in USD' '0.02'
    Click 'Save reminder'
    Wait-BudgetStatus
    Assert-CliBudget -Enabled
    Click 'Hide usage'
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'OpenRouter request preview' 'show the uptime'
    Click 'Review OpenRouter request'
    Wait-IdleTimeout '90 seconds'
    Select-NativeComboItem 'Idle timeout for this request' ("Idle timeout " + [char]0xb7 + ' 3 minutes') -Close
    Wait-IdleTimeout '3 minutes'
    Click 'Send reviewed request'
    $null = Wait-Until 'partial reply appears before the server sends the ending' { Find-Element 'Discard this' }
    if ((Find-Element 'Copy response' $button) -or (Find-Element 'private thoughts')) {
        throw 'Preview exposed private reasoning or a completed response action'
    }
    Test-StreamViewport
    Click 'Stop and discard'
    $null = Wait-Until 'cancel drops the preview' {
        (Find-Element 'Stopped waiting for OpenRouter.') -and !(Find-Element 'Discard this')
    }
    [IO.File]::WriteAllText((Join-Path $State 'cancelled'), '')
    function Get-RenderedLabels {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { ([string]$_.Current.Name).TrimEnd() }
    }
    Click 'Review OpenRouter request'
    Wait-IdleTimeout '90 seconds'
    Click 'Send reviewed request'
    $null = Wait-Until 'a reply to stop and keep' {
        $preview = Get-StreamControl 'openrouter-preview'
        $preview -and $preview.Current.Name -like '*Early result*'
    }
    Click 'Pause scrolling'
    $null = Wait-Until 'paused before the last chunk' { Find-Element 'Resume scrolling' $button }
    [IO.File]::WriteAllText((Join-Path $State 'paused-for-stop'), '')
    $null = Wait-Until 'pending update before stopping' {
        $read = Find-Element 'Read new text' $button
        $read -and $read.Current.IsEnabled
    }
    Click 'Stop and keep'
    $null = Wait-Until 'stopping formats the complete prefix without exposing command actions' {
        ((Get-RenderedLabels) -contains 'Early result') -and (Find-Element 'Copy partial reply' $button) -and
            !(Find-Element 'Stop and keep' $button) -and !(Find-Element 'Copy code block 1' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'kept'), '')
    Click 'Markdown source'
    $stopped = "## Early result`n`nFirst sample`n`n**Buffered result**`n`n" + '```bash' + "`nvmstat 1"
    $null = Wait-Until 'late final text cannot replace the locally stopped answer' {
        $preview = Get-StreamControl 'openrouter-preview'
        $preview -and $preview.Current.Name.Replace("`r", '') -ceq $stopped
    }
    Click 'Back to draft'
    $null = Wait-Until 'stopped answer stays separate from the original draft' {
        (Read-AnalysisField 'OpenRouter request preview') -ceq 'show the uptime' -and
            (Find-Element 'Reopen incomplete reply' $button) -and !(Find-Element 'Copy response' $button)
    }
    Click 'Review OpenRouter request'
    Wait-IdleTimeout '90 seconds'
    Click 'Send reviewed request'
    $null = Wait-Until 'partial answer before disconnect' { Find-Element 'Local fragment' }
    Click 'Find in streaming reply'
    Set-Field 'Find in analysis' 'Last partial line'
    $null = Wait-Until 'search starts before the last chunk' { Find-Element 'No matches in the paused reply' }
    Test-BackgroundReply 'interrupted' 'Receiving reply' 'Reply interrupted'
    $null = Wait-Until 'an interrupted answer keeps Find and catches the final delta' {
        (Find-Element 'Back to draft' $button) -and
            (Get-NativeTextLabels) -like 'Match 1 of 1 * Paused reply *' -and
            (Read-AnalysisField 'Find in analysis') -ceq 'Last partial line'
    }
    foreach ($name in 'Copy response','Stop waiting','Stop and keep','Stop and discard','Find in full reply','Show formatted reply','Send reviewed request') {
        if (Find-Element $name $button) { throw "Interrupted preview exposed $name" }
    }
    Click 'Close analysis search'
    $source = "Local fragment`n`n## Memory checks`n`n**Last partial line**`n`n" + '```bash' + "`nvmstat 1"
    function Test-PartialHeading { (Get-RenderedLabels) -contains 'Memory checks' }
    $null = Wait-Until 'interrupted answer opens as read-only Markdown' {
        (Test-PartialHeading) -and (Find-Element 'Markdown source' $button) -and
            (Find-Element 'Copy partial reply' $button) -and
            !(Find-Element 'Copy code block 1' $button) -and !(Find-Element 'Copy response' $button)
    }
    Click 'Copy partial reply'
    $null = Wait-Until 'partial copy is the entire safe Markdown prefix' {
        (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) -and
            [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE).Replace("`r", '') -ceq $source
    }
    Click 'Markdown source'
    $null = Wait-Until 'original Markdown remains selectable' {
        $preview = Get-StreamControl 'openrouter-preview'
        $preview -and $preview.Current.Name.Replace("`r", '') -ceq $source
    }
    Click 'Formatted'
    $null = Wait-Until 'switch back to formatted partial reply' { Test-PartialHeading }
    Test-ReplyFile 'Save partial reply' 'interrupted' $source -Partial
    Click 'Back to draft'
    $null = Wait-Until 'disconnect restores the unsent draft without a partial turn' {
        (Read-AnalysisField 'OpenRouter request preview') -ceq 'show the uptime' -and
            !(Get-StreamControl 'openrouter-preview') -and !(Find-Element 'Copy response' $button)
    }
    Set-Field 'OpenRouter request preview' 'edited after interruption'
    Click 'Reopen incomplete reply'
    $null = Wait-Until 'reopened partial reply has formatted headings' { Test-PartialHeading }
    Click 'Markdown source'
    $null = Wait-Until 'reopening preserved every received character' {
        $preview = Get-StreamControl 'openrouter-preview'
        $preview -and $preview.Current.Name.Replace("`r", '') -ceq $source
    }
    Click 'Back to draft'
    $null = Wait-Until 'returning again keeps the edits and offers local discard' {
        (Read-AnalysisField 'OpenRouter request preview') -ceq 'edited after interruption' -and
            (Find-Element 'Discard incomplete reply' $button)
    }
    $keepDraft = 'Keep draft and reply in Recent analyses'
    (Wait-CheckBox $keepDraft ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox $keepDraft ([System.Windows.Automation.ToggleState]::On)
    $lab = Find-Element 'Terminal lab' ([System.Windows.Automation.ControlType]::TabItem)
    $lab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Run-Palette 'Draft a Bash command with OpenRouter'
    Set-Field 'OpenRouter request preview' 'other draft'
    Click 'Recent analyses'
    $retained = Wait-Until 'an interrupted draft with no private text in the list' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
            Where-Object { $_.Current.Name -like '*Draft*Interrupted reply*' -and $_.Current.Name -notmatch 'edited after interruption|Memory checks' } |
            Select-Object -First 1
    }
    $key = $retained.Current.Name.Split(' ')[0]
    Click "Preview interrupted reply $key"
    $null = Wait-Until 'read-only partial Markdown without draft edits or completed reply controls' {
        (Test-PartialHeading) -and (Find-Element 'Open draft' $button) -and
            !(Find-Element 'Copy code block 1' $button) -and
            !(Find-Element 'Quote matching lines' $button) -and
            !((Get-RenderedLabels) -like '*edited after interruption*')
    }
    Click 'Back to recent analyses'
    Click 'Back to analysis'
    $null = Wait-Until 'preview leaves the other draft in place' {
        (Read-AnalysisField 'OpenRouter request preview') -ceq 'other draft' -and
            !(Find-Element 'Reopen incomplete reply' $button)
    }
    Click 'Recent analyses'
    Click "Preview interrupted reply $key"
    Click 'Open draft'
    $null = Wait-CheckBox $keepDraft ([System.Windows.Automation.ToggleState]::On)
    Click 'Reopen incomplete reply'
    $null = Wait-Until 'the restored reader keeps the source view and exact interrupted reply' {
        $preview = Get-StreamControl 'openrouter-preview'
        $preview -and $preview.Current.Name.Replace("`r", '') -ceq $source
    }
    Click 'Back to draft'
    $null = Wait-Until 'the unsent edits are still separate from the partial answer' {
        (Read-AnalysisField 'OpenRouter request preview') -ceq 'edited after interruption' -and
            !(Find-Element 'Copy response' $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    Set-Field 'OpenRouter request preview' 'show the uptime'
    Click 'Review OpenRouter request'
    Click 'Send reviewed request'
    $prefix = "## New answer`n`n" + ("An early observation.`n`n" * 60) + "`n## Next steps"
    $null = Wait-Until 'only the retried request is visible and scrollable' {
        $preview = Get-StreamControl 'openrouter-preview'
        if (!$preview -or $preview.Current.Name.Replace("`r", '') -cne $prefix) { return }
        $viewer = Get-StreamControl 'openrouter-stream-viewport'
        $pattern = $viewer.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        if ($pattern.Current.VerticallyScrollable) { $pattern }
    }
    Click 'Pause and format preview'
    $null = Wait-Until 'formatting freezes a read-only prefix while the request is active' {
        (Find-Element 'Resume scrolling' $button) -and (Find-Element 'Stop and keep' $button) -and
            (Find-Element 'Show preview source' $button) -and
            ((Get-RenderedLabels) -contains 'New answer') -and !(Find-Element 'Copy response' $button)
    }
    Click 'Show preview source'
    $null = Wait-Until 'switching back keeps the exact paused Markdown' {
        (Find-Element 'Resume scrolling' $button) -and
            (Get-StreamControl 'openrouter-preview').Current.Name.Replace("`r", '') -ceq $prefix
    }
    # The source text can be visible to UI Automation before the viewport has
    # measured it. Position the current viewer, then verify on a later poll.
    # Once Find opens, never reposition it to make the retention checks pass.
    $reading = Wait-Until 'reading in the middle of the reply' {
        $viewer = Get-StreamControl 'openrouter-stream-viewport'
        if (!$viewer) { return }
        $pattern = $viewer.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
        if (!$pattern.Current.VerticallyScrollable) { return }
        $at = $pattern.Current.VerticalScrollPercent
        if ($at -lt 32 -or $at -gt 38) {
            $pattern.SetScrollPercent(-1, 35)
            return
        }
        [pscustomobject]@{ Scroll = $pattern; Position = $at }
    }
    $scroll = $reading.Scroll
    $position = $reading.Position
    Click 'Find in streaming reply'
    Set-Field 'Find in analysis' '##'
    $null = Wait-Until 'search the pending reply before the final event' {
        (Find-Element 'Next analysis match' $button).Current.IsEnabled
    }
    [IO.File]::WriteAllText((Join-Path $State 'received'), '')
    $null = Wait-Until 'the completed reply waits for the reader' {
        (Find-Element 'Find in full reply' $button -Visible) -and !(Find-Element 'Stop and keep' $button)
    }
    if ((Read-AnalysisField 'Find in analysis') -cne '##') { throw 'Completion closed streaming Find' }
    Click 'Close analysis search'
    $null = Wait-Until 'close Find at the same paused position' {
        !(Find-Element 'Find in analysis' $edit) -and
            [Math]::Abs($scroll.Current.VerticalScrollPercent - $position) -le 1
    }
    if ([Math]::Abs($scroll.Current.VerticalScrollPercent - $position) -gt 1 -or
        (Get-StreamControl 'openrouter-preview').Current.Name.Replace("`r", '') -cne $prefix -or
        (Find-Element 'Copy response' $button)) {
        throw 'Finishing the reply changed the paused text, position or controls'
    }
    $null = Wait-Until 'without a search the normal formatted reply button returns' {
        Find-Element 'Show formatted reply' $button -Visible
    }
    Click 'Format paused preview'
    $null = Wait-Until 'formatting a paused reply does not reveal buffered text' {
        $labels = Get-RenderedLabels
        ($labels -contains 'Next steps') -and !($labels -like '*Complete text*') -and
            (Find-Element 'Read new text' $button).Current.IsEnabled
    }
    # Offset in viewport heights stays constant when the document grows.
    $before = $scroll.Current.VerticalScrollPercent * (100 / $scroll.Current.VerticalViewSize - 1)
    Click 'Read new text'
    $null = Wait-Until 'the last chunk can be read in place after completion' {
        $after = $scroll.Current.VerticalScrollPercent * (100 / $scroll.Current.VerticalViewSize - 1)
        ((Get-RenderedLabels) -contains 'Complete text') -and
            [Math]::Abs($before - $after) -le 2 -and
            !(Find-Element 'Read new text' $button).Current.IsEnabled -and
            (Find-Element 'Show formatted reply' $button)
    }
    Click 'Show preview source'
    $null = Wait-Until 'source includes the last chunk after formatting' {
        (Get-StreamControl 'openrouter-preview').Current.Name -like '*Complete text'
    }
    Click 'Find in streaming reply'
    Set-Field 'Find in analysis' '##'
    $null = Wait-Until 'both headings are in the paused answer' {
        (Find-Element 'Next analysis match' $button).Current.IsEnabled
    }
    Click 'Previous analysis match'
    $null = Wait-Until 'first streaming heading selected' {
        (Get-NativeTextLabels) -like 'Match 1 of 2 * Paused reply * Line 1'
    }
    Click 'Find in full reply'
    Wait-ReaderHeading 'New answer'
    $null = Wait-Until 'the original occurrence is selected in formatted Markdown' {
        (Read-AnalysisField 'Find in analysis') -ceq '##' -and
            (Get-NativeTextLabels) -like 'Match 1 of 2 * Reply 1 * Line 1' -and
            (Find-Element 'Find in analysis' $edit).Current.HasKeyboardFocus
    }
    Set-Field 'Find in analysis' 'Complete text'
    $null = Wait-Until 'the remainder of this answer is now searchable' {
        (Get-NativeTextLabels) -like 'Match 1 of 1 * Reply 1 *'
    }
    Click 'Close analysis search'
    $null = Wait-Until 'preview becomes Markdown with final usage' {
        $separator = [char]0xb7
        if (!(Find-Element "Tokens 60 input $separator 18 output $separator 78 total") -or !(Find-Element 'Copy response' $button)) { return $false }
        if (!(Find-Element 'Charged $0.012345')) { return $false }
        # The native Markdown renderer includes paragraph breaks in accessible names.
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $names = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { ([string]$_.Current.Name).TrimEnd() }
        $names -contains 'New answer' -and $names -contains 'Complete text' -and
            $names -notcontains 'Stop and keep' -and $names -notcontains 'Discard this'
    }
    $sep = [char]0xb7
    $label = "Context with original input $sep 1 of 12 prior replies $sep"
    $bytes = [Text.Encoding]::UTF8.GetByteCount("show the uptime$prefix`n`nComplete text")
    $null = Wait-Until 'discarded preview is excluded from context' {
        Find-Element "$label $bytes bytes of 1024 KiB"
    }
    Test-ReplyFile 'Save reply 1' 'complete' "$prefix`n`nComplete text"
    if (Find-Element 'Reopen incomplete reply' $button) { throw 'A finished retry left the old preview in the draft' }
    Test-ReplyJumps
    Set-Field 'Ask a follow-up' ('why ' + [char]0x96ea + '?')
    $null = Wait-Until 'context tracks UTF-8 draft bytes before review' {
        (Find-Element "$label $($bytes + 8) bytes of 1024 KiB") -and
            (Find-Element 'Review follow-up' $button).Current.IsEnabled
    }
    foreach ($index in 2..13) {
        Set-Field 'Ask a follow-up' "check $index"
        Click 'Review follow-up'
        # The cancelled stream and repeated usage frames must not trip the reminder.
        if ($index -eq 2) { Wait-BudgetStatus }
        if ($index -eq 3) { Wait-BudgetStatus -Reached }
        Click 'Send reviewed request'
        if ($index -eq 2) { Test-BackgroundReply 'background' 'Waiting for reply' 'Reply ready' }
        $null = Wait-Until "reply $index received" { Find-Element "answer $index" }
        if ($index -eq 2) {
            $null = Wait-Until 'conversation cost includes both completed replies' {
                (Get-NativeTextLabels) -like 'Current conversation*2 replies*100 tokens (80 input, 20 output)*Charged $0.022345'
            }
            Click 'Model settings'
            Assert-DeviceUsage 2
            Wait-BudgetStatus -Reached
            Assert-CliBudget -Enabled -Reached
            Assert-CliUsage -Replies 2 -Tokens 100 -CostNanos 22345000
            Select-NativeComboItem 'Usage period' 'Last 7 days' -Close
            $null = Wait-Until 'comparison for the first two replies' {
                Find-Element 'Compare with previous 7 days'
            }
            Set-NativeExpansion 'Compare with previous 7 days' $true
            $null = Wait-Until 'the complete period shows separate input and output' {
                $labels = Get-NativeTextLabels
                ($labels -contains 'Input tokens') -and ($labels -contains '80') -and
                    ($labels -contains 'Output tokens') -and ($labels -contains '20')
            }
            Set-NativeExpansion 'Compare with previous 7 days' $false
            Select-NativeComboItem 'Usage period' 'Since reset' -Close
            Click 'Hide model settings'
        } elseif ($index -eq 3) {
            $null = Wait-Until 'an explicitly free reply shows zero cost' { Find-Element 'Charged $0.00' }
            $null = Wait-Until 'a total-only reply hides the incomplete input and output breakdown' {
                (Get-NativeTextLabels) -like "Current conversation*3 replies*130 tokens $sep Charged*"
            }
        } elseif ($index -eq 4) {
            $null = Wait-Until 'a reply without usage explains why there is no price' {
                Find-Element ('Cost unavailable ' + [char]0xb7 + ' No usage data')
            }
        }
    }
    Set-Field 'Ask a follow-up' 'next check'
    Click 'Find in analysis'
    Select-NativeComboItem 'Search analysis in' 'Latest reply' -Close
    Set-Field 'Find in analysis' 'answer'
    $null = Wait-Until 'the latest reply excludes matching older answers' {
        (Get-NativeTextLabels) -like 'Match 1 of 1 * Reply 13 * Line 1'
    }
    Select-NativeComboItem 'Search analysis in' 'Replies' -Close
    Set-Field 'Find in analysis' 'answer 11'
    $null = Wait-Until 'the selected hit belongs to an earlier reply' {
        (Get-NativeTextLabels) -like 'Match 1 of 1 * Reply 11 * Line 1'
    }
    Click 'Show in reply'
    $null = Wait-Until 'Find closes and preserves the draft when opening an older match' {
        !(Find-Element 'Find in analysis' $edit) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'next check'
    }
    $null = Wait-Until 'the matched answer exists in expanded history' { Find-Element 'answer 11' }
    $null = Wait-Until 'scroll the matched answer into view in expanded history' { Find-Element 'answer 11' -Visible }
    Click 'Back to search results'
    $null = Wait-Until 'return to the same older answer in Find' {
        (Read-AnalysisField 'Find in analysis') -ceq 'answer 11' -and
            (Get-NativeTextLabels) -like 'Match 1 of 1 * Reply 11 * Line 1'
    }
    Click 'Close analysis search'
    Set-NativeExpansion 'Earlier replies' $false
    $jump = 'Jump in analysis'
    Invoke-NativeMenuAction $jump 'Top of analysis'
    $null = Wait-Until 'return to top before jumping to an earlier answer' {
        Find-Element 'Model settings' $button -Visible
    }
    Invoke-NativeMenuAction $jump "Reply 2 $sep check 2" -Submenu 'Earlier replies'
    $null = Wait-Until 'earlier replies open' { Find-Element 'answer 2' }
    $null = Wait-Until 'jump opens earlier replies and scrolls past the long first answer' {
        Find-Element 'answer 2' -Visible
    }
    Invoke-NativeMenuAction $jump "Reply 11 $sep check 11" -Submenu 'Earlier replies'
    $null = Wait-Until 'jump works again inside expanded earlier replies' {
        Find-Element 'answer 11' -Visible
    }
    Test-ReplyFile 'Save reply 11' 'earlier' 'answer 11'
    Set-NativeExpansion 'Earlier replies' $false
    Invoke-NativeMenuAction $jump 'Top of analysis'
    $null = Wait-Until 'top visible after closing history' { Find-Element 'Model settings' $button -Visible }
    Invoke-NativeMenuAction $jump "Reply 11 $sep check 11" -Submenu 'Earlier replies'
    $null = Wait-Until 'reopening a long history reveals the new target' {
        Find-Element 'answer 11' -Visible
    }
    Invoke-NativeMenuAction $jump 'Ask a follow-up'
    $null = Wait-Until 'returning to the question keeps the unsent draft' {
        (Find-Element 'Ask a follow-up' $edit -Visible).Current.HasKeyboardFocus -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'next check'
    }
    $null = Wait-Until 'full context explains why review is unavailable' {
        (Find-Element 'Too many replies. Choose fewer replies to continue.') -and
            !(Find-Element 'Review follow-up' $button).Current.IsEnabled
    }
    Click ('Choose replies' + [char]0x2026)
    $null = Wait-CheckBox 'Keep reply 1' Off
    $null = Wait-CheckBox 'Keep reply 2' On
    $null = Wait-CheckBox 'Keep reply 13' On
    Click 'Keep selected replies'
    $null = Wait-Until 'the shorter path excludes the first charge without rewriting local usage' {
        (Get-NativeTextLabels) -like 'Current conversation*12 replies*Charged $0.01 *10 unpriced'
    }
    $null = Wait-Until 'the draft survived fitting the recent replies' {
        (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'next check' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'the shorter history awaits approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'latest-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'the recent history was explicitly sent' { Find-Element 'answer 14' }
    Click ('Save analysis' + [char]0x2026)
    Set-Field 'Analysis name' 'Shortened history'
    Click 'Save protected copy'
    $null = Wait-Until 'analysis saved locally' { Find-Element 'Analysis saved for this Windows user' }
    Click 'Saved analyses'
    $null = Wait-Until 'the saved copy shows the cost of the shortened conversation' {
        $item = Find-Element 'Open saved analysis Shortened history' $button
        if (!$item) { return $false }
        $names = $item.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name }
        $names -like '*13 replies*Charged $0.01 *11 unpriced'
    }
    Click 'Back to analysis'
    Click 'Edit evidence and start over'
    Click 'Recent analyses'
    $null = Wait-Until 'the shortened conversation keeps only its own charges in Recent analyses' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
            Where-Object { $_.Current.Name -like '*Charged $0.01 *11 unpriced*13 replies' } | Select-Object -First 1
    }
} finally { Close-FixtureApp $app }

# Dropping the first reply from the context must leave its charge on disk.
Assert-CliUsage -Replies 14 -Tokens 130 -CostNanos 22345000 -Unpriced 11
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'reopen.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Assert-DeviceUsage 14
    Wait-BudgetStatus -Reached
    Click 'Edit monthly reminder'
    Click 'Turn off reminder'
    $null = Wait-Until 'monthly reminder cleared' {
        (Find-Element 'Set monthly reminder' $button) -and !((Get-NativeTextLabels) -like 'Monthly budget *$0.02*')
    }
    Assert-CliBudget
    Wait-UsagePeriod 'Since reset'
    Select-NativeComboItem 'Usage period' 'Last 7 days' -Close
    Wait-UsagePeriod 'Last 7 days'
    Set-NativeExpansion 'Compare with previous 7 days' $true
    $null = Wait-Until 'the comparison shows the reply change and marks incomplete charges' {
        $labels = Get-NativeTextLabels
        ($labels -like 'Previous *Selected *') -and ($labels -contains '+14') -and
            ($labels -contains '$0.022345 (partial)') -and ($labels -contains '130 (partial)') -and
            !($labels -contains 'Input tokens') -and !($labels -contains 'Output tokens')
    }
    Set-NativeExpansion 'Compare with previous 7 days' $false
    Set-NativeExpansion 'Daily usage' $true
    $null = Wait-Until 'latest recorded date is selected' { (Get-NativeTextLabels) -like 'Day *repl*' }
    Click 'Refresh usage'
    Wait-UsagePeriod 'Last 7 days'
    Assert-CliUsage -Replies 14 -Tokens 130 -CostNanos 22345000 -Unpriced 11 -LastSevenDays
    Set-NativeExpansion 'Daily usage' $false
    Assert-CustomUsagePeriod
    Select-NativeComboItem 'Usage period' 'Since reset' -Close
    Wait-UsagePeriod 'Since reset'
    Click ('Reset usage' + [char]0x2026)
    Click 'Clear all totals'
    $null = Wait-Until 'the device usage panel shows no replies after reset' {
        Find-Element "All providers $([char]0xb7) 0 replies"
    }
    Assert-CliUsage -Replies 0 -Tokens 0 -CostNanos 0
    Assert-CliUsage -Replies 0 -Tokens 0 -CostNanos 0 -LastSevenDays
} finally { Close-FixtureApp $app }
