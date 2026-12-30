[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$peer = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$gate = Join-Path $peer 'hold-shell-output'

function Assert-DurationComparison([string[]]$Arguments, [int]$ExitCode, $Delta, $Limit, [string]$Outcome) {
    if ($null -ne $Limit) { $Arguments += @('--max-duration-increase-ms', "$Limit") }
    $raw = & $Cli @Arguments
    $actualExit = $LASTEXITCODE
    if ($raw -match 'timing run|timing-started|timing-held') {
        throw 'A comparison response included command text or output'
    }
    $reply = $raw | ConvertFrom-Json
    $result = $reply.result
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
    $live = @('--pid',"$($app.Id)",'compare-command-output','--pane',"$pane",
        '--connection-generation',"$($history.connection_generation)",'--id')
    $selected = $live + "$($slow.id)"
    $previous = $selected + '--previous'
    $pair = Join-Path $State 'timed commands.w11diff'
    Assert-DurationComparison $previous 0 $delta
    Assert-DurationComparison $previous 0 $delta $delta 'passed'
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
} finally {
    [IO.File]::Delete($gate)
    Close-FixtureApp $app
}
