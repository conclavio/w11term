[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$setup = Join-Path $State 'staging rollout.json'
$launch = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '95','--rows','32')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru `
    -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $initial = (Control @('list')).sessions | Where-Object active
    $owner = "$($initial.window_id)"
    $foreground = [FixtureMessages]::GetForegroundWindow()
    $command = @('open-ssh-group-health-rollout-setup','--window',$owner,'--setup',$setup)

    $originalCatalog = [IO.File]::ReadAllText($profiles)
    $edited = $originalCatalog | ConvertFrom-Json
    $edited.profiles.PSObject.Properties.Remove('East')
    [IO.File]::WriteAllText($profiles, ($edited | ConvertTo-Json -Depth 20))
    $preview = Control ($command + @('--dry-run'))
    if (!$preview.dry_run -or $preview.launchable -or $preview.name -cne 'CLI rollout fixture' -or
        $preview.policy.name -cne 'Fixture load policy' -or $preview.policy.limits.load_increase_thousandths -ne 125 -or
        $preview.hosts.Count -ne 2 -or ($preview.hosts[0].candidates -join ',') -cne 'West,West backup' -or
        $preview.hosts[0].profile -or $preview.hosts[1].profile -or $preview.hosts[1].candidates.Count -ne 0) {
        throw "The dry run did not report the ambiguous and missing profiles: $($preview | ConvertTo-Json -Depth 8 -Compress)"
    }
    [IO.File]::WriteAllText($profiles, $originalCatalog)
    $unresolved = & $Cli --pid $app.Id @command | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $unresolved.ok -or
        $unresolved.error -notlike '*Choose one SSH profile for test@*') {
        throw 'Launching with ambiguous profiles must fail'
    }
    $invalid = & $Cli --pid $app.Id @command --profile West --profile 'West backup' | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $invalid.ok -or
        $invalid.error -notlike '*Specify only one SSH profile for test@*') {
        throw 'Conflicting explicit profiles must fail'
    }
    $resolved = Control ($command + @('--profile','West backup','--dry-run'))
    $before = (Control @('list-ssh-groups')).windows | Where-Object window_id -eq $owner
    if (!$resolved.launchable -or ($resolved.hosts.profile -join ',') -cne 'West backup,East' -or
        $before.groups.Count -ne 0 -or @((Control @('list')).sessions).Count -ne 1) {
        throw 'Review or a rejected launch opened sessions, or the resolved preview chose the wrong profiles'
    }

    $opened = Control ($command + @('--profile','West backup'))
    if ($opened.window_id -ne $owner -or !$opened.tab_id -or
        ($opened.members.profile -join ',') -cne 'West backup,East' -or
        ($opened.members.endpoint -join ',') -cne ($resolved.hosts.endpoint -join ',') -or
        @($opened.members | Where-Object { !$_.pane_id -or !$_.tab_id }).Count -or
        @($opened.members.pane_id | Sort-Object -Unique).Count -ne 2) {
        throw 'Launch did not return the matched addresses and pane IDs in setup order'
    }
    foreach ($entry in $opened.members) {
        $null = Control @('wait-ssh-connected','--pane',"$($entry.pane_id)",'--timeout','15')
    }
    $roster = (Control @('get-ssh-group-roster','--window',$owner,'--tab',"$($opened.tab_id)")).roster
    if ($roster.scope -cne 'group' -or $roster.counts.checked_shown -ne 2 -or
        ($roster.hosts.pane_id -join ',') -cne ($opened.members.pane_id -join ',') -or
        ((Control @('list')).sessions | Where-Object active).id -ne $initial.id -or
        [FixtureMessages]::GetForegroundWindow() -ne $foreground) {
        throw 'The CLI changed focus or returned a different roster from the group it opened'
    }
    $tab = Wait-Until 'the open rollout group tab' {
        Find-Element $roster.label ([System.Windows.Automation.ControlType]::TabItem)
    }
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $dot = [char]0xb7
    $null = Wait-Until 'the group shows the attached baseline and policy after manual selection' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like "Rollout baseline $dot CLI rollout fixture*2 of 2 hosts sampled") -and
            ($labels -contains "Rollout policy $dot Fixture load policy")
    }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
