[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profilePath = Join-Path $State 'profiles.json'
$profiles = ([IO.File]::ReadAllText($profilePath) | ConvertFrom-Json).profiles
$baseline = Join-Path $State 'known good.w11folder'
$reportPath = Join-Path $State 'deployment report.json'
$root = '/shell directory'
$source = $profiles.'baseline-ssh'
$sourceEndpoint = "$($source.user)@$($source.host):$($source.port)"

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profilePath + '"'),'--profile','baseline-ssh') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $before = ((Control @('list')).sessions | Where-Object label -eq 'baseline-ssh').id
    $null = Control @('wait-for-text','--pane',"$before",'--timeout','15','src/trace.rs')
    $generation = (Control @('inspect','--pane',"$before")).connection_generation
    $saved = Control @('save-sftp-folder-reference','--pane',"$before",'--root',$root,
        '--connection-generation',"$generation",'--verify-sha256','config.txt','--verify-sha256','keep.txt',
        '--verify-sha256','removed.txt','--verify-sha256','type.txt','--output-file',$baseline)
    if ($saved.sha256_files -ne 4 -or $saved.reference.ssh_destination -cne $sourceEndpoint -or
        $saved.reference.connection_generation -ne $generation) {
        throw 'The archive receipt should identify the original source and all four digests'
    }

    $current = (Control @('open','--profile','deployment-ssh','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$current",'--timeout','15','src/trace.rs')
    $null = Control @('close-pane','--pane',"$before")
    $null = Wait-Until 'the original baseline pane has closed' {
        -not ((Control @('list')).sessions | Where-Object id -eq $before)
    }
    $generation = (Control @('inspect','--pane',"$current")).connection_generation
    $comparison = @('compare-sftp-folders','--reference-file',$baseline,'--current-pane',"$current",
        '--current-root',$root,'--current-connection-generation',"$generation")
    $captured = Control ($comparison + @('--output-file',$reportPath))
    if ($captured.sha256_checks -ne 2 -or $captured.reference.ssh_destination -cne $sourceEndpoint -or
        $captured.current.pane -ne $current -or (-not $captured.reference.saved_unix_seconds)) {
        throw 'The capture should identify the saved reference and the live deployment'
    }
    $report = [IO.File]::ReadAllText($reportPath) | ConvertFrom-Json
    if ($report.reference.saved_source.endpoint -cne $sourceEndpoint -or $report.counts.metadata_changed -ne 0 -or
        $report.counts.reference_only -ne 1 -or $report.counts.type_changed -ne 1 -or
        ($report.file_verifications | Where-Object path -ceq 'config.txt').result -cne 'different' -or
        ($report.file_verifications | Where-Object path -ceq 'keep.txt').result -cne 'match') {
        throw 'The report should preserve provenance and detect changed bytes despite matching metadata'
    }
    $check = & $Cli check-sftp-folder-comparison $reportPath --max-changed-paths 10 --require-matching-sha256 'removed.txt' --require-matching-sha256 'type.txt' | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or $check.changed_path_count -ne 3 -or
        $check.required_sha256.'removed.txt' -cne 'unavailable' -or
        $check.required_sha256.'type.txt' -cne 'unavailable') {
        throw 'A missing or nonregular file should fail a digest requirement independently of the change budget'
    }

    $selectedReport = Join-Path $State 'selected digest report.json'
    $rejected = & $Cli --pid $app.Id @comparison --verify-sha256 not-captured.txt --output-file $selectedReport | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $rejected.ok -or $rejected.error -cnotlike '*No saved SHA-256*' -or
        (Test-Path -LiteralPath $selectedReport)) {
        throw 'A requested digest must have been stored in the baseline'
    }
    $selected = Control ($comparison + @('--verify-sha256','keep.txt','--output-file',$selectedReport))
    if ($selected.sha256_checks -ne 1) { throw 'Only the selected digest should be compared' }
    $check = & $Cli check-sftp-folder-comparison $selectedReport --path-prefix keep.txt --require-matching-sha256 keep.txt | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $check.status -cne 'passed') { throw 'The stored matching digest should pass' }
    Wait-Focus $current
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
