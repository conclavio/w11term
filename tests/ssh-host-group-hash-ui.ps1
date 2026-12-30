[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$config = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).profiles
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Set-Field([string]$Name, [string]$Text) {
    $value = Wait-Until "editable '$Name'" {
        $item = Find-Element $Name $edit
        $provider = $null
        if ($item -and $item.TryGetCurrentPattern(
                [System.Windows.Automation.ValuePattern]::Pattern, [ref]$provider)) { $provider }
    }
    $value.SetValue($Text)
}
function Open-Baseline([string]$ReportPath) {
    Invoke-NativeMenuAction 'Show comparison results' "Compare with saved report$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose a saved SSH group file report'
    $null = Wait-Until 'select the saved comparison' { [FixtureDialog]::SetFilename($dialog, $ReportPath, '') }
    $null = Wait-Until 'accept the saved comparison' { [FixtureDialog]::ClickButton($dialog, 1) }
}

$east = [IO.File]::ReadAllText((Join-Path $State 'East'))
$west = [IO.File]::ReadAllText((Join-Path $State 'West'))
function Get-FixtureDigest([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        [BitConverter]::ToString($sha.ComputeHash([IO.File]::ReadAllBytes($Path))).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}
$stable = Get-FixtureDigest $east
$other = Get-FixtureDigest $west
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = $State
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$approved = Join-Path $State 'approved build.bin'
[IO.File]::Copy($east, $approved)
$launch = @('--profiles',('"' + $profiles + '"'),'--profile','East','--tab','West',
    '--tab','North','--tab','Missing','--tab','Oversized','--cols','120','--rows','38')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $sessions = @((Control @('list')).sessions)
    $targets = @{}
    foreach ($session in $sessions) {
        $name = $session.label
        $port = $config.$name.port
        $targets[$name] = "$name$($dot)test@127.0.0.1:$port$($dot)Pane $($session.id)"
        $null = Control @('wait-for-text','--pane',"$($session.id)",'--timeout','15','ready')
    }
    Run-Palette 'SSH host group'
    Click 'Select shown'
    foreach ($target in $targets.Values) { $null = Wait-CheckBox $target On }
    $owner = (Control @('list-ssh-groups')).windows | Where-Object { $_.groups.Count -eq 1 }
    $scope = @('--window', "$($owner.window_id)", '--tab', "$($owner.groups[0].tab_id)")
    $capture = @('ssh-group-file-snapshot') + $scope + @('--path', '/build.bin', '--timeout', '15')
    $baseline = Join-Path $State 'prior deployment.json'
    $null = Control ($capture + @('--output-file', $baseline))
    Invoke-NativeMenuAction 'Roster actions' "Compare file$ellipsis"
    Set-Field 'Remote file path' '/build.bin'
    (Wait-CheckBox 'Compare by SHA-256' Off).Toggle()
    $null = Wait-CheckBox 'Compare by SHA-256' On
    $null = Wait-Until 'review the maximum transfer before reading' {
        Find-Element 'Stream up to 64 MiB per host over SFTP (320 MiB total). Only file sizes and SHA-256 digests are kept.'
    }
    Click 'Compare on 5 hosts'
    $null = Wait-Until 'group equal-length binaries by all bytes' {
        $labels = (Get-NativeTextLabels) -join ' | '
        (Find-Element "2 versions across 3 files$($dot)2 unavailable") -and
        $labels.Contains("Version 1$dot$($targets['East'])$($dot)300000 bytes") -and
        $labels.Contains("Version 2$dot$($targets['West'])$($dot)300000 bytes") -and
        $labels.Contains("Version 1$dot$($targets['North'])$($dot)300000 bytes") -and
        $labels.Contains("SHA-256  $stable") -and $labels.Contains("SHA-256  $other") -and
        $labels.Contains("Unavailable$dot$($targets['Missing'])") -and
        $labels.Contains('SHA-256 byte limit') -and !(Find-Element 'View differences' $button)
    }
    Set-Field 'Expected SHA-256' 'invalid'
    $null = Wait-Until 'explain incomplete digest' {
        Find-Element 'Enter 64 hexadecimal digits to check the expected SHA-256.'
    }
    Set-Field 'Expected SHA-256' $other.ToUpperInvariant()
    $null = Wait-Until 'match uppercase expected SHA-256 against captured hashes' {
        Find-Element "1 match expected$($dot)2 different$($dot)2 unavailable"
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Matches expected (1)'
    $null = Wait-Until 'only matching hosts are shown' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains("SHA-256  $other") -and !$labels.Contains("SHA-256  $stable")
    }
    Click "Choose local file$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose a local file to compare'
    $null = Wait-Until 'select approved build' { [FixtureDialog]::SetFilename($dialog, $approved, '') }
    $null = Wait-Until 'accept local file' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'verify local build against the same captures' {
        $labels = (Get-NativeTextLabels) -join ' | '
        (Find-Element "2 match expected$($dot)1 different$($dot)2 unavailable") -and
        $labels.Contains('approved build.bin') -and $labels.Contains("SHA-256  $stable") -and
        !$labels.Contains("SHA-256  $other")
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Digest mismatch (1)'
    $null = Wait-Until 'one mismatch and no missing files' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains("SHA-256  $other") -and !$labels.Contains("SHA-256  $stable") -and
        !$labels.Contains("Unavailable$dot$($targets['Missing'])")
    }
    Click "Choose local file$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose a local file to compare'
    $null = Wait-Until 'cancel the picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel keeps the comparison and the selected filter' {
        (Find-Element "Choose local file$ellipsis" $button) -and
        (Find-Element "2 match expected$($dot)1 different$($dot)2 unavailable")
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Different from reference (1)'
    $null = Wait-Until 'one outlying binary' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains("SHA-256  $other") -and !$labels.Contains("SHA-256  $stable")
    }
    Open-Baseline $baseline
    $null = Wait-Until 'the saved report keeps the filter and the local digest comparison' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains("3 unchanged$($dot)0 changed$($dot)2 unverified") -and
        $labels.Contains('Matches saved file') -and $labels.Contains('approved build.bin') -and
        !$labels.Contains("SHA-256  $stable")
    }
    $wrong = Join-Path $State 'different path.json'
    [IO.File]::WriteAllText($wrong, [IO.File]::ReadAllText($baseline).Replace('/build.bin', '/different.bin'))
    Open-Baseline $wrong
    $null = Wait-Until 'a different path cannot replace the last good baseline' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains('different remote file') -and $labels.Contains("3 unchanged$($dot)0 changed$($dot)2 unverified")
    }
    [IO.File]::Copy($east, $west, $true)
    [IO.File]::WriteAllText($approved, 'changed after verification')
    Click 'Compare again'
    $null = Wait-Until 'same SHA-256 with a distinct original digest on West' {
        $labels = (Get-NativeTextLabels) -join ' | '
        (Find-Element "3 match expected$($dot)0 different$($dot)2 unavailable") -and
        $labels.Contains("Version 1$dot$($targets['West'])$($dot)300000 bytes$($dot)Changed since first check") -and
        $labels.Contains("First check  $other") -and $labels.Contains("SHA-256  $stable") -and
        !(Find-Element "View change on $($targets['West'])" $button)
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Changed since saved report (1)'
    $null = Wait-Until 'only West differs from the saved report after refresh' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains("2 unchanged$($dot)1 changed$($dot)2 unverified") -and
        $labels.Contains('Differs from saved file') -and $labels.Contains("Saved file  $other") -and
        $labels.Contains($targets['West']) -and !$labels.Contains($targets['North'])
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Unverified against saved report (2)'
    $null = Wait-Until 'unreadable hosts have separate results' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains('Unavailable in both reports') -and !$labels.Contains($targets['West'])
    }
    Invoke-NativeMenuAction 'Show comparison results' 'Clear saved baseline'
    $null = Wait-Until 'clearing the saved report keeps the first check' {
        $labels = (Get-NativeTextLabels) -join ' | '
        $labels.Contains("First check  $other") -and !$labels.Contains("Saved file  $other") -and
        $labels.Contains($targets['North'])
    }
    Set-Field 'Expected SHA-256' $other
    $null = Wait-Until 'identical files can all be the wrong build' {
        (Find-Element "0 match expected$($dot)3 different$($dot)2 unavailable") -and
        !((Get-NativeTextLabels) -join ' | ').Contains('approved build.bin')
    }
    Set-Field 'Expected SHA-256' ''
    $null = Wait-Until 'clear expectation' { Find-Element "3 readable files match$($dot)2 unavailable" }
    Set-Field 'Expected SHA-256' $other
    Invoke-NativeMenuAction 'Show comparison results' 'Digest mismatch (3)'
    Invoke-NativeMenuAction 'Show comparison results' "Save full report as JSON$ellipsis"
    $dialog = Wait-OwnedDialog 'Save SSH group file comparison as JSON'
    Set-ExportFixtureName $dialog 'ssh-group-files.json'
    $null = Wait-Until 'save all host fingerprints' { [FixtureDialog]::ClickButton($dialog, 1) }
    $reportFile = Join-Path $State 'ssh-group-files.json'
    $null = Wait-Until 'the report covers filtered and hidden hosts' {
        if (![IO.File]::Exists($reportFile)) { return }
        $report = [IO.File]::ReadAllText($reportFile) | ConvertFrom-Json
        $report.hosts.Count -eq 5
    }
    $raw = [IO.File]::ReadAllText($reportFile)
    $report = $raw | ConvertFrom-Json
    $row = $report.hosts | Where-Object pane_id -eq ($sessions | Where-Object label -eq 'West').id
    if ($report.schema_version -ne 1 -or $report.remote_path -ne '/build.bin' -or
        $report.mode -ne 'sha256' -or $report.expected_sha256 -cne $other -or
        $report.counts.unavailable -ne 2 -or $report.counts.versions -ne 1 -or
        $row.first.sha256 -cne $other -or $row.current.sha256 -cne $stable -or
        $row.change -ne 'changed' -or $row.matches_expected -ne $false -or
        $row.address -ne "test@127.0.0.1:$($config.West.port)" -or
        !$report.first_completed_at -or !$report.completed_at -or $raw.Contains('approved build.bin')) {
        throw 'Export omitted host metadata, changed hashes or included a local path'
    }
    Click 'Select only these 3 hosts'
    foreach ($name in @('East', 'West', 'North')) {
        $null = Wait-CheckBox $targets[$name] On
    }
    $null = Wait-CheckBox $targets['Missing'] Off
    $null = Wait-CheckBox $targets['Oversized'] Off
    Click 'Restore draft'
    foreach ($target in $targets.Values) { $null = Wait-CheckBox $target On }
    $full = (Control $capture).snapshot
    $check = @('check-live-ssh-group-files') + $scope + @('--path', '/build.bin', '--timeout', '15')
    $drift = & $Cli --pid $app.Id @check --baseline $baseline | ConvertFrom-Json
    $changed = @($drift.hosts | Where-Object change_since_baseline -eq 'changed')
    if ($LASTEXITCODE -ne 2 -or $drift.status -ne 'failed' -or $drift.complete -or
        $changed.Count -ne 1 -or $changed[0].baseline_sha256 -cne $other -or
        $changed[0].address -ne "test@127.0.0.1:$($config.West.port)") {
        throw 'The live baseline missed the changed file or hid unavailable hosts'
    }
    $partial = & $Cli --pid $app.Id @check | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $partial.status -ne 'inconclusive' -or $partial.complete -ne $false -or
        $partial.hosts.Count -ne 5 -or $partial.versions -ne 1) {
        throw 'Unavailable hosts let a partial deployment pass'
    }
    if ($full.counts.hosts -ne 5 -or $full.counts.unavailable -ne 2 -or
        $full.counts.readable -ne 3 -or $full.counts.versions -ne 1 -or $full.expected_sha256) {
        throw 'The live capture dropped unavailable hosts or reused an earlier expectation'
    }
    (Wait-CheckBox 'Use wildcards' Off).Toggle()
    $null = Wait-CheckBox 'Use wildcards' On
    Set-Field 'Host filter' 'East, West'
    $null = Wait-Until 'only East and West are checked and shown' {
        $roster = (Control (@('get-ssh-group-roster') + $scope)).roster
        $roster.counts.checked -eq 5 -and $roster.counts.checked_shown -eq 2
    }
    $north = ($sessions | Where-Object label -eq 'North').id
    $null = Control @('focus-pane', '--pane', "$north")
    $before = ((Control @('list-windows')).windows | Where-Object window_id -eq $owner.window_id).active_tab_title
    $errorPath = Join-Path $State 'rejected.txt'
    $arguments = @('--pid', "$($app.Id)") + $check + @('--baseline', ('"' + $baseline + '"'))
    $rejected = Start-Process -FilePath $Cli -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru -RedirectStandardError $errorPath
    if ($rejected.ExitCode -ne 1 -or ![IO.File]::ReadAllText($errorPath).Contains('match the required SSH addresses')) {
        throw 'A changed roster should stop before any reads'
    }
    $eastAddress = "test@127.0.0.1:$($config.East.port)"
    $westAddress = "test@127.0.0.1:$($config.West.port)"
    $wrong = @('--exact-roster','--require-address',$eastAddress,'--require-address',"test@127.0.0.1:$($config.North.port)")
    $arguments = @('--pid', "$($app.Id)") + $check + $wrong
    $rejected = Start-Process -FilePath $Cli -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru -RedirectStandardError $errorPath
    if ($rejected.ExitCode -ne 1 -or ![IO.File]::ReadAllText($errorPath).Contains('match the required SSH addresses')) {
        throw 'An explicit address mismatch should stop before any reads'
    }
    $destination = Join-Path $State 'live comparison.json'
    $save = $capture + @('--output-file', $destination)
    $receipt = Control $save
    $raw = [IO.File]::ReadAllText($destination)
    $snapshot = $raw | ConvertFrom-Json
    $names = ($snapshot.hosts.display_name | Sort-Object) -join ','
    if ($receipt.snapshot_path -ne $destination -or $names -ne "$($targets['East']),$($targets['West'])" -or
        $snapshot.hosts[0].current.sha256 -cne $stable -or !$snapshot.hosts[0].reviewed_generation -or
        $snapshot.hosts[1].current.sha256 -cne $stable -or !$snapshot.hosts[1].reviewed_generation) {
        throw "Inactive roster snapshot had the wrong hosts or contents: $raw"
    }
    $duplicate = & $Cli --pid $app.Id @save | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $duplicate.ok -or [IO.File]::ReadAllText($destination) -cne $raw) {
        throw 'The capture must reject existing output before reading remote files'
    }
    $paired = & $Cli --pid $app.Id @check --baseline $destination --attempts 3 --interval 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$paired.complete -or $paired.status -ne 'passed' -or
        $paired.attempts.Count -ne 1 -or $paired.attempt_limit -ne 3 -or
        $paired.expectation_source -ne 'baseline' -or $paired.hosts[0].change_since_baseline -ne 'unchanged') {
        throw 'The pinned two-host baseline should pass'
    }
    $match = & $Cli --pid $app.Id @check --local-file $east --require-address $westAddress --exact-roster --require-address $eastAddress | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $match.status -ne 'passed' -or !$match.complete -or
        !$match.exact_roster -or $match.required_addresses.Count -ne 2 -or
        $match.expectation_source -ne 'local_file' -or $match.hosts.Count -ne 2 -or
        $match.expected_sha256 -cne $stable -or $match.required_path -ne '/build.bin') {
        throw 'The live build verification did not check both expected binaries'
    }
    $verdictFile = Join-Path $State 'live verdict.json'
    $retry = @('--attempts','2','--interval','1','--exact-roster','--require-address',$eastAddress,'--require-address',$westAddress)
    $receipt = & $Cli --pid $app.Id @check @retry --expected-sha256 $other --output-file $verdictFile | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$receipt.ok -or $receipt.result.path -ne $verdictFile) {
        throw 'A confirmed mismatch should save its verdict and exit 2'
    }
    $verdict = [IO.File]::ReadAllText($verdictFile) | ConvertFrom-Json
    if (!$verdict.complete -or $verdict.status -ne 'failed' -or $verdict.hosts[0].matches_expected -ne $false -or
        $verdict.attempts.Count -ne 2 -or $verdict.attempts[0].status -ne 'failed' -or $verdict.attempts[1].status -ne 'failed') {
        throw 'Host agreement masked the wrong deployed build'
    }
    $after = ((Control @('list-windows')).windows | Where-Object window_id -eq $owner.window_id).active_tab_title
    $roster = (Control (@('get-ssh-group-roster') + $scope)).roster
    if (!$before -or $before -ne $after -or $roster.counts.checked -ne 5 -or $roster.counts.checked_shown -ne 2) {
        throw 'The CLI changed the active tab or the group selection'
    }
} catch {
    $message = $_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace
    try { $message += [Environment]::NewLine + ((Get-NativeTextLabels) -join ' | ') } catch {}
    throw $message
} finally {
    Close-FixtureApp $app
}
