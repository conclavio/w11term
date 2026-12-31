[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'timings.tsv'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7"}}')
$profiles = Join-Path $State 'profiles.json'
$peer = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$gate = Join-Path $peer 'hold-shell-output'
$laterGate = Join-Path $peer 'hold-shell-output-start'

# Check the exact fields as well as values. The history query must omit command
# text, working directories, output and any other identifying metadata.
function Assert-RunFields($Record, [hashtable]$Expected) {
    $names = @($Record.PSObject.Properties.Name)
    # The baseline has a field named count which shadows Hashtable.Count.
    if ($names.Count -ne $Expected.Keys.Count) { throw "Unexpected command-runs fields: $names" }
    foreach ($key in $Expected.Keys) {
        $value = $Record.$key
        $wanted = $Expected[$key]
        if ($names -cnotcontains $key -or $value -ne $wanted -or
            ($wanted -is [bool] -and $value -isnot [bool]) -or
            ($null -ne $wanted -and $wanted -isnot [bool] -and
                $value -isnot [long] -and $value -isnot [int] -and $value -isnot [double] -and $value -isnot [decimal])) {
            throw "Expected command-runs field '$key' to be '$wanted' with its JSON type"
        }
    }
}

# Windows PowerShell 5.1 parses a fractional JSON number as Decimal.
# Exercise both halves even when the real captures land on a whole millisecond.
Assert-RunFields ('{"median_ms":376.5,"delta_ms":-0.5}' | ConvertFrom-Json) @{ median_ms = 376.5; delta_ms = -0.5 }

function Assert-RunHistory($Selected, [array]$ExpectedRuns, [hashtable]$Baseline) {
    $result = Control @('command-runs','--pane',"$pane",'--connection-generation',"$generation",'--id',"$($Selected.id)")
    if ($result.PSObject.Properties.Name -cnotcontains 'runs' -or $result.runs -isnot [array] -or
        $result.runs.Count -ne $ExpectedRuns.Count -or
        ($result | ConvertTo-Json -Depth 5) -match 'timing run|timing-started|timing-held|palette-ssh') {
        throw 'Expected a content-free array of retained runs through the selected capture'
    }
    Assert-RunFields ($result | Select-Object -Property * -ExcludeProperty runs,baseline) @{
        pane = $pane
        connection_generation = $generation
        id = $Selected.id
    }
    Assert-RunFields $result.baseline $Baseline
    for ($i = 0; $i -lt $ExpectedRuns.Count; $i++) {
        $entry = $ExpectedRuns[$i]
        Assert-RunFields $result.runs[$i] @{
            id = $entry.id
            finished_unix_ms = $entry.finished_unix_ms
            duration_ms = $entry.duration_ms
            exit_code = $entry.exit_code
            output_available = $true
        }
    }
}

function Assert-RunError($Id, $Generation, [string]$Reason) {
    $raw = & $Cli --pid $app.Id command-runs --pane $pane --connection-generation $Generation --id $Id
    $code = $LASTEXITCODE
    $reply = $raw | ConvertFrom-Json
    if ($code -ne 1 -or $reply.ok -or $reply.error -notmatch $Reason -or
        $raw -match 'timing run|timing-started|timing-held|palette-ssh') {
        throw "Expected a content-free command-runs error matching '$Reason' for ID $Id"
    }
}

function Assert-DurationComparison([string[]]$Arguments, [int]$ExitCode, $Delta, $Limit, [string]$Outcome, $Reference) {
    if ($null -ne $Limit) { $Arguments += @('--max-duration-increase-ms', "$Limit") }
    $raw = & $Cli @Arguments
    $actualExit = $LASTEXITCODE
    if ($raw -match 'timing run|timing-started|timing-held') {
        throw 'A comparison response included command text or output'
    }
    $reply = $raw | ConvertFrom-Json
    $result = $reply.result
    if ($null -ne $Reference -and ($result.before.id -ne $Reference.id -or
        $result.before.duration_ms -ne $Reference.duration_ms)) {
        throw "Expected the measured time and ID of capture $($Reference.id)"
    }
    if ($actualExit -ne $ExitCode -or !$reply.ok -or $result.matches -ne ($ExitCode -eq 0) -or
        !$result.output_matches -or !$result.exit_codes_match -or
        $result.PSObject.Properties.Name -notcontains 'duration_delta_ms' -or $result.duration_delta_ms -ne $Delta) {
        throw "Expected exit $ExitCode and duration delta '$Delta', got exit $actualExit with $raw"
    }
    if ($null -ne $Limit) {
        $check = $result.duration_check
        $increase = if ($null -ne $Delta) { [Math]::Max([long]0, [long]$Delta) }
        if ($check.outcome -cne $Outcome -or $check.maximum_increase_ms -ne $Limit -or
            $check.PSObject.Properties.Name -notcontains 'increase_ms' -or $check.increase_ms -ne $increase) {
            throw "Expected $Outcome for a $Limit ms limit and '$increase' ms increase, got $raw"
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $pane = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    # Both commands print timing-started. Wait for the unique marker in the second prompt.
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','timing-held')
    Start-Sleep -Milliseconds 400
    [IO.File]::Delete($gate)
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','timing-ready')
    $history = Control @('list-commands','--pane',"$pane")
    $slow, $quick, $unknown = $history.commands
    if ($history.commands.Count -ne 3 -or $slow.id -ne 3 -or $quick.id -ne 2 -or
        $slow.command -cne 'timing run' -or $quick.command -cne $slow.command -or
        $slow.exit_code -ne 0 -or $quick.exit_code -ne 0 -or
        $unknown.exit_code -ne 9 -or $null -ne $unknown.duration_ms -or
        $null -eq $quick.duration_ms -or $slow.duration_ms -le $quick.duration_ms) {
        throw "Unexpected capture timing: $($history.commands | ConvertTo-Json -Compress)"
    }
    $delta = $slow.duration_ms - $quick.duration_ms
    $generation = $history.connection_generation
    Assert-RunHistory $slow @($quick, $slow) @{
        count = 1
        median_ms = $quick.duration_ms
        delta_ms = $delta
        nearest_id = $quick.id
        fastest_id = $quick.id
        slowest_id = $quick.id
    }
    Assert-RunHistory $quick @($quick) @{
        count = 0
        median_ms = $null
        delta_ms = $null
        nearest_id = $null
        fastest_id = $null
        slowest_id = $null
    }
    Assert-RunError $unknown.id $generation 'command|anonymous|unnamed'
    Assert-RunError $slow.id ($generation + 1) 'connection generation changed'

    $live = @('--pid',"$($app.Id)",'compare-command-output','--pane',"$pane",
        '--connection-generation',"$($history.connection_generation)",'--id')
    $selected = $live + "$($slow.id)"
    $previous = $selected + '--previous'
    $pair = Join-Path $State 'timed commands.w11diff'
    Assert-DurationComparison $previous 0 $delta
    Assert-DurationComparison $previous 0 $delta $delta 'passed'
    $choices = 'nearest-median','fastest','slowest'
    foreach ($choice in $choices) {
        $against = $selected + @('--against-run',$choice)
        Assert-DurationComparison $against 0 $delta $delta 'passed' $quick
        Assert-DurationComparison $against 2 $delta ($delta - 1) 'exceeded' $quick
        $missing = & $Cli @live $quick.id --against-run $choice | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $missing.ok -or $missing.error -notmatch 'earlier timed successful run') {
            throw "Expected $choice to reject a selection with no earlier timed success"
        }
    }
    Assert-DurationComparison ($previous + @('--save-comparison',$pair)) 2 $delta ($delta - 1) 'exceeded'
    $faster = $live + @("$($quick.id)",'--against-id',"$($slow.id)")
    Assert-DurationComparison $faster 0 (-$delta) 0 'passed'

    $offline = @('check-file-comparison',$pair)
    Assert-DurationComparison $offline 0 $delta $delta 'passed'
    Assert-DurationComparison $offline 2 $delta ($delta - 1) 'exceeded'

    # Keep identical output and exit codes. Only the reference timing is missing.
    $archive = [IO.File]::ReadAllText($pair) | ConvertFrom-Json
    if ($archive.command_durations_ms[0] -ne $quick.duration_ms -or
        $archive.command_durations_ms[1] -ne $slow.duration_ms) {
        throw 'The saved pair lost its measured command durations'
    }
    $archive.command_durations_ms[0] = $null
    $missing = Join-Path $State 'untimed reference.w11diff'
    [IO.File]::WriteAllText($missing, ($archive | ConvertTo-Json -Depth 8 -Compress))
    $reference = $selected + @('--against-comparison',$missing,'--side','before')
    Assert-DurationComparison $reference 0 $null
    Assert-DurationComparison $reference 1 $null $delta 'inconclusive'
    Assert-DurationComparison @('check-file-comparison',$missing) 1 $null $delta 'inconclusive'

    # The earlier successes are equally far from the median. Prefer the newer
    # success on a tie, skipping the more recent failure of the same command.
    [IO.File]::Delete($laterGate)
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','timing-latest')
    $latest, $failed = (Control @('list-commands','--pane',"$pane")).commands[0,1]
    if ($latest.id -ne 5 -or $latest.exit_code -ne 0 -or $null -eq $latest.duration_ms -or
        $failed.id -ne 4 -or $failed.exit_code -ne 9 -or $null -eq $failed.duration_ms) {
        throw 'Expected a timed failure followed by a timed success'
    }
    $median = ($quick.duration_ms + $slow.duration_ms) / 2
    Assert-RunHistory $latest @($quick, $slow, $failed, $latest) @{
        count = 2
        median_ms = $median
        delta_ms = $latest.duration_ms - $median
        nearest_id = $slow.id
        fastest_id = $quick.id
        slowest_id = $slow.id
    }
    foreach ($choice in $choices) {
        $expected = if ($choice -eq 'fastest') { $quick } else { $slow }
        $against = $live + @("$($latest.id)",'--against-run',$choice,'--require-match')
        $actualDelta = $latest.duration_ms - $expected.duration_ms
        Assert-DurationComparison $against 0 $actualDelta $null '' $expected
    }

    $button = [System.Windows.Automation.ControlType]::Button
    Run-Palette 'Command history'
    $null = Wait-Until 'command history' { (Find-Element 'Compare earlier runs' $button).Current.IsEnabled }
    Invoke-NativeMenuAction 'Compare earlier runs' ('Run history' + [char]0x2026)
    foreach ($name in 'Closest to median','Fastest','Slowest') {
        $capture = if ($name -eq 'Fastest') { $quick.id } else { $slow.id }
        $null = Wait-Until 'successful runs menu' { (Find-Element 'Compare with a successful run' $button).Current.IsEnabled }
        Invoke-NativeMenuAction 'Compare with a successful run' ($name + ' ' + [char]0xb7 + ' Capture ' + $capture)
        $null = Wait-Until "$name selects capture $capture" {
            ((Get-NativeTextLabels) -like "Reference *Capture $capture *") -and
                (Find-Element 'No output changes.') -and (Find-Element 'Back to run history' $button).Current.IsEnabled
        }
        Invoke-Button (Find-Element 'Back to run history' $button)
    }
    $null = Wait-Until 'run table restored' { (Find-Element 'Compare with a successful run' $button).Current.IsEnabled }

    $table = "Capture`tFinished (local)`tExit code`tElapsed (ms)`tOutput available`r`n"
    foreach ($run in $quick, $slow, $failed, $latest) {
        $finished = [DateTimeOffset]::FromUnixTimeMilliseconds($run.finished_unix_ms).ToLocalTime()
        $local = $finished.ToString('yyyy-MM-dd HH:mm:ss.fff zzz', [Globalization.CultureInfo]::InvariantCulture)
        $table += "$($run.id)`t$local`t$($run.exit_code)`t$($run.duration_ms)`tYes`r`n"
    }
    Invoke-Button (Find-Element 'Copy run timings as TSV' $button)
    $null = Wait-Until 'copied only the four timing rows and their header' {
        [string]::Equals((Read-ClipboardFixture), $table, [StringComparison]::Ordinal) -and
            (Find-Element 'Copied run timings' ([System.Windows.Automation.ControlType]::Text))
    }

    # Capture 3 is slower than its sole earlier success by exactly $delta.
    # The upper bound excludes later slowdowns even on a busy runner, since
    # their baseline already includes capture 3 and is higher than capture 2.
    $query = "slower:${delta}ms duration:<=$($slow.duration_ms)ms exit:0 timing"
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $dot = ' ' + [char]0xb7 + ' '
    $label = "timing run${dot}exit 0"
    Invoke-Button (Find-Element 'Back to command history' $button)
    $field = Wait-Until 'pane history filter' { Find-Element 'Search command history' $edit }
    $field.GetCurrentPattern($value).SetValue($query)
    $null = Wait-Until 'the pane shows only the slower success at the exact bound' {
        (Find-Element "Selected, $label" $button) -and !(Find-Element $label $button) -and
            ((Get-NativeTextLabels) -like "*$delta ms slower*")
    }

    Invoke-Button (Find-Element 'Return to pane' $button)
    Wait-Focus $pane
    Run-Palette ('Find command history' + [char]0x2026)
    $field = Wait-PickerEditor 'Search commands across panes' 'window history filter'
    $field.GetCurrentPattern($value).SetValue("addr:here $query")
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $null = Wait-Until 'the window picker shows the same slowdown on the original pane' {
        $rows = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
            Where-Object { $_.Current.Name -like "Pane ${pane}${dot}*timing run*" })
        $rows.Count -eq 1 -and $rows[0].Current.Name -like "*exit 0${dot}timing run*$delta ms slower*"
    }
    (Find-Element 'Search commands across panes' $edit).SetFocus()
    Press-Key 0x0d
    $null = Wait-Until 'open the single window result in history' {
        (Find-Element 'Back to search results' $button) -and (Find-Element 'Compare earlier runs' $button).Current.IsEnabled
    }
    Invoke-NativeMenuAction 'Compare earlier runs' ('Run history' + [char]0x2026)
    $null = Wait-Until 'the slower result opens capture 3 rather than the latest identical output' {
        Find-Element 'Compare capture 2 with capture 3' $button
    }
} finally {
    [IO.File]::Delete($laterGate)
    [IO.File]::Delete($gate)
    Close-FixtureApp $app
}
