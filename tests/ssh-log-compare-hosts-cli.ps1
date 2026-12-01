[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$config = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$beforeEndpoint = 'test@127.0.0.1:' + $config.profiles.'baseline-ssh'.port
$afterEndpoint = 'test@127.0.0.1:' + $config.profiles.'peer-ssh'.port
$peerRoot = [IO.File]::ReadAllText((Join-Path $State 'peer-fixture-root'))
$baselineUnit = 'worker@canonical.service'
$peerUnit = 'worker@peer.service'
$invocation = '0123456789abcdef0123456789abcdef'
$older = 'ffffffffffffffffffffffffffffffff'
$dot = ' ' + [char]0xb7 + ' '

function Assert-Comparison([string]$Path, [string]$AfterUnit, [string[]]$ExtraOptions) {
    $receipt = Control ($options + @('--output-file',$Path) + $ExtraOptions)
    if ($receipt.pane -ne $baseline -or $receipt.after_pane -ne $peer -or
        $receipt.connection_generation -ne $baselineGeneration -or
        $receipt.after_connection_generation -ne $peerGeneration -or $receipt.path -ne $Path -or
        $receipt.unit -cne $baselineUnit -or $receipt.after_unit -cne $AfterUnit -or
        $receipt.before -cne $invocation -or $receipt.after -cne $invocation -or $receipt.severity -cne 'warning') {
        throw "Incorrect cross-host capture receipt: $($receipt | ConvertTo-Json -Compress)"
    }
    $archive = & $Cli compare-ssh-logs $Path --category all | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $archive.metadata.before.ssh_endpoint -cne $beforeEndpoint -or
        $archive.metadata.after.ssh_endpoint -cne $afterEndpoint -or
        $archive.metadata.before.source -cne "Systemd journal for $baselineUnit${dot}Invocation $invocation" -or
        $archive.metadata.after.source -cne "Systemd journal for $AfterUnit${dot}Invocation $invocation" -or
        $archive.metadata.before.journal_minimum_severity -cne 'warning' -or
        $archive.metadata.after.journal_minimum_severity -cne 'warning' -or $archive.rows.Count -ne 2 -or
        ($archive.rows | Where-Object category -CEQ 'missing').message -cne 'baseline invocation warning' -or
        ($archive.rows | Where-Object category -CEQ 'new').message -cne 'peer invocation warning') {
        throw "The bundle lost a source endpoint, service, or journal record: $($archive | ConvertTo-Json -Depth 8 -Compress)"
    }
}

function Assert-Window($Scope, [long]$From, [long]$Until) {
    if ($Scope.kind -cne 'time_range' -or
        [DateTimeOffset]::Parse($Scope.from).ToUnixTimeSeconds() -ne $From -or
        [DateTimeOffset]::Parse($Scope.before).ToUnixTimeSeconds() -ne $Until) {
        throw "The offline comparison lost the selected window: $($Scope | ConvertTo-Json -Compress)"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','baseline-ssh') `
    -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $baseline = (Control @('list')).sessions[0].id
    $baselineGeneration = (Control @('wait-ssh-connected','--pane',"$baseline",'--timeout','15')).connection_generation
    $peer = (Control @('open','--profile','peer-ssh')).pane
    $originalPeer = (Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')).connection_generation
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')

    $null = Control @('disconnect-ssh-shell','--pane',"$peer",'--connection-generation',"$originalPeer")
    $exitToken = Wait-Until 'the peer shell exits' { (Control @('events','--pane',"$peer")).restart_token }
    $null = Control @('restart','--pane',"$peer",'--exit-token',"$exitToken")
    $peerGeneration = (Control @('wait-ssh-connected','--pane',"$peer",'--after-generation',"$originalPeer",'--timeout','15')).connection_generation
    if ($peerGeneration -eq $baselineGeneration) { throw 'The fixture did not establish distinct live connection generations' }

    $options = @('compare-ssh-service-runs','--pane',"$baseline",'--service',$baselineUnit,
        '--before',$invocation,'--after',$invocation.ToUpperInvariant(),'--after-pane',"$peer",
        '--connection-generation',"$baselineGeneration",'--severity','warning')
    $stalePath = Join-Path $State 'stale peer.w11log'
    $stale = & $Cli --pid $app.Id @options --first 1m --after-connection-generation $originalPeer --output-file $stalePath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stale.ok -or $stale.error -notlike '*Selecting the After SSH pane*' -or
        $stale.error -notlike '*no longer has that authenticated SSH connection*' -or (Test-Path -LiteralPath $stalePath)) {
        throw "A retired After connection was used: $($stale | ConvertTo-Json -Compress)"
    }
    Assert-Comparison (Join-Path $State 'same unit.w11log') $baselineUnit @()

    [IO.File]::WriteAllText((Join-Path $peerRoot 'invocation-journal-unit'), $peerUnit)
    $peerOptions = @('--after-service',$peerUnit,'--after-connection-generation',"$peerGeneration")
    Assert-Comparison (Join-Path $State 'different units.w11log') $peerUnit $peerOptions

    $beforeWindow = @('--before-from','2026-11-01T01:30:00-07:00','--before-until','2026-11-01T01:31:00-07:00')
    $afterWindow = @('--after-from','2026-11-01T01:30:00-08:00','--after-until','2026-11-01T01:31:00-08:00')
    $bundle = Join-Path $State 'two time windows.w11log'
    $reply = Control ($options + $peerOptions + $beforeWindow + $afterWindow + @('--output-file',$bundle))
    if ($reply.before_range.from -ne 1793521800 -or $reply.before_range.before -ne 1793521860 -or
        $reply.after_range.from -ne 1793525400 -or $reply.after_range.before -ne 1793525460 -or
        $reply.connection_generation -ne $baselineGeneration -or $reply.after_connection_generation -ne $peerGeneration) {
        throw "Incorrect live windows or connection generations: $($reply | ConvertTo-Json -Compress)"
    }
    $report = & $Cli compare-ssh-logs $bundle --category all | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $report.metadata.before.ssh_endpoint -cne $beforeEndpoint -or
        $report.metadata.after.ssh_endpoint -cne $afterEndpoint -or
        $report.metadata.before.source -cne "Systemd journal for $baselineUnit${dot}Invocation $invocation" -or
        $report.metadata.after.source -cne "Systemd journal for $peerUnit${dot}Invocation $invocation" -or
        $report.metadata.before.journal_minimum_severity -cne 'warning' -or
        $report.metadata.after.journal_minimum_severity -cne 'warning' -or $report.rows.Count -ne 2 -or
        ($report.rows | Where-Object message -CEQ 'baseline window warning').before_count -ne 205 -or
        ($report.rows | Where-Object message -CEQ 'peer window warning').after_count -ne 206) {
        throw 'The ranged comparison changed the source or capped the requested window at the recent tail'
    }
    Assert-Window $report.metadata.before.scope 1793521800 1793521860
    Assert-Window $report.metadata.after.scope 1793525400 1793525460

    $matched = Join-Path $State 'matched first minute.w11log'
    $reply = Control ($options + $peerOptions + @('--first','1m','--output-file',$matched))
    if ($reply.first_seconds -ne 60 -or
        $reply.before_range.from -ne 1793521800 -or $reply.before_range.before -ne 1793521860 -or
        $reply.after_range.from -ne 1793525400 -or $reply.after_range.before -ne 1793525460 -or
        $reply.connection_generation -ne $baselineGeneration -or $reply.after_connection_generation -ne $peerGeneration) {
        throw "Matched capture did not use both selected run starts: $($reply | ConvertTo-Json -Compress)"
    }
    $check = & $Cli check-ssh-logs $matched --filter 'dependencies ready' --max-delay-ms 250 --max-missing 0 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or $check.first_entry_timing.comparable_messages -ne 1 -or
        $check.first_entry_timing.largest_delay.delay_ms -ne 6000 -or
        [DateTimeOffset]::Parse($check.before.scope.from).ToUnixTimeSeconds() -ne 1793521800 -or
        [DateTimeOffset]::Parse($check.after.scope.from).ToUnixTimeSeconds() -ne 1793525400) {
        throw "Matched capture did not preserve the ranges and first-entry timing: $($check | ConvertTo-Json -Depth 8 -Compress)"
    }

    $localRuns = Join-Path $State 'two runs on one connection.w11log'
    $reply = Control @('compare-ssh-service-runs','--pane',"$baseline",'--service',$baselineUnit,
        '--before',$invocation,'--after',$older,'--severity','warning','--first','60s','--output-file',$localRuns)
    if ($reply.before_range.from -ne 1793521800 -or $reply.before_range.before -ne 1793521860 -or
        $reply.after_range.from -ne 1793518200 -or $reply.after_range.before -ne 1793518260 -or
        $reply.after -cne $older -or $reply.after_connection_generation -ne $baselineGeneration) {
        throw "The two invocation IDs did not resolve on the shared connection: $($reply | ConvertTo-Json -Compress)"
    }

    $absentPath = Join-Path $State 'unlisted invocation.w11log'
    $absentOptions = $options.Clone()
    $absentOptions[[Array]::IndexOf($absentOptions, '--after') + 1] = ('a' * 32)
    $absent = & $Cli --pid $app.Id @absentOptions @peerOptions --first 1m --output-file $absentPath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $absent.ok -or $absent.error -notlike '*Resolving the After service-run window*' -or
        $absent.error -notlike '*absent from the bounded service-run listing*' -or (Test-Path -LiteralPath $absentPath)) {
        throw "An unlisted invocation left a comparison or skipped the bounded lookup error: $($absent | ConvertTo-Json -Compress)"
    }

    $mixed = Join-Path $State 'window and recent.w11log'
    $sameRun = @('compare-ssh-service-runs','--pane',"$baseline",'--service',$baselineUnit,
        '--before',$invocation,'--after',$invocation,'--severity','warning','--output-file',$mixed)
    $reply = Control ($sameRun + $beforeWindow)
    $report = & $Cli compare-ssh-logs $mixed --category all | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $null -ne $reply.after_range -or $report.metadata.after.scope.kind -cne 'recent' -or
        ($report.rows | Where-Object message -CEQ 'baseline invocation warning').after_count -ne 1) {
        throw 'Comparing a window with recent entries from the same run lost a capture scope'
    }
    Assert-Window $report.metadata.before.scope 1793521800 1793521860

    $failedPath = Join-Path $State 'rejected time window.w11log'
    $failed = & $Cli --pid $app.Id @options @peerOptions @beforeWindow --after-from '2026-11-01T09:31:00Z' --after-until '2026-11-01T09:32:00Z' --output-file $failedPath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $failed.ok -or $failed.error -notlike '*Capturing the After service run journal*' -or
        (Test-Path -LiteralPath $failedPath)) {
        throw 'The rejected After window left a comparison archive or hid the failed side'
    }
    if (((Control @('list')).sessions | Where-Object active).id -ne $local) {
        throw 'Capturing both journals moved focus from PowerShell'
    }
} finally {
    Close-FixtureApp $app
}
