[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'group-result-clipboard.txt'
$env:W11TERM_EXPORT_SMOKE_DIR = Join-Path $State 'exports'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_EXPORT_SMOKE_DIR)
$null = [IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR)
$profiles = Join-Path $State 'profiles.json'
$profileData = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).profiles
$dot = ' ' + [char]0xb7 + ' '
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$ellipsis = [char]0x2026
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7"}}')

function Pane-Status([uint64]$Pane, [string]$Status) {
    $null = Wait-Until "pane $Pane status '$Status'" { Find-Element "Pane $Pane$dot$Status" }
}
function Target-Name([string]$Name, [uint64]$Pane) {
    $port = $profileData.$Name.port
    "$Name${dot}test@127.0.0.1:${port}${dot}Pane $Pane"
}
function Command-Editor([string]$Name = 'Group command') {
    Wait-Until "command editor '$Name'" {
        $element = Find-Element $Name $edit
        $provider = $null
        if ($element -and $element.TryGetCurrentPattern(
                [System.Windows.Automation.ValuePattern]::Pattern, [ref]$provider)) { $provider }
    }
}
function Set-DispatchDraft([string]$Text, [string]$ButtonName) {
    # Observe the invalid draft first so an enabled control belongs to the new
    # command after the queued UI Automation text edit reaches the app.
    (Command-Editor).SetValue('')
    $null = Wait-Until "disabled $ButtonName for an empty draft" {
        $entry = Find-Element $ButtonName $button
        $entry -and !$entry.Current.IsEnabled
    }
    (Command-Editor).SetValue($Text)
    Wait-Until "enabled $ButtonName" {
        $entry = Find-Element $ButtonName $button
        if ($entry -and $entry.Current.IsEnabled) { $entry }
    }
}
function Submit([string]$Text, [string]$ButtonName) {
    Invoke-Button (Set-DispatchDraft $Text $ButtonName)
    $null = Wait-Until "submission for '$Text'" { Find-Element "Submitted$dot$Text" }
}
function Outcome([string]$Target, [string]$Status) {
    $null = Wait-Until "$Target $Status" { Find-Element "$Target$dot$Status" }
}
function Click([string]$Name) {
    $invoke = Wait-Until "enabled '$Name'" {
        $entry = Find-Element $Name $button
        $provider = $null
        if ($entry -and $entry.Current.IsEnabled -and $entry.TryGetCurrentPattern(
                [System.Windows.Automation.InvokePattern]::Pattern, [ref]$provider)) { $provider }
    }
    $invoke.Invoke()
}
function Test-GroupDifferenceReview([bool]$Ignore, [switch]$Runs) {
    if ($Runs) {
        $kind, $left, $right, $clock = 'run', 'Earlier', 'Current', '11:01:00'
        $headings = $westName, "Run 1${dot}first${dot}Exit 0", "Run 2${dot}second${dot}Exit 17"
    } else {
        $kind, $left, $right, $clock = 'group', 'Reference', 'Selected', '10:02:00'
        $headings = "Submitted${dot}second", "Reference$dot$eastName${dot}Exit 0", "Selected$dot$westName${dot}Exit 17"
    }
    $review = "Review SSH $kind differences"
    Click $review
    $preview = 'OpenRouter request preview'
    $text = Wait-Until 'editable review of this pair of SSH outputs' {
        if ((Find-Element "Review SSH $kind output differences") -and (Find-Element $preview $edit).Current.IsEnabled) {
            (Command-Editor $preview).Current.Value
        }
    }
    if (!$text.Contains("$left${dot}Exit 0") -or !$text.Contains("$right${dot}Exit 17") -or
        $text -match '\b(East|West|North|first|second)\b|test@|127\.0\.0\.1|12:02:00Z' -or
        (Find-Element 'Send reviewed request' $button)) {
        throw 'Review lost the exit codes, exposed host or command details, or skipped approval'
    }
    if ($Ignore) {
        if (!$text.Contains('Leading timestamps ignored for comparison.') -or
            !$text.Contains('No output changes.') -or $text -match '2026-11-01|ready') {
            throw 'An exit-only review included hidden clock differences or unchanged output'
        }
    } else {
        if (!$text.Contains('Timestamps included in comparison.') -or
            !$text.Contains("$left line 1${dot}[2026-11-01T${clock}Z] ready") -or
            !$text.Contains("$right line 1${dot}[2026-11-01T11:02:00Z] ready")) {
            throw 'Review used the overview setting instead of the exact differences on screen'
        }
    }
    if (!$Ignore -and !$Runs) {
        $limit = 'Input limit for this analysis'
        $null = Select-NativeComboItem $limit '16 KiB' -Close
        $null = Wait-Until 'switching input limits preserves both short lines and the selected mode' {
            try {
                $combo = Find-Element $limit ([System.Windows.Automation.ControlType]::ComboBox)
                if (!$combo) { return }
                $selected = @($combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
                $selected.Count -eq 1 -and $selected[0].Current.Name -ceq '16 KiB' -and
                    (Command-Editor $preview).Current.Value -ceq $text
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
    }
    Click "Back to SSH $kind differences"
    $row = if ($Ignore) { $exitOnly } else { "Added line 1${dot}[2026-11-01T11:02:00Z] ready" }
    $null = Wait-Until "Back restores the same SSH $kind comparison and selected hosts" {
        foreach ($heading in $headings) {
            if (!(Find-Element $heading)) { return }
        }
        (Find-Element $row) -and (Find-Element $review $button)
    }
    $mode = if ($Ignore) { 'On' } else { 'Off' }
    $null = Wait-CheckBox 'Ignore timestamps' $mode
}
function Open-RunComparison {
    Invoke-RunAction "Compare runs$ellipsis"
    $null = Select-NativeComboItem 'Earlier group run' "Run 1${dot}first" -Close
    Click 'Compare runs'
    $null = Wait-Until 'exact run comparison' {
        (Find-Element "$eastName${dot}Output changed") -and
            (Find-Element "$westName${dot}Output and exit code changed")
    }
}
function Wait-CommandDraft([string]$Text) {
    $null = Wait-Until "focused group draft '$Text'" {
        $field = Find-Element 'Group command' $edit
        $provider = $null
        $field -and $field.Current.HasKeyboardFocus -and $field.TryGetCurrentPattern(
            [System.Windows.Automation.ValuePattern]::Pattern, [ref]$provider
        ) -and $provider.Current.Value -ceq $Text
    }
}
function Test-HostDraft([string]$Action, [System.Windows.Automation.ToggleState]$ExpectedEast,
        [System.Windows.Automation.ToggleState]$ExpectedWest, [System.Windows.Automation.ToggleState]$ExpectedNorth) {
    Click $Action
    Wait-CommandDraft 'second'
    $null = Wait-CheckBox $eastName $ExpectedEast
    $null = Wait-CheckBox $westName $ExpectedWest
    $null = Wait-CheckBox $northName $ExpectedNorth
    $null = Wait-Until 'the original submission is still selected' { Find-Element "Submitted${dot}second" }
    Click 'Restore draft'
    Wait-CommandDraft $witness
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $westName Off
    $null = Wait-CheckBox $northName Off
}
function Save-Comparison([string]$Title, [string]$Name) {
    $dialog = Wait-Until $Title { Find-OwnedDialog $Title }
    Set-ExportFixtureName $dialog $Name
    $null = Wait-Until "publish $Name" { [FixtureDialog]::ClickButton($dialog, 1) }
    $path = Join-Path $env:W11TERM_EXPORT_SMOKE_DIR $Name
    $null = Wait-Until "saved $Name" { [IO.File]::Exists($path) }
    [IO.File]::ReadAllText($path)
}

$launchArgs = @('--profiles',('"' + $profiles + '"'),'--profile','East',
    '--tab','West','--tab','North','--cols','120','--rows','38')
# An unapproved model request in the smoke build would connect here.
$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$listener.Start()
try {
    $env:W11TERM_OPENROUTER_FIXTURE_PORT = "$($listener.LocalEndpoint.Port)"
    $app = Start-Process -FilePath $Gui -ArgumentList $launchArgs -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $sessions = (Control @('list')).sessions
    $east = ($sessions | Where-Object label -eq East).id
    $west = ($sessions | Where-Object label -eq West).id
    $north = ($sessions | Where-Object label -eq North).id
    $null = Control @('wait-for-text','--pane',"$east",'--timeout','15','East$')
    $null = Control @('wait-for-text','--pane',"$west",'--timeout','15','West$')
    $null = Control @('wait-for-text','--pane',"$north",'--timeout','15','North$')
    Run-Palette 'SSH host group'
    Pane-Status $east "Connected${dot}Ready"
    Pane-Status $west "Connected${dot}Ready"
    Pane-Status $north "Connected${dot}Ready"
    $eastName = Target-Name East $east
    $westName = Target-Name West $west
    $northName = Target-Name North $north
    Click 'Select shown'
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $westName On
    $null = Wait-CheckBox $northName On
    Submit 'first' 'Send to 3 hosts'
    Outcome $eastName 'Exit 0'
    Outcome $westName 'Exit 0'
    Outcome $northName 'Exit 0'

    $allDifferences = 'Prepare follow-up for all differences'
    $three = "3 distinct results${dot}3 hosts compared${dot}0 pending or unavailable"
    $two = "2 distinct results${dot}3 hosts compared${dot}0 pending or unavailable"
    $one = "1 distinct result${dot}3 hosts compared${dot}0 pending or unavailable"
    Invoke-RunAction "Compare results$ellipsis"
    $null = Wait-Until 'the three clocks differ' { Find-Element $three }
    Click "Use pane $west as comparison reference"
    $null = Wait-Until 'selected the second host' { Find-Element 'Selected reference group' }
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'one group retaining the original reference output' {
        (Find-Element $one) -and (Find-Element '[2026-11-01T11:01:00Z] ready') -and
            (Find-Element "Prepare follow-up for result group starting at pane $east${dot}Prepare follow-up (3 hosts)" $button) -and
            !(Find-Element $allDifferences $button)
    }
    Click 'Refresh comparison'
    $null = Wait-Until 'refreshed comparison retains the chosen host and mode' {
        (Find-Element 'Selected reference group') -and (Find-Element $one) -and
            (Find-Element '[2026-11-01T11:01:00Z] ready')
    }
    (Wait-CheckBox 'Ignore timestamps' On).Toggle()
    $null = Wait-Until 'restored the exact groups' {
        (Find-Element $three) -and (Find-Element "View differences for pane $east" $button)
    }
    Click 'Back to results'


    Submit 'second' 'Send to 3 hosts'
    Outcome $eastName 'Exit 0'
    Outcome $westName 'Exit 17'
    Outcome $northName 'Exit 0'

    Invoke-RunAction "Compare results$ellipsis"
    $null = Wait-Until 'second submission has three distinct results' { Find-Element $three }
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'same output but different exit codes remain separate' {
        (Find-Element $two) -and (Find-Element 'Same output as largest group') -and
            !(Find-Element $allDifferences $button)
    }
    Click "View differences for pane $west"
    $exitOnly = 'Output matches when timestamps are ignored. The exit codes differ.'
    $null = Wait-Until 'detail originally compares the messages' {
        (Find-Element $exitOnly) -and (Find-Element "Selected${dot}$westName${dot}Exit 17")
    }
    Test-GroupDifferenceReview $true
    Click "Save full differences$ellipsis"
    $text = Save-Comparison 'Save SSH group differences' "ssh-group-diff-2-$east-to-$west.txt"
    if (!$text.Contains($exitOnly) -or !$text.Contains('Exit 17') -or $text.Contains('2026-11-01')) {
        throw 'Cross-host export does not match the message comparison'
    }
    (Wait-CheckBox 'Ignore timestamps' On).Toggle()
    $null = Wait-Until 'original clock differences between hosts' {
        (Find-Element "Removed line 1${dot}[2026-11-01T10:02:00Z] ready") -and
            (Find-Element "Added line 1${dot}[2026-11-01T11:02:00Z] ready")
    }
    Test-GroupDifferenceReview $false
    Click 'Back to comparison'
    $null = Wait-CheckBox 'Ignore timestamps' On
    Click 'Back to results'

    Click "Compare earlier run for pane $east"
    $null = Select-NativeComboItem 'Earlier group run' "Run 1${dot}first" -Close
    Click 'Compare output'
    $null = Wait-Until 'the original clocks are visible' {
        (Find-Element "Removed line 1${dot}[2026-11-01T10:01:00Z] ready") -and
            (Find-Element "Added line 1${dot}[2026-11-01T10:02:00Z] ready")
    }
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'same message and exits' {
        Find-Element 'Output matches when timestamps are ignored. The exit codes match.'
    }
    Click 'Back to results'

    Open-RunComparison
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'only the changed exit remains under the default filter' {
        (Find-Element 'Showing 1 of 3 hosts') -and (Find-Element "$westName${dot}Exit code changed") -and
            !(Find-Element "View run differences for pane $east" $button)
    }
    Click 'Copy comparison'
    $null = Wait-Until 'copied summary includes all hosts and the selected mode' {
        if (!(Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE)) { return }
        $summary = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE)
        $summary.Contains('Leading timestamps ignored for comparison.') -and
            $summary.Contains("$eastName${dot}Unchanged") -and $summary.Contains("$northName${dot}Unchanged") -and
            $summary.Contains("$westName${dot}Exit code changed")
    }
    Click "Save comparison as JSON$ellipsis"
    $report = Save-Comparison 'Save SSH group run comparison as JSON' 'ssh-group-run-comparison-1-to-2.json' | ConvertFrom-Json
    if (!$report.ignore_timestamps -or $report.counts.changed -ne 1 -or $report.counts.unchanged -ne 2 -or
        ($report.hosts | Where-Object pane_id -EQ $north).change -ne 'unchanged' -or
        ($report.hosts | Where-Object pane_id -EQ $west).change -ne 'exit_code_changed' -or
        ($report.hosts | Where-Object pane_id -EQ $east).change -ne 'unchanged') {
        throw 'The JSON report disagrees with the comparison'
    }
    Click "View run differences for pane $west"
    $null = Wait-CheckBox 'Ignore timestamps' On
    $null = Wait-Until 'the host detail inherits the mode and retains the failure' {
        (Find-Element $exitOnly) -and (Find-Element "Run 2${dot}second${dot}Exit 17")
    }
    Test-GroupDifferenceReview $true -Runs
    Click "Save full run differences$ellipsis"
    $text = Save-Comparison 'Save SSH group differences' "ssh-group-run-diff-1-to-2-pane-$west.txt"
    if (!$text.Contains($exitOnly) -or !$text.Contains('Exit 17') -or $text.Contains('2026-11-01')) {
        throw 'The text report lost the exit or exported timestamp-only differences'
    }
    (Wait-CheckBox 'Ignore timestamps' On).Toggle()
    $null = Wait-Until 'return to the original West output' { Find-Element "Added line 1${dot}[2026-11-01T11:02:00Z] ready" }
    Test-GroupDifferenceReview $false -Runs
    Click 'Back to run overview'
    $null = Wait-CheckBox 'Ignore timestamps' On
    (Wait-CheckBox 'Ignore timestamps' On).Toggle()
    $null = Wait-Until 'restored exact run summary' { Find-Element 'Showing 3 of 3 hosts' }
    Click 'Back to results'

    # The unsent draft and East-only roster must survive each preparation.
    # The SSH harness also checks for exactly first and second on each wire.
    $followUp = 'Prepare follow-up for changed hosts'
    $witness = 'preserve this unsent draft'
    (Wait-CheckBox $westName On).Toggle()
    $null = Wait-CheckBox $westName Off
    (Wait-CheckBox $northName On).Toggle()
    $null = Wait-CheckBox $northName Off
    $null = Set-DispatchDraft $witness 'Send to 1 host'

    # With a three-way tie, East is first in submission order. Both other
    # groups must be selected, including North with the same exit as East.
    Invoke-RunAction "Compare results$ellipsis"
    $null = Wait-Until 'East is the automatic reference' {
        (Find-Element $three) -and (Find-Element "View differences for pane $west" $button) -and
            (Find-Element "View differences for pane $north" $button)
    }
    Test-HostDraft $allDifferences Off On On

    Invoke-RunAction "Compare results$ellipsis"
    Click "Use pane $west as comparison reference"
    $null = Wait-Until 'West is the reference for both differing hosts' {
        (Find-Element 'Selected reference group') -and (Find-Element "View differences for pane $east" $button) -and
            (Find-Element "View differences for pane $north" $button)
    }
    Test-HostDraft $allDifferences On Off On

    # One visible difference must not silently shrink the reviewed set.
    (Command-Editor 'Host filter').SetValue('West')
    $null = Wait-Until 'only West is in the live roster filter' {
        $check = [System.Windows.Automation.ControlType]::CheckBox
        (Find-Element $westName $check) -and !(Find-Element $northName $check)
    }
    Invoke-RunAction "Compare results$ellipsis"
    $null = Wait-Until 'a hidden differing host blocks the combined follow-up' {
        $action = Find-Element $allDifferences $button
        (Find-Element $three) -and $action -and !$action.Current.IsEnabled
    }
    Click 'Back to results'
    (Command-Editor 'Host filter').SetValue('')
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $westName Off
    $null = Wait-CheckBox $northName Off

    Open-RunComparison
    Test-HostDraft $followUp On On On

    Open-RunComparison
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'West is the only changed host' { Find-Element "$westName${dot}Exit code changed" }
    Select-NativeComboItem 'Filter compared hosts' 'Unchanged' -Close
    $null = Wait-Until 'an unchanged-only view cannot prepare a follow-up' {
        $action = Find-Element $followUp $button
        (Find-Element "$eastName${dot}Unchanged") -and (Find-Element 'Showing 2 of 3 hosts') -and
            (!$action -or !$action.Current.IsEnabled)
    }
    Select-NativeComboItem 'Filter compared hosts' 'All hosts' -Close
    $null = Wait-Until 'all hosts shown with only West changed' {
        (Find-Element "$eastName${dot}Unchanged") -and (Find-Element "$northName${dot}Unchanged") -and
            (Find-Element "$westName${dot}Exit code changed")
    }
    Test-HostDraft $followUp Off On Off

    $fromOutput = 'Prepare follow-up for matching hosts'
    Click "Live output$ellipsis"
    $null = Wait-Until 'all recipients have retained output' {
        (Find-Element "Focus output pane $east" $button) -and (Find-Element "Focus output pane $west" $button) -and
            (Find-Element "Focus output pane $north" $button)
    }
    Click 'Pause output'
    $null = Wait-Until 'the displayed feed is paused' { Find-Element 'Resume output' $button }
    (Wait-CheckBox 'Regular expression in live output' Off).Toggle()
    $null = Wait-CheckBox 'Regular expression in live output' On
    (Command-Editor 'Find in live output').SetValue('(')
    $null = Wait-Until 'an invalid search cannot prepare a follow-up' {
        $action = Find-Element $fromOutput $button
        (Find-Element "Live output search${dot}unclosed group") -and (!$action -or !$action.Current.IsEnabled)
    }
    (Command-Editor 'Find in live output').SetValue('T11:02:00Z\] ready$')
    $null = Wait-Until 'only the West timestamp matches' {
        (Find-Element "Focus output pane $west" $button) -and !(Find-Element "Focus output pane $east" $button) -and
            !(Find-Element "Focus output pane $north" $button)
    }
    Test-HostDraft $fromOutput Off On Off
    if ($listener.Pending()) { throw 'Reviewing SSH group differences contacted the model endpoint' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    try { if ($app) { Close-FixtureApp $app } } finally { $listener.Stop() }
}
