[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$env:W11TERM_GROUP_TRIAGE_PICKER_SMOKE_DIR = Join-Path $State 'picker'
$parent = Join-Path $env:W11TERM_GROUP_TRIAGE_PICKER_SMOKE_DIR 'selected-parent'
$null = [IO.Directory]::CreateDirectory($parent)
$commandTrace = [IO.File]::ReadAllText((Join-Path $State 'triage-command-path'))
$ellipsis = [char]0x2026
$dot = ' ' + [char]0xb7 + ' '
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Get-Roster { (Control (@('get-ssh-group-roster') + $scope)).roster }

function Open-TriageReview([string]$Leaf, [object[]]$Selected) {
    Invoke-NativeMenuAction 'Roster actions' "Collect Linux triage$ellipsis"
    $null = Wait-Until 'the review shows the checked and shown endpoints in roster order' {
        if (!(Find-Element 'Review Linux triage')) { return }
        $labels = @(Get-NativeTextLabels)
        $first = [Array]::IndexOf($labels, $Selected[0].address)
        $second = [Array]::IndexOf($labels, $Selected[1].address)
        $first -ge 0 -and $first -lt $second -and $labels -cnotcontains $witness.address
    }
    $field = Wait-Until 'the review offers a new Linux triage folder name' {
        Find-Element 'Triage output folder name' $edit
    }
    if ($field.GetCurrentPattern($value).Current.Value -cnotlike 'linux-triage*') {
        throw 'The triage output did not start with a fresh suggested folder name'
    }
    Click "Choose output parent$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose a parent folder for Linux triage'
    Select-DialogItem $dialog 'selected-parent'
    $null = Wait-Until 'the folder picker accepts the trial parent' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the picker closes' { !(Find-OwnedDialog 'Choose a parent folder for Linux triage') }
    $field = Wait-Until 'the output child can be named after choosing the parent' {
        $inputField = Find-Element 'Triage output folder name' $edit
        if ($inputField -and $inputField.Current.IsEnabled) { $inputField }
    }
    $field.GetCurrentPattern($value).SetValue($Leaf)
    $destination = Join-Path $parent $Leaf
    $suffix = '\' + $Leaf
    $observed = @{ Destination = '(missing)'; RunEnabled = '(button missing)' }
    try {
        $null = Wait-Until 'the review shows the chosen destination and enables Run' {
            $run = Find-Element 'Run triage' $button
            $runEnabled = $run -and $run.Current.IsEnabled
            $observed.RunEnabled = if ($run) { $runEnabled } else { '(button missing)' }
            $reported = Get-NativeTextLabels | Where-Object {
                $_ -and $_.EndsWith($suffix, [StringComparison]::OrdinalIgnoreCase) -and [IO.Path]::IsPathRooted($_)
            } | Select-Object -First 1
            $observed.Destination = if ($reported) { $reported } else { '(missing)' }
            # The Shell may expand the runner's short temporary path.
            $sameDestination = $reported -and [FixtureDialog]::SameDestination($destination, $reported)
            $sameDestination -and $runEnabled
        }
    } catch {
        throw "$($_.Exception.Message). Expected '$destination', displayed '$($observed.Destination)', Run enabled $($observed.RunEnabled)."
    }
    if ([IO.Directory]::Exists($destination) -or [IO.File]::Exists($commandTrace)) {
        throw 'Reviewing the triage targets opened a remote probe or published the destination'
    }
    $destination
}

$launch = @('--profiles',('"' + $profiles + '"'),'--profile','"Fleet West"','--tab','"Fleet East"',
    '--tab','Witness','--cols','110','--rows','32')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'the fleet fixture has a control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $sessions = @(Sessions)
    if ($sessions.Count -ne 3) { throw 'Expected three fixture SSH panes' }
    $generations = @{}
    foreach ($session in $sessions) {
        $link = Control @('wait-ssh-connected','--pane',"$($session.id)",'--timeout','15')
        $generations[$session.id] = $link.connection_generation
    }
    Run-Palette 'SSH host group'
    Click 'Select shown'
    $owner = (Control @('list-ssh-groups')).windows | Where-Object { $_.groups.Count -eq 1 }
    $scope = @('--window', "$($owner.window_id)", '--tab', "$($owner.groups[0].tab_id)")
    $activeTab = ((Control @('list-windows')).windows | Where-Object window_id -eq $owner.window_id).active_tab_title
    $filter = Wait-Until 'the SSH roster filter is available' { Find-Element 'Host filter' $edit -Visible }
    $filter.GetCurrentPattern($value).SetValue('Fleet')
    $roster = Wait-Until 'the checked witness is hidden and two hosts remain eligible' {
        $current = Get-Roster
        if ($current.counts.checked -eq 3 -and $current.counts.checked_shown -eq 2) { $current }
    }
    $witness = $roster.hosts | Where-Object name -ceq 'Witness'
    $selected = @($roster.hosts | Where-Object { $_.shown -and $_.checked })
    $refused = ($selected | Where-Object name -ceq 'Fleet East').pane_id
    $healthy = ($selected | Where-Object name -ceq 'Fleet West').pane_id
    if (!$witness.checked -or $witness.shown -or !$refused -or !$healthy) { throw 'The checked and shown fleet is incorrect' }

    $staleParent = Open-TriageReview 'stale-reviewed-child' $selected
    $null = Control @('send-text','--pane',"$refused",'--no-paste','--base64','BA==')
    $token = Wait-Until 'the reviewed SSH shell exits' { (Control @('events','--pane',"$refused")).restart_token }
    $null = Control @('restart','--pane',"$refused",'--exit-token',"$token")
    $newLink = Control @('wait-ssh-connected','--pane',"$refused",'--after-generation',"$($generations[$refused])",'--timeout','15')
    $generations[$refused] = $newLink.connection_generation
    Click 'Run triage'
    $null = Wait-Until 'the old review refuses to collect after a generation change' {
        Find-Element 'The checked hosts or their SSH connections changed. Return to the roster and review again.'
    }
    if ([IO.Directory]::Exists($staleParent) -or [IO.File]::Exists($commandTrace)) {
        throw 'A stale triage review opened a probe or published files'
    }
    Click 'Back to roster'
    $current = Get-Roster
    $selected = @($current.hosts | Where-Object { $_.shown -and $_.checked })
    if ($current.filter.query -cne 'Fleet' -or $current.counts.checked -ne 3 -or $selected.Count -ne 2) {
        throw 'The stale review changed the roster filter or checks'
    }

    $destination = Open-TriageReview 'reviewed fleet evidence' $selected
    Click 'Run triage'
    $summaryPath = Join-Path $destination 'summary.json'
    $null = Wait-Until 'the group triage saves one successful and one failed host' {
        (Find-Element "Partial${dot}1 of 2 reports collected") -and [IO.File]::Exists($summaryPath) -and
            (Find-Element 'Open saved batch' $button)
    }
    $saved = [IO.File]::ReadAllText($summaryPath) | ConvertFrom-Json
    if ($saved.kind -cne 'w11term-linux-triage-batch' -or $saved.outcome -cne 'partial' -or $saved.targets.Count -ne 2) {
        throw 'The group triage did not save its partial batch summary'
    }
    $reportName = $null
    for ($i = 0; $i -lt 2; $i++) {
        $row = $saved.targets[$i]
        $target = $selected[$i]
        if ($row.pane -ne $target.pane_id -or $row.endpoint -cne $target.address -or
            $row.connection_generation -ne $generations[$target.pane_id]) {
            throw "The saved batch changed the reviewed order or verified generation for row $i"
        }
        if ($row.pane -eq $healthy) {
            $reportName = 'host-{0:d2}.json' -f ($i + 1)
            if ($row.status -cne 'collected' -or $row.report -cne $reportName) { throw 'The healthy host did not save its report' }
        } elseif ($row.status -cne 'failed' -or $row.report -or [string]::IsNullOrWhiteSpace($row.error)) {
            throw 'The refused exec was not retained as a failure'
        }
    }
    $files = @(Get-ChildItem -LiteralPath $destination -Force | ForEach-Object Name | Sort-Object)
    if (($files -join ',') -cne "$reportName,summary.json" -or ![IO.File]::Exists($commandTrace)) {
        throw 'The approved run did not write exactly one report beside its summary'
    }

    Click 'Open saved batch'
    $null = Wait-Until 'explicitly opening the results displays the saved batch' {
        (Find-Element 'Opened Linux triage batch') -and (Find-Element "Partial${dot}1 of 2 reports collected") -and
            (Find-Element "Open report for $(($selected | Where-Object pane_id -eq $healthy).address)" $button)
    }
    foreach ($session in $sessions) {
        $marker = "group-triage-shell-$($session.id)-kept"
        $null = Control @('send-text','--pane',"$($session.id)",'--no-paste',$marker)
        Wait-Text $session.id $marker
    }
    $current = Get-Roster
    $currentSelected = @($current.hosts | Where-Object { $_.shown -and $_.checked })
    $currentTab = ((Control @('list-windows')).windows | Where-Object window_id -eq $owner.window_id).active_tab_title
    if ($currentTab -cne $activeTab -or $current.filter.query -cne 'Fleet' -or $current.counts.checked -ne 3 -or
        ($currentSelected.pane_id -join ',') -cne ($selected.pane_id -join ',') -or @(Sessions).Count -ne 3) {
        throw 'Running or opening triage changed the active group tab, roster, or terminal panes'
    }
} catch {
    $failure = $_
    $labels = try { (Get-NativeTextLabels) -join ' | ' } catch { $_.Exception.Message }
    throw "$($failure.Exception.Message)`n$($failure.ScriptStackTrace)`nLabels: $labels"
} finally {
    Close-FixtureApp $app
}
