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
    Click "Review findings for $eastLabel"
    $null = Wait-Until 'a bounded mismatch report with no saved evidence' {
        (Find-Element 'Showing the first 64 findings.') -and
            (Find-Element "SHA-256 differs$($dot)verify.txt") -and !(Find-Element 'Open saved evidence' $button)
    }
    $reads = (Get-DeploymentTrace) -join '|'
    Click $analyze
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
    Click 'Go back in active view'
    $null = Wait-Until 'return from editable copy to the second host' {
        (Find-Element $westLabel) -and (Find-Element "SHA-256 matches$($dot)verify.txt") -and (Find-Element $analyze $button)
    }
    if (((Get-DeploymentTrace) -join '|') -cne $reads) { throw 'Analysis re-read deployment data' }
} catch {
    throw "$($_.Exception.Message) at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
