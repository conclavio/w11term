[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = $State
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$ellipsis = [char]0x2026
$dot = ' ' + [char]0xb7 + ' '
$analyze = "Analyze findings$ellipsis"
$preview = 'Diagnostic text preview'
$request = 'OpenRouter request preview'
$launch = @('--profiles',('"' + $profiles + '"'),'--demo','--cols','100','--rows','34')

# Group readiness requires an interactive shell prompt on each loopback host.
$traces = @{}
foreach ($name in 'West','East') {
    $traces[$name] = [IO.File]::ReadAllText((Join-Path $State $name))
    $root = Split-Path -Parent $traces[$name]
    $prompt = "$([char]27)]133;A$([char]7)ready$ $([char]27)]133;B$([char]7)"
    [IO.File]::WriteAllText((Join-Path $root 'copy-history.vt'), $prompt)
}

function Get-DeploymentTrace {
    foreach ($name in 'West','East') {
        $trace = [IO.File]::ReadAllText($traces[$name])
        if (!$trace.Contains('verify.txt')) { throw "Missing SFTP reads on $name" }
        $trace
    }
}

function Save-TestEvidence([string]$Path) {
    $argsForCheck = @('check-sftp-deployments','--settings',$settings,'--window',$owner,
        '--tab',"$($opened.tab_id)",'--evidence-bundle',$Path)
    $result = & $Cli --pid $app.Id @argsForCheck | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$result.ok -or $result.result.evidence_bundle -cne $Path) {
        throw "Could not capture deployment evidence in $Path"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $owner = "$(((Control @('list')).sessions | Where-Object active).window_id)"
    $opened = Control @('open-ssh-group','--window',$owner,'--name','Private fleet')
    $group = (Control @('wait-ssh-group-ready','--window',$owner,'--tab',"$($opened.tab_id)",'--timeout','15')).roster
    $west = $group.hosts | Where-Object name -eq 'West'
    $east = $group.hosts | Where-Object name -eq 'East'
    $baseline = Join-Path $State 'private baseline.w11folder'
    $policy = Join-Path $State 'private policy.json'
    $settings = Join-Path $State 'private settings.json'
    $null = Control @('save-sftp-folder-reference','--pane',"$($west.pane_id)",'--root','/deployment',
        '--verify-sha256','verify.txt','--output-file',$baseline)
    $null = & $Cli save-sftp-folder-check-policy --current-destination $west.address --require-matching-sha256 verify.txt --output-file $policy
    if ($LASTEXITCODE) { throw 'Cannot save deployment policy' }
    $null = & $Cli save-sftp-deployment-settings --reference-file $baseline --policy $policy --current-root /deployment --timeout 30 --output-file $settings
    if ($LASTEXITCODE) { throw 'Cannot save deployment settings' }
    $before = Join-Path $State 'private before.zip'
    $after = Join-Path $State 'private after.zip'
    $pair = Join-Path $State 'private comparison.w11deployment'
    Save-TestEvidence $before

    $tab = Wait-Until 'roster tab' { Find-Element $group.label ([System.Windows.Automation.ControlType]::TabItem) }
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Invoke-Button (Get-NativeMenuAction 'Roster actions' "Check deployments$ellipsis")
    Invoke-Button (Get-NativeMenuAction 'Deployment settings' "Load settings$ellipsis")
    $dialog = Wait-OwnedDialog 'Open deployment check settings'
    Enter-OpenDialogPath $dialog $settings
    $null = Wait-Until 'accept settings' { [FixtureDialog]::ClickButton($dialog, 1) }
    Click 'Run deployment check'
    $eastLabel = "East$dot$($east.address)$($dot)Pane $($east.pane_id)"
    $westLabel = "West$dot$($west.address)$($dot)Pane $($west.pane_id)"
    $null = Wait-Until 'the anonymous numbers match the order of the completed results' {
        (Find-Element "Host 1$($dot)Changed paths  0") -and (Find-Element "Review findings for $eastLabel" $button)
    }
    $reads = (Get-DeploymentTrace) -join '|'
    Click "Analyze results$ellipsis"
    $copy = Read-AnalysisField $preview
    if (!$copy.Contains('1 passed') -or !$copy.Contains('1 exceeded policy') -or
        !$copy.Contains("Host 1$($dot)Passed") -or !$copy.Contains("Host 2$($dot)Policy exceeded") -or
        !$copy.Contains("Host 1$($dot)SHA-256 matches") -or !$copy.Contains("Host 2$($dot)SHA-256 differs") -or
        !$copy.Contains('First 64 findings only') -or $copy -match '127\.0\.0\.1|Private|East|West|/deployment|extra-65|[0-9a-f]{64}') {
        throw "Unexpected deployment summary '$copy'"
    }
    Set-Field $preview 'Reviewed group result'
    Click 'Use as evidence'
    if (!(Read-AnalysisField $request).EndsWith('Reviewed group result')) { throw 'Lost the edited group result' }
    Click 'Go back in active view'
    $null = Wait-Until 'restore the exact group results' {
        (Find-Element 'Deployment policy exceeded') -and (Find-Element "Analyze results$ellipsis" $button)
    }
    Click "Review findings for $eastLabel"
    $null = Wait-Until 'a bounded mismatch report with no saved evidence' {
        (Find-Element 'Showing the first 64 findings.') -and
            (Find-Element "SHA-256 differs$($dot)verify.txt") -and !(Find-Element 'Open saved evidence' $button)
    }
    Click $analyze
    Click "New analysis$ellipsis"
    $copy = Read-AnalysisField $preview
    if (!$copy.Contains('Policy exceeded') -or !$copy.Contains('First 64 findings shown. Additional findings omitted.') -or
        !$copy.Contains('Current SSH destination differs from policy (values omitted)') -or
        !$copy.Contains('SHA-256 differs' + $dot + '"verify.txt"') -or
        $copy -match '127\.0\.0\.1|Private|East|West|/deployment|extra-65|SHA-256 matches|[0-9a-f]{64}') {
        throw "Wrong single-host excerpt '$copy'"
    }
    Set-Field $preview 'Reviewed mismatch'
    Click 'Use as evidence'
    $draft = Read-AnalysisField $request
    if (!$draft.EndsWith('Reviewed mismatch') -or $draft.Contains('verify.txt') -or
        (Find-Element 'Send reviewed request' $button)) { throw "Unexpected draft '$draft'" }
    Click 'Go back in active view'
    $null = Wait-Until 'original findings after staging' {
        (Find-Element $eastLabel) -and (Find-Element 'Showing the first 64 findings.')
    }
    Click 'Back to deployment results'
    Click "Review findings for $westLabel"
    Click $analyze
    Click "Add to first question$ellipsis"
    $copy = Read-AnalysisField $preview
    if (!$copy.Contains('Passed') -or !$copy.Contains('SHA-256 matches' + $dot + '"verify.txt"') -or
        $copy -match '127\.0\.0\.1|Private|West|East|/deployment|extra-|omitted|SHA-256 differs') {
        throw "Wrong second host excerpt '$copy'"
    }
    Click 'Use as evidence'
    $null = Wait-Until 'the existing question includes the second host' {
        (Find-Element 'Remove diagnostic text' $button) -and (Read-AnalysisField $request).Contains('SHA-256 matches')
    }
    Click 'Remove diagnostic text'
    $null = Wait-Until 'remove the second host without replacing the draft' { (Read-AnalysisField $request) -ceq $draft }
    Click 'Go back in active view'
    $null = Wait-Until 'return to the second host after editing the question' {
        (Find-Element $westLabel) -and (Find-Element "SHA-256 matches$($dot)verify.txt") -and (Find-Element $analyze $button)
    }
    if (((Get-DeploymentTrace) -join '|') -cne $reads) { throw 'Analysis re-read deployment data' }

    # Change only the West fixture. The existing review remains frozen until
    # an explicit second deployment check finds the same mismatch on both.
    $westRoot = Split-Path -Parent $traces['West']
    [IO.File]::WriteAllText((Join-Path $westRoot 'deployment/verify.txt'), 'updated on West')
    Click 'Back to deployment results'
    Click 'Run deployment check'
    $null = Wait-Until 'West also fails the second check' {
        (Find-Element "$westLabel$($dot)Policy exceeded") -and (Find-Element "Analyze results$ellipsis" $button)
    }
    $updatedReads = (Get-DeploymentTrace) -join '|'
    if ($updatedReads -ceq $reads) { throw 'The explicit check did not read the files' }
    Click "Analyze results$ellipsis"
    Click "Add to first question$ellipsis"
    $groupCopy = Read-AnalysisField $preview
    if (!$groupCopy.Contains('2 exceeded policy') -or !$groupCopy.Contains("Hosts 1, 2$($dot)SHA-256 differs") -or
        [regex]::Matches($groupCopy, 'SHA-256 differs').Count -ne 1 -or $groupCopy.Contains('SHA-256 matches')) {
        throw "The repeated finding was lost or duplicated '$groupCopy'"
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back from the editable summary restores the second run' {
        (Find-Element "$westLabel$($dot)Policy exceeded") -and (Find-Element "Analyze results$ellipsis" $button)
    }
    if (((Get-DeploymentTrace) -join '|') -cne $updatedReads) { throw 'Returning to the second run re-read files' }
    Save-TestEvidence $after
    $packed = & $Cli compare-sftp-deployment-evidence $before $after --format archive --output-file $pair --require-no-regressions | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$packed.ok -or $packed.result.path -cne $pair) { throw 'Expected a regression' }

    # Review the archived comparison with no connected sessions or original file.
    Close-FixtureApp $app
    $app = $null
    $openPair = @('--profiles',('"' + $profiles + '"'),'--open-deployment-comparison',('"' + $pair + '"'))
    $app = Start-Process -FilePath $Gui -ArgumentList $openPair -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'comparison.log')
    $window = Wait-InputWindow
    $compare = "Analyze comparison$ellipsis"
    $null = Wait-Until 'regression in the standalone viewer' {
        (Find-Element "Regressed$dot$($west.address)") -and (Find-Element $compare $button)
    }
    [IO.File]::WriteAllText($pair, 'archive replaced')
    Click $compare
    $copy = Read-AnalysisField $preview
    if (!$copy.Contains("Regression gate  Regressed$($dot)Verified pairs  2$($dot)Regressions  1") -or
        !$copy.Contains('Changes only') -or $copy -notmatch 'Target [12] . Regressed' -or
        !$copy.Contains("Before$($dot)Passed$($dot)Changed paths 0") -or
        !$copy.Contains("After$($dot)Policy exceeded") -or !$copy.Contains('Report verified') -or
        $copy -match 'Unchanged|127\.0\.0\.1|Private|West|East|/deployment|verify.txt|pane|\.zip') {
        throw "Unexpected deployment comparison '$copy'"
    }
    Set-Field $preview 'Reviewed regression'
    Click 'Use as evidence'
    $draft = Read-AnalysisField $request
    if (!$draft.EndsWith('Reviewed regression') -or $draft.Contains('Regression gate')) { throw "Unexpected draft '$draft'" }
    Click 'Go back in active view'
    $changesOnly = Wait-Until 'return to the filtered comparison' {
        if ((Find-Element "Regressed$dot$($west.address)") -and !(Find-Element "Unchanged$dot$($east.address)")) {
            Find-Element 'Changes only' ([System.Windows.Automation.ControlType]::CheckBox) -Visible
        }
    }
    Click $compare
    $null = Wait-Until 'choose where to add the filtered results' { Find-Element "Add to first question$ellipsis" $button }
    $changesOnly.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'changing the filter retires the old choice' {
        (Find-Element "Unchanged$dot$($east.address)") -and !(Find-Element "Add to first question$ellipsis" $button)
    }
    Click $compare
    Click "Add to first question$ellipsis"
    $copy = Read-AnalysisField $preview
    if (!$copy.Contains('All targets') -or !$copy.Contains('Unchanged') -or !$copy.Contains('Regressed')) {
        throw "Expected both targets in '$copy'"
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back preserves the all-targets filter' { Find-Element "Unchanged$dot$($east.address)" }
    if (@((Control @('list')).sessions).Count) { throw 'Comparison review opened a terminal' }
    Click 'Close deployment comparison'
    if ((Read-AnalysisField $preview) -cne $copy) { throw 'Comparison review lost the pending edit' }

    # Start with the original ZIP. The saved summary can be reviewed on its
    # own and supplemented with a selected report after returning to the ZIP.
    Close-FixtureApp $app
    $app = $null
    $openZip = @('--profiles',('"' + $profiles + '"'),'--open-deployment-evidence',('"' + $before + '"'))
    $app = Start-Process -FilePath $Gui -ArgumentList $openZip -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'evidence.log')
    $window = Wait-InputWindow
    $summary = "Analyze deployment$ellipsis"
    $report = "Open deployment report for pane $($east.pane_id)"
    $null = Wait-Until 'saved targets in roster order' {
        (Find-Element "Target 1$dot$($west.address)$dot/deployment") -and
        (Find-Element "Target 2$dot$($east.address)$dot/deployment") -and (Find-Element $summary $button)
    }
    Click $summary
    $copy = Read-AnalysisField $preview
    if (!$copy.Contains("Saved SSH deployment$($dot)Policy exceeded") -or
        !$copy.Contains("1 passed$($dot)1 exceeded policy") -or
        !$copy.Contains("Target 1$($dot)Passed$($dot)Changed paths 0$($dot)Report verified") -or
        !$copy.Contains("Target 2$($dot)Policy exceeded") -or
        $copy -match '127\.0\.0\.1|Private|East|West|/deployment|verify.txt|extra-|pane|\.zip') {
        throw "Unexpected saved evidence '$copy'"
    }
    Set-Field $preview 'Reviewed saved deployment'
    Click 'Use as evidence'
    $overview = Read-AnalysisField $request
    if (!$overview.EndsWith('Reviewed saved deployment')) { throw 'Lost the edited overview' }
    Click 'Go back in active view'
    Click $summary
    $add = "Add to first question$ellipsis"
    $null = Wait-Until 'the ZIP can add to the same draft' { Find-Element $add $button }
    Click $report
    $null = Wait-Until 'opening the target clears the overview choices' {
        (Find-Element 'Show policy findings' $button) -and !(Find-Element $add $button)
    }
    Click 'Show policy findings'
    Click $analyze
    Click $add
    $detail = Read-AnalysisField $preview
    if (!$detail.Contains('SHA-256 differs') -or !$detail.Contains('verify.txt') -or $detail.Contains('Saved SSH deployment')) {
        throw "Expected the chosen report in '$detail'"
    }
    Click 'Use as evidence'
    $null = Wait-Until 'the selected report is the editable attachment' {
        $attached = Read-AnalysisField $request
        (Find-Element 'Remove diagnostic text' $button) -and $attached.Contains('verify.txt') -and
            !$attached.Contains('Reviewed saved deployment') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Edit original text'
    $null = Wait-Until 'the edited overview is intact beside the staged target report' {
        ((Read-AnalysisField $request) -ceq $overview) -and (Find-Element 'Remove diagnostic text' $button) -and
            (Find-Element 'Edit excerpt' $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Go back in active view'
    Click 'Back to deployment evidence'
    $null = Wait-Until 'return to the verified ZIP without a pending choice' {
        (Find-Element $summary $button) -and (Find-Element $report $button) -and !(Find-Element $add $button)
    }
    if (@((Control @('list')).sessions).Count) { throw 'Offline evidence review opened a terminal' }
} catch {
    throw "$($_.Exception.Message) at $($_.ScriptStackTrace)"
} finally {
    if ($app) { Close-FixtureApp $app }
}
