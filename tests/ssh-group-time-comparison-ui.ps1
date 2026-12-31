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
function Test-HostDraft([string]$Action, [System.Windows.Automation.ToggleState]$ExpectedEast) {
    Click $Action
    Wait-CommandDraft 'second'
    $null = Wait-CheckBox $eastName $ExpectedEast
    $null = Wait-CheckBox $westName On
    $null = Wait-Until 'the original submission is still selected' { Find-Element "Submitted${dot}second" }
    Click 'Restore draft'
    Wait-CommandDraft $witness
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $westName Off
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
    '--tab','West','--cols','120','--rows','38')
$app = Start-Process -FilePath $Gui -ArgumentList $launchArgs -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $sessions = (Control @('list')).sessions
    $east = ($sessions | Where-Object label -eq East).id
    $west = ($sessions | Where-Object label -eq West).id
    $null = Control @('wait-for-text','--pane',"$east",'--timeout','15','East$')
    $null = Control @('wait-for-text','--pane',"$west",'--timeout','15','West$')
    Run-Palette 'SSH host group'
    Pane-Status $east "Connected${dot}Ready"
    Pane-Status $west "Connected${dot}Ready"
    $eastName = Target-Name East $east
    $westName = Target-Name West $west
    Click 'Select shown'
    $null = Wait-CheckBox $eastName On
    $null = Wait-CheckBox $westName On
    Submit 'first' 'Send to 2 hosts'
    Outcome $eastName 'Exit 0'
    Outcome $westName 'Exit 0'

    $two = "2 distinct results${dot}2 hosts compared${dot}0 pending or unavailable"
    $one = "1 distinct result${dot}2 hosts compared${dot}0 pending or unavailable"
    Invoke-RunAction "Compare results$ellipsis"
    $null = Wait-Until 'the two clocks differ' { Find-Element $two }
    Click "Use pane $west as comparison reference"
    $null = Wait-Until 'selected the second host' { Find-Element 'Selected reference group' }
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'one group retaining the original reference output' {
        (Find-Element $one) -and (Find-Element '[2026-11-01T11:01:00Z] ready') -and
            (Find-Element "Prepare follow-up for result group starting at pane $east${dot}Prepare follow-up (2 hosts)" $button)
    }
    Click 'Refresh comparison'
    $null = Wait-Until 'refreshed comparison retains the chosen host and mode' {
        (Find-Element 'Selected reference group') -and (Find-Element $one) -and
            (Find-Element '[2026-11-01T11:01:00Z] ready')
    }
    (Wait-CheckBox 'Ignore timestamps' On).Toggle()
    $null = Wait-Until 'restored the exact groups' {
        (Find-Element $two) -and (Find-Element "View differences for pane $east" $button)
    }
    Click 'Back to results'


    Submit 'second' 'Send to 2 hosts'
    Outcome $eastName 'Exit 0'
    Outcome $westName 'Exit 17'

    Invoke-RunAction "Compare results$ellipsis"
    $null = Wait-Until 'second submission has two distinct results' { Find-Element $two }
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'same output but different exit codes remain separate' {
        (Find-Element $two) -and (Find-Element 'Same output as largest group')
    }
    Click "View differences for pane $west"
    $exitOnly = 'Output matches when timestamps are ignored. The exit codes differ.'
    $null = Wait-Until 'detail originally compares the messages' {
        (Find-Element $exitOnly) -and (Find-Element "Selected${dot}$westName${dot}Exit 17")
    }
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
        (Find-Element 'Showing 1 of 2 hosts') -and (Find-Element "$westName${dot}Exit code changed") -and
            !(Find-Element "View run differences for pane $east" $button)
    }
    Click 'Copy comparison'
    $null = Wait-Until 'copied summary includes all hosts and the selected mode' {
        if (!(Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE)) { return }
        $summary = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE)
        $summary.Contains('Leading timestamps ignored for comparison.') -and
            $summary.Contains("$eastName${dot}Unchanged") -and $summary.Contains("$westName${dot}Exit code changed")
    }
    Click "Save comparison as JSON$ellipsis"
    $report = Save-Comparison 'Save SSH group run comparison as JSON' 'ssh-group-run-comparison-1-to-2.json' | ConvertFrom-Json
    if (!$report.ignore_timestamps -or $report.counts.changed -ne 1 -or $report.counts.unchanged -ne 1 -or
        ($report.hosts | Where-Object pane_id -EQ $west).change -ne 'exit_code_changed' -or
        ($report.hosts | Where-Object pane_id -EQ $east).change -ne 'unchanged') {
        throw 'The JSON report disagrees with the comparison'
    }
    Click "View run differences for pane $west"
    $null = Wait-CheckBox 'Ignore timestamps' On
    $null = Wait-Until 'the host detail inherits the mode and retains the failure' {
        (Find-Element $exitOnly) -and (Find-Element "Run 2${dot}second${dot}Exit 17")
    }
    Click "Save full run differences$ellipsis"
    $text = Save-Comparison 'Save SSH group differences' "ssh-group-run-diff-1-to-2-pane-$west.txt"
    if (!$text.Contains($exitOnly) -or !$text.Contains('Exit 17') -or $text.Contains('2026-11-01')) {
        throw 'The text report lost the exit or exported timestamp-only differences'
    }
    (Wait-CheckBox 'Ignore timestamps' On).Toggle()
    $null = Wait-Until 'return to the original West output' { Find-Element "Added line 1${dot}[2026-11-01T11:02:00Z] ready" }
    Click 'Back to run overview'
    $null = Wait-CheckBox 'Ignore timestamps' On
    (Wait-CheckBox 'Ignore timestamps' On).Toggle()
    $null = Wait-Until 'restored exact run summary' { Find-Element 'Showing 2 of 2 hosts' }
    Click 'Back to results'

    # The unsent draft and East-only roster must survive each preparation.
    # The SSH harness also checks for exactly first and second on each wire.
    $followUp = 'Prepare follow-up for changed hosts'
    $witness = 'preserve this unsent draft'
    (Wait-CheckBox $westName On).Toggle()
    $null = Wait-CheckBox $westName Off
    $null = Set-DispatchDraft $witness 'Send to 1 host'
    Open-RunComparison
    Test-HostDraft $followUp On

    Open-RunComparison
    (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
    $null = Wait-Until 'West is the only changed host' { Find-Element "$westName${dot}Exit code changed" }
    Select-NativeComboItem 'Filter compared hosts' 'Unchanged' -Close
    $null = Wait-Until 'an unchanged-only view cannot prepare a follow-up' {
        $action = Find-Element $followUp $button
        (Find-Element "$eastName${dot}Unchanged") -and (Find-Element 'Showing 1 of 2 hosts') -and
            (!$action -or !$action.Current.IsEnabled)
    }
    Select-NativeComboItem 'Filter compared hosts' 'All hosts' -Close
    $null = Wait-Until 'both hosts shown with only West changed' {
        (Find-Element "$eastName${dot}Unchanged") -and (Find-Element "$westName${dot}Exit code changed")
    }
    Test-HostDraft $followUp Off

    $fromOutput = 'Prepare follow-up for matching hosts'
    Click "Live output$ellipsis"
    $null = Wait-Until 'both recipients have retained output' {
        (Find-Element "Focus output pane $east" $button) -and (Find-Element "Focus output pane $west" $button)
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
        (Find-Element "Focus output pane $west" $button) -and !(Find-Element "Focus output pane $east" $button)
    }
    Test-HostDraft $fromOutput Off
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
