[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profilePath = Join-Path $State 'profiles.json'
$profiles = ([IO.File]::ReadAllText($profilePath) | ConvertFrom-Json).profiles
$baseline = Join-Path $State 'known good.w11folder'
$guiBaseline = Join-Path $State 'known good from Files.w11folder'
$reportPath = Join-Path $State 'deployment report.json'
$root = '/shell directory'
$source = $profiles.'baseline-ssh'
$sourceEndpoint = "$($source.user)@$($source.host):$($source.port)"
$button = [System.Windows.Automation.ControlType]::Button

function Select-Digest([string]$Path) {
    $checkbox = [System.Windows.Automation.ControlType]::CheckBox
    $control = Wait-Until "digest selection for '$Path'" { Find-Element "Include SHA-256 for $Path" $checkbox }
    $toggle = $control.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    if ($toggle.Current.ToggleState -ne [System.Windows.Automation.ToggleState]::On) { $toggle.Toggle() }
}

function Set-DigestFilter([string]$Query) {
    $field = Wait-Until 'path filter for the archive' {
        Find-Element 'Filter captured paths' ([System.Windows.Automation.ControlType]::Edit)
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}

function Policy-Field([string]$Name) {
    $field = Wait-Until "enabled policy field '$Name'" {
        $item = Find-Element $Name ([System.Windows.Automation.ControlType]::Edit)
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
}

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

    Run-Palette 'Open files here'
    Invoke-SftpFolderAction ('Set folder as comparison reference' + [char]0x2026) -Comparison
    $null = Wait-Until 'the original remote inventory is captured' {
        (Get-NativeTextLabels) -like 'Captured folder reference *'
    }
    Click 'Close folder reference'
    Invoke-SftpFolderAction ('Save folder reference with SHA-256' + [char]0x2026) -Comparison
    Select-Digest 'config.txt'
    Select-Digest 'keep.txt'
    Set-DigestFilter 'REMOVED'
    Select-Digest 'removed.txt'
    Set-DigestFilter 'type.txt'
    Select-Digest 'type.txt'
    $null = Wait-Until 'selections persist across filters' { Find-Element '4 files selected' }
    $referenceConfig = [IO.File]::ReadAllText((Join-Path $State 'reference-config'))
    $originalBytes = [IO.File]::ReadAllBytes($referenceConfig)
    $originalTime = [IO.File]::GetLastWriteTimeUtc($referenceConfig)
    try {
        [IO.File]::WriteAllText($referenceConfig, 'updated after reference capture')
        Click 'Calculate SHA-256'
        $null = Wait-Until 'the source changed after capturing the inventory' {
            (Get-NativeTextLabels) -like '*Remote file metadata changed after the folder scan*'
        }
        if ((Find-Element ('Save folder reference' + [char]0x2026) $button -Visible) -or
            (Test-Path -LiteralPath $guiBaseline)) {
            throw 'A changed file must not publish a partially hashed reference'
        }
    } finally {
        [IO.File]::WriteAllBytes($referenceConfig, $originalBytes)
        [IO.File]::SetLastWriteTimeUtc($referenceConfig, $originalTime)
    }
    Click 'Calculate SHA-256'
    $null = Wait-Until 'the selected digests are ready to archive' { Find-Element '4 SHA-256 digests ready' }

    Click ('Save folder reference' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save folder reference'
    $null = Wait-Until 'cancel the first archive picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'the archive remains available after cancelling the picker' {
        Find-Element '4 SHA-256 digests ready'
    }
    Click ('Save folder reference' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save folder reference'
    Enter-OpenDialogPath $dialog $guiBaseline
    $null = Wait-Until 'publish the reference from Files' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the saved folder reference is ready' {
        (Get-NativeTextLabels) -like 'Saved folder reference to *known good from Files.w11folder'
    }

    $current = (Control @('open','--profile','deployment-ssh','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$current",'--timeout','15','src/trace.rs')
    $generation = (Control @('inspect','--pane',"$current")).connection_generation
    $batchPolicy = Join-Path $State 'multi-pane policy.json'
    $null = & $Cli save-sftp-folder-check-policy --path-prefix config.txt --require-matching-sha256 config.txt --output-file $batchPolicy
    if ($LASTEXITCODE -ne 0) { throw 'Could not save the batch policy' }
    $evidenceDirectory = Join-Path $State 'batch evidence'
    $null = [IO.Directory]::CreateDirectory($evidenceDirectory)
    $missingPane = 900001
    $batchArgs = @('check-sftp-deployments','--reference-file',$guiBaseline,'--policy',$batchPolicy,
        '--current-root',$root,'--current-pane',"$missingPane",'--current-pane',"$before",
        '--current-pane',"${current}:$generation",'--report-directory',$evidenceDirectory,'--timeout','15')
    $batch = & $Cli --pid $app.Id @batchArgs | ConvertFrom-Json
    $targets = $batch.result.targets
    if ($LASTEXITCODE -ne 2 -or !$batch.ok -or $batch.result.status -cne 'exceeded' -or
        ($targets.pane -join ',') -cne "$missingPane,$before,$current" -or
        !$targets[0].error -or $null -ne $targets[0].check -or
        $targets[1].current.ssh_destination -cne $sourceEndpoint -or $targets[1].check.status -cne 'passed' -or
        $targets[1].check.required_sha256.matched -ne 1 -or
        $targets[2].current.connection_generation -ne $generation -or $targets[2].check.status -cne 'exceeded' -or
        $targets[2].check.required_sha256.mismatched -ne 1) {
        throw "The batch should preserve order, continue past the missing pane, and report each outcome: $($batch | ConvertTo-Json -Depth 10 -Compress)"
    }
    foreach ($row in $targets[1..2]) {
        if (![IO.File]::Exists($row.report_path) -or [IO.Path]::GetFileName($row.report_path) -cne "pane-$($row.pane).json") {
            throw 'Each captured pane should have its own evidence file'
        }
        $expectedExit = if ($row.check.status -ceq 'passed') { 0 } else { 2 }
        $replay = & $Cli check-sftp-folder-comparison $row.report_path | ConvertFrom-Json
        if ($LASTEXITCODE -ne $expectedExit -or $replay.status -cne $row.check.status) {
            throw 'Each batch report should replay its recorded policy'
        }
    }
    if (Test-Path -LiteralPath (Join-Path $evidenceDirectory "pane-$missingPane.json")) {
        throw 'The missing pane must not publish evidence'
    }
    $collision = & $Cli --pid $app.Id @batchArgs | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $collision.ok -or $collision.error -cnotlike '*already exists*') {
        throw 'A batch should reject an existing evidence destination before scanning'
    }
    $staleGeneration = $generation + 1
    $stale = & $Cli --pid $app.Id check-sftp-deployments --reference-file $guiBaseline --policy $batchPolicy --current-root $root --current-pane "${current}:$staleGeneration" --timeout 15 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or !$stale.ok -or $stale.result.status -cne 'inconclusive' -or
        $stale.result.targets[0].error -cnotlike '*connection changed*') {
        throw 'The batch must reject a stale pane generation without reading that connection'
    }
    $metadataPolicy = Join-Path $State 'matching batch policy.json'
    $null = & $Cli save-sftp-folder-check-policy --path-prefix plain.txt --output-file $metadataPolicy
    if ($LASTEXITCODE -ne 0) { throw 'Could not save the matching batch policy' }
    $passArgs = @('check-sftp-deployments','--reference-file',$guiBaseline,'--policy',$metadataPolicy,
        '--current-root',$root,'--current-pane',"$before",'--current-pane',"$current",'--timeout','15')
    $bundle = Join-Path $State 'passing deployment.zip'
    $passed = & $Cli --pid $app.Id @passArgs --evidence-bundle $bundle | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$passed.ok -or $passed.result.status -cne 'passed' -or
        ($passed.result.targets.check.status -join ',') -cne 'passed,passed') {
        throw 'A batch of matching panes should pass'
    }
    $repeated = & $Cli --pid $app.Id @passArgs --current-pane "$before" | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $repeated.ok -or $repeated.error -cnotlike '*only be selected once*') {
        throw 'The batch must reject duplicate panes before scanning'
    }
    $null = Control @('close-pane','--pane',"$before")
    $null = Wait-Until 'the original baseline pane has closed' {
        -not ((Control @('list')).sessions | Where-Object id -eq $before)
    }
    $comparison = @('compare-sftp-folders','--reference-file',$guiBaseline,'--current-pane',"$current",
        '--current-root',$root,'--current-connection-generation',"$generation")
    $captured = Control ($comparison + @('--output-file',$reportPath))
    if ($captured.sha256_checks -ne 2 -or $captured.reference.ssh_destination -cnotlike "$sourceEndpoint *" -or
        $captured.current.pane -ne $current -or (-not $captured.reference.saved_unix_seconds)) {
        throw 'The capture should identify the saved reference and the live deployment'
    }
    $report = [IO.File]::ReadAllText($reportPath) | ConvertFrom-Json
    if ($report.reference.saved_source.endpoint -cnotlike "$sourceEndpoint *" -or $report.counts.metadata_changed -ne 0 -or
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

    $deployment = $profiles.'deployment-ssh'
    $destination = "$($deployment.user)@$($deployment.host):$($deployment.port)"
    $liveCheck = @('check-sftp-deployment','--reference-file',$guiBaseline,'--current-pane',"$current",
        '--current-root',$root,'--current-connection-generation',"$generation",'--timeout','15')
    foreach ($expected in @(
        @{Path='keep.txt'; Status='passed'; Digest='match'; ExitCode=0},
        @{Path='config.txt'; Status='exceeded'; Digest='mismatch'; ExitCode=2},
        @{Path='plain.txt'; Status='inconclusive'; Digest='missing'; ExitCode=1}
    )) {
        $policy = Join-Path $State "$($expected.Status) policy.json"
        $null = & $Cli save-sftp-folder-check-policy --path-prefix $expected.Path --require-matching-sha256 $expected.Path --current-destination $destination --output-file $policy
        if ($LASTEXITCODE -ne 0) { throw 'Could not save a fixture deployment policy' }
        $inputs = $liveCheck + @('--policy',$policy)
        $evidence = Join-Path $State 'live checked deployment.json'
        if ($expected.Status -ceq 'passed') { $inputs += @('--report-file',$evidence) }
        $live = & $Cli --pid $app.Id @inputs | ConvertFrom-Json
        $exitCode = $LASTEXITCODE
        $digest = $live.result.check.required_sha256.PSObject.Properties[$expected.Path].Value
        if (!$live.ok -or $exitCode -ne $expected.ExitCode -or $live.result.check.status -cne $expected.Status -or
            $digest -cne $expected.Digest -or $live.result.current.connection_generation -ne $generation) {
            throw "Unexpected live check result for $($expected.Path): $($live | ConvertTo-Json -Depth 8 -Compress)"
        }
        if ($expected.Status -ceq 'passed') {
            $document = [IO.File]::ReadAllText($evidence) | ConvertFrom-Json
            if ($document.schema_version -ne 3 -or $document.deployment_policy.name -cne 'passed policy.json' -or
                ($document.deployment_policy.criteria.require_matching_sha256 -join ',') -cne 'keep.txt' -or
                ($document.inventory_scope.path_prefixes -join ',') -cne 'keep.txt' -or
                $document.counts.reference_only -ne 0 -or @($document.file_verifications).Count -ne 1 -or
                $document.file_verifications[0].path -cne 'keep.txt') {
                throw 'Evidence should only include metadata and hashes from the scanned policy scope'
            }
            $offline = & $Cli check-sftp-folder-comparison $evidence | ConvertFrom-Json
            if ($LASTEXITCODE -ne 0 -or $offline.status -cne $live.result.check.status -or
                $offline.required_sha256.'keep.txt' -cne 'match') {
                throw 'The saved evidence should replay the live check result'
            }
            $duplicate = & $Cli --pid $app.Id @inputs | ConvertFrom-Json
            if ($LASTEXITCODE -ne 1 -or $duplicate.ok -or $duplicate.error -cnotlike '*destination already exists*') {
                throw 'A live deployment check should refuse to replace evidence'
            }
        } elseif ($null -ne $live.result.report_path) {
            throw 'A report path should be returned only when requested'
        }
    }
    $listing = [IO.File]::ReadAllText((Join-Path $State 'deployment-listing-trace'))
    [IO.File]::WriteAllText($listing, '')
    $scopedEvidence = Join-Path $State 'nested deployment scope.json'
    $nestedPolicy = Join-Path $State 'nested deployment policy.json'
    $null = & $Cli save-sftp-folder-check-policy --path-prefix nested/kept --exclude-path-prefix nested/kept/generated --output-file $nestedPolicy
    if ($LASTEXITCODE -ne 0) { throw 'Could not save the nested deployment policy' }
    $nested = & $Cli --pid $app.Id @liveCheck --policy $nestedPolicy --report-file $scopedEvidence | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$nested.ok -or !$nested.result.check.scope_covered) {
        throw 'The scoped deployment should pass'
    }
    $opens = @([IO.File]::ReadAllLines($listing) | Where-Object { $_ -clike 'OPENDIR *' })
    if (($opens -join '|') -cne "OPENDIR $root|OPENDIR $root/nested|OPENDIR $root/nested/kept") {
        throw "The scan should open only included directories and their ancestors: $opens"
    }
    $narrower = & $Cli check-sftp-folder-comparison $scopedEvidence --path-prefix nested/kept/sample.txt | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$narrower.scope_covered -or $narrower.status -cne 'passed') {
        throw 'Saved scoped evidence should cover a narrower request'
    }
    $broader = & $Cli check-sftp-folder-comparison $scopedEvidence --path-prefix nested/kept | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $broader.scope_covered -or $broader.status -cne 'inconclusive') {
        throw 'Saved scoped evidence should show that excluded directories were not checked'
    }
    Wait-Focus $current

    Run-Palette 'Open files here'
    Invoke-SftpFolderAction ('Open saved folder reference' + [char]0x2026) -Comparison
    $dialog = Wait-OwnedDialog 'Open saved folder reference'
    Enter-OpenDialogPath $dialog $guiBaseline
    $null = Wait-Until 'choose the baseline' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'saved reference in the drawer' { Find-Element "Saved folder reference  $root" }
    Invoke-SftpFolderAction ('Check deployment policy' + [char]0x2026) -Comparison
    $null = Wait-Until 'review shows the saved baseline and verified current folder' {
        (Find-Element "Saved baseline  $root") -and
            (Find-Element "Current folder  $destination $([char]0xb7) $root")
    }
    $runCheck = Find-Element 'Run check' $button
    if ($runCheck.Current.IsEnabled) { throw 'A deployment check needs a reviewed policy' }
    Click ('Choose policy' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open folder check policy'
    Enter-OpenDialogPath $dialog (Join-Path $State 'exceeded policy.json')
    $null = Wait-Until 'choose the saved deployment policy' { [FixtureDialog]::ClickButton($dialog, 1) }
    Click ('Edit policy' + [char]0x2026)
    if ((Policy-Field 'Included paths').Current.Value -cne 'config.txt') {
        throw 'The editor should load the reviewed policy'
    }
    (Policy-Field 'Changed path limit').SetValue('1')
    (Policy-Field 'Included paths').SetValue("config.txt`r`nnested/kept")
    (Policy-Field 'Excluded paths').SetValue('nested/kept/generated')
    (Policy-Field 'Required SHA-256 paths').SetValue('keep.txt')
    Click ('Save policy as' + [char]0x2026)
    $null = Wait-Until 'a digest path outside the selected scope cannot be saved' {
        (Get-NativeTextLabels) -like '*Required SHA-256 path*keep.txt*falls outside the selected scope*'
    }
    (Policy-Field 'Required SHA-256 paths').SetValue('config.txt')
    Click 'Use displayed sources'
    $editedPolicy = Join-Path $State 'edited deployment policy.json'
    Click ('Save policy as' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save folder check policy'
    Enter-OpenDialogPath $dialog $editedPolicy
    $null = Wait-Until 'write the edited policy as a new file' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the saved policy is ready for the live check' {
        (Get-NativeTextLabels) -like 'Policy  edited deployment policy.json'
    }
    $edited = [IO.File]::ReadAllText($editedPolicy) | ConvertFrom-Json
    if ($edited.criteria.max_changed_paths -ne 1 -or
        ($edited.criteria.path_prefixes -join ',') -cne 'config.txt,nested/kept' -or
        ($edited.criteria.exclude_path_prefixes -join ',') -cne 'nested/kept/generated' -or
        ($edited.criteria.require_matching_sha256 -join ',') -cne 'config.txt' -or
        $edited.criteria.reference.root -cne $root -or $edited.criteria.reference.destination -cnotlike "$sourceEndpoint *" -or
        $edited.criteria.current.root -cne $root -or $edited.criteria.current.destination -cne $destination) {
        throw 'The policy should preserve the edited scope, digest and source expectations'
    }
    Click ('Edit policy' + [char]0x2026)
    if (((Policy-Field 'Included paths').Current.Value -split '[\r\n]+' -join ',') -cne 'config.txt,nested/kept') {
        throw 'The editor should retain multiline fields when reopening a saved policy'
    }
    Click 'Back'
    Click 'Run check'
    $null = Wait-Until 'the live check reports the changed deployment' {
        (Get-NativeTextLabels) -like 'Policy exceeded*edited deployment policy.json'
    }
    Click 'Show policy findings'
    $null = Wait-Until 'the live result identifies the mismatched digest' {
        (Get-NativeTextLabels) -like 'SHA-256 differs*config.txt'
    }
    Click 'Back to folder comparison'
    $uiEvidence = Join-Path $State 'native checked deployment.json'
    Click ('Save deployment evidence' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save folder comparison as JSON'
    Enter-OpenDialogPath $dialog $uiEvidence
    $null = Wait-Until 'write the native deployment evidence' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the native evidence has been saved' {
        (Get-NativeTextLabels) -like 'Saved deployment evidence to *native checked deployment.json'
    }
    [IO.File]::Delete($editedPolicy)
    $checked = & $Cli check-sftp-folder-comparison $uiEvidence | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$checked.scope_covered -or $checked.required_sha256.'config.txt' -cne 'mismatch' -or
        ($checked.report_inventory_scope.path_prefixes -join ',') -cne 'config.txt,nested/kept' -or
        $checked.criteria.max_changed_paths -ne 1 -or
        $checked.current.ssh_destination -cne $destination) {
        throw 'The saved native result should replay with the same scope, destination, and digest outcome'
    }
    Select-NativeComboItem 'Folder comparison filter' 'SHA-256: Contents differ' -Close
    $null = Wait-Until 'one checked file differs' { Find-Element '1 paired file' }
    Click ('Analyze page' + [char]0x2026)
    $page = Read-AnalysisField 'Diagnostic text preview'
    if (!$page.Contains('config.txt') -or !$page.Contains('different contents') -or $page.Contains($destination)) {
        throw "Unexpected live deployment evidence: $page"
    }
    Click 'Use as evidence'
    $null = Wait-Until 'the check is staged locally' { (Read-AnalysisField 'OpenRouter request preview').Contains('config.txt') }
    Click 'Go back in active view'
    $null = Wait-Until 'Analysis returns to the filtered live check with the policy still loaded' {
        (Find-Element '1 paired file') -and ((Get-NativeTextLabels) -like 'Policy exceeded*edited deployment policy.json') -and
            (Find-Element ('Save deployment evidence' + [char]0x2026) $button)
    }
    Click 'Show policy findings'
    $reviewFindings = 'Analyze findings' + [char]0x2026
    $attach = 'Add to first question' + [char]0x2026
    Click $reviewFindings
    $null = Wait-Until 'offer the existing folder question' { Find-Element $attach $button }
    Click 'Back to folder comparison'
    Click 'Show policy findings'
    $null = Wait-Until 'leaving the findings retires the earlier destination' {
        (Find-Element $reviewFindings $button) -and !(Find-Element $attach $button)
    }
    Click $reviewFindings
    Click $attach
    $findings = Read-AnalysisField 'Diagnostic text preview'
    if (!$findings.Contains('Policy exceeded') -or !$findings.Contains('Limit 1') -or
        !$findings.Contains('SHA-256 differs') -or !$findings.Contains('config.txt') -or
        $findings.Contains($destination) -or $findings -match 'edited deployment policy|shell directory|127\.0\.0\.1|[a-fA-F0-9]{64}') {
        throw "Unexpected policy review: $findings"
    }
    Click 'Use as evidence'
    $null = Wait-Until 'the policy findings are staged as a separate unsent attachment' {
        (Find-Element 'Remove diagnostic text' $button) -and !(Find-Element 'Send reviewed request' $button) -and
            (Read-AnalysisField 'OpenRouter request preview').Contains('Policy exceeded')
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back reopens policy findings' {
        (Find-Element 'Back to folder comparison' $button) -and ((Get-NativeTextLabels) -like 'SHA-256 differs*config.txt')
    }
    Click 'Close deployment check'
    $null = Wait-Until 'close the live policy result' { !(Find-Element 'Close deployment check' $button) }
    $null = Control @('focus-pane','--pane',"$current")
    Wait-Focus $current
    Run-PaletteAfterDialog ('Open saved folder comparison' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open saved folder comparison'
    Enter-OpenDialogPath $dialog $uiEvidence
    $null = Wait-Until 'reopen self-contained deployment evidence' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the viewer automatically applies the recorded policy' {
        (Get-NativeTextLabels) -like 'Policy exceeded*edited deployment policy.json'
    }
    Click 'Close saved report'
    $null = Wait-Until 'close the recorded policy result' { !(Find-Element 'Close saved report' $button) }
    Wait-Focus $current
    Invoke-SftpFolderAction ('Compare folder with reference' + [char]0x2026) -Comparison
    $null = Wait-Until 'verification is available for the saved reference' {
        Find-Element 'Verify paired files that have a saved SHA-256 digest.'
    }
    Select-NativeComboItem 'Folder comparison filter' 'Files with matching metadata' -Close
    $null = Wait-Until 'matching metadata includes the file without a digest' {
        (Get-NativeTextLabels) -like '*plain.txt*'
    }
    if (Find-Element 'Verify saved SHA-256 of plain.txt' $button) {
        throw 'A file without a saved digest should have no verification action'
    }
    Click 'Verify saved SHA-256 of config.txt'
    if (Find-Element 'Compare text' $button) {
        throw 'A saved digest cannot supply reference text'
    }
    Click 'Verify saved SHA-256'
    $null = Wait-Until 'the GUI detects the same-metadata content change' { Find-Element 'File contents differ' }
    Click 'Back to comparison'
    Click ('Verify files on this page' + [char]0x2026)
    Click 'Start page verification'
    $null = Wait-Until 'the saved batch verifies the two files with digests' {
        (Find-Element 'Page verification complete') -and (Find-Element 'Processed 2 of 2 files')
    }
    Click 'Back to comparison'
    Select-NativeComboItem 'Folder comparison filter' 'SHA-256: Contents differ' -Close
    $null = Wait-Until 'the comparison can filter by the saved verification result' {
        (Find-Element 'Verify saved SHA-256 of config.txt' $button) -and
            !(Find-Element 'Verify saved SHA-256 of keep.txt' $button)
    }

    $guiReport = Join-Path $State 'GUI digest report.json'
    Click ('Save comparison as JSON' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save folder comparison as JSON'
    Enter-OpenDialogPath $dialog $guiReport
    $null = Wait-Until 'save both GUI digest checks' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the GUI published the report' {
        (Get-NativeTextLabels) -like 'Saved folder comparison to *GUI digest report.json'
    }
    $guiCheck = & $Cli check-sftp-folder-comparison $guiReport --path-prefix config.txt --max-changed-paths 1 --require-matching-sha256 config.txt | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or $guiCheck.required_sha256.'config.txt' -cne 'mismatch') {
        throw 'The exported GUI report should retain the digest comparison'
    }

    $deployedConfig = [IO.File]::ReadAllText((Join-Path $State 'deployed-config'))
    [IO.File]::WriteAllText($deployedConfig, 'updated after the scan')
    Click 'Verify saved SHA-256 of config.txt'
    Click 'Verify saved SHA-256'
    $null = Wait-Until 'the GUI rejects metadata changed after the scan' {
        (Get-NativeTextLabels) -like '*Remote file metadata changed after the folder scan*'
    }

    # Both standalone launch paths open without terminal tabs. Their outer
    # dialog must survive the trip to Analysis, including the comparison side.
    $copy = Join-Path $State 'second deployment.zip'
    [IO.File]::Copy($bundle, $copy)
    foreach ($paired in @($false, $true)) {
        Close-FixtureApp $app
        $app = $null
        $launch = @('--profiles',('"' + $profilePath + '"'),'--open-deployment-evidence',('"' + $bundle + '"'))
        if ($paired) { $launch += @('--compare-with',('"' + $copy + '"')) }
        $app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State "offline-$paired.log")
        $window = Wait-InputWindow
        if ($paired) {
            $toggle = Wait-Until 'matching pair loaded' {
                Find-Element 'Changes only' ([System.Windows.Automation.ControlType]::CheckBox)
            }
            $toggle.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
            $open = "Open after deployment report for pane $current"
            $back = 'Back to deployment comparison'
        } else {
            $open = "Open deployment report for pane $current"
            $back = 'Back to deployment evidence'
        }
        Click $open
        Select-NativeComboItem 'Folder comparison filter' 'Files with matching metadata' -Close
        $null = Wait-Until 'the scoped archive contains plain.txt' {
            (Get-NativeTextLabels) -like 'Matching metadata*plain.txt*'
        }
        Click ('Analyze page' + [char]0x2026)
        $page = Read-AnalysisField 'Diagnostic text preview'
        if (!$page.Contains('plain.txt') -or $page.Contains($destination) -or @((Control @('list')).sessions).Count) {
            throw "Unexpected standalone review: $page"
        }
        Click 'Go back in active view'
        $null = Wait-Until 'Analysis restores the selected archived host and filter' {
            (Find-Element $back $button) -and ((Get-NativeTextLabels) -like 'Matching metadata*plain.txt*') -and
                ((Get-NativeTextLabels) -like "Current folder  $destination*")
        }
        Click $back
        $null = Wait-Until 'return to the saved run with its display options intact' { Find-Element $open $button }
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    if ($app) { Close-FixtureApp $app }
}
