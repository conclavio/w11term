[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$liveOutput = Join-Path $fixture 'live-log-output'
$followTrace = Join-Path $fixture 'live-log-trace'
$containerId = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
$source = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($source.user)@$($source.host):$($source.port)"
$title = 'Save SSH log snapshot'
$suggestion = 'ssh-log-snapshot.txt'
$save = 'Save log snapshot' + [char]0x2026
$range = 'Time range' + [char]0x2026
$dot = ' ' + [char]0xb7 + ' '
$value = [System.Windows.Automation.ValuePattern]::Pattern
$utf8 = [Text.UTF8Encoding]::new($false, $true)

function Click-Log([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
}

function Open-Save {
    Click-Log $save
    Wait-OwnedDialog $title
}

function Save-To([IntPtr]$Dialog, [string]$Path, [string]$Default = $suggestion) {
    $null = Wait-Until 'choose the snapshot destination' {
        [FixtureDialog]::SetTimestampedFilename($Dialog, $Path, $Default)
    }
    $null = Wait-Until 'accept the snapshot destination' { [FixtureDialog]::ClickButton($Dialog, 1) }
    $notice = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'text-export-status')
    $null = Wait-Until 'the app confirms the completed log export to the chosen file' {
        $ui = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $status = $ui.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $notice)
        if (!$status) { return }
        $message = $status.Current.Name
        if ($message -like 'Could not save*') { throw $message }
        $message -match '^Saved .+? to (.+)$' -and [FixtureDialog]::SameFile($Path, $Matches[1])
    }
    [IO.File]::ReadAllText($Path, $utf8)
}

function Set-RangeField([string]$Name, [string]$Text) {
    $item = Wait-Until "'$Name' field" { Find-Element $Name }
    $item.GetCurrentPattern($value).SetValue($Text)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-Log 'Docker containers'
    Click-Log 'Logs for web'
    $clock = Wait-Until 'log clock option' {
        Find-Element 'Windows local timestamps' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Click-Log 'Follow log'
    $channel = Wait-LiveLogChannel $followTrace 1
    $null = Wait-Until 'the live log has several pages' {
        $view = Read-DisplayedHealthLog $window
        $view -and $view.Contains('retained event 68') -and !$view.Contains('frozen first line')
    }

    $dialog = Open-Save
    $suggested = Get-ExportSuggestion $dialog $suggestion
    $null = Wait-Until 'cancel the first save' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'the canceled dialog closes' { !(Find-OwnedDialog $title) }
    if ([IO.File]::Exists((Join-Path $State $suggested))) { throw 'Cancel wrote a snapshot' }

    Set-RangeField 'Find in container logs' 'arrived'
    Click-Log 'Saved searches'
    Click-Log ('Save current' + [char]0x2026)
    Set-RangeField 'Saved search name' 'Track arrival'
    Click-Log 'Save search'
    $null = Wait-Until 'save without stopping live logs' {
        (Find-Element 'Use saved search Track arrival' $button) -and (Find-Element 'Pause follow' $button)
    }
    Click-Log 'Close saved searches'
    Set-RangeField 'Find in container logs' 'unrelated'
    (Wait-CheckBox 'Whole word' 'Off').Toggle()
    $null = Wait-CheckBox 'Whole word' 'On'
    Click-Log 'Saved searches'
    Click-Log 'Use saved search Track arrival'
    $null = Wait-CheckBox 'Whole word' 'Off'
    $null = Wait-Until 'using a named query keeps the log live' {
        (Find-Element 'Find in container logs').GetCurrentPattern($value).Current.Value -ceq 'arrived' -and
            (Find-Element 'Pause follow' $button)
    }
    Click-Log 'Show only matching live lines'
    $null = Wait-Until 'the filtered view starts empty' { Find-Element 'No matching lines in the live log' }
    $dialog = Open-Save
    [IO.File]::AppendAllText($liveOutput, "arrived after the dialog opened$([char]10)")
    $null = Wait-Until 'the viewer keeps following during save' {
        $view = Read-DisplayedHealthLog $window
        $view -and $view.Contains('arrived after the dialog opened') -and !$view.Contains('retained event 68')
    }
    $docker = Save-To $dialog (Join-Path $State 'docker-snapshot.txt')
    foreach ($expected in "SSH $endpoint", 'Docker logs for web', "Container ID $containerId",
              'Retained live output', 'Original log timestamps', '2026-07-01T00:06:00.000000010Z frozen first line',
              'retained event 68') {
        if (!$docker.Contains($expected)) { throw "Docker snapshot omitted '$expected'" }
    }
    if ($docker.Contains('arrived after the dialog opened')) { throw 'The saved snapshot changed after opening the dialog' }

    (Wait-CheckBox 'Hide matches' 'Off').Toggle()
    $null = Wait-Until 'the live report includes more than one page' {
        (Read-DisplayedHealthLog $window) -like '*retained event 68*' -and
            (Find-Element "Latest 32 of 69${dot}1 hidden")
    }
    Click-Log ('Save filtered lines' + [char]0x2026)
    $filteredDialog = Wait-OwnedDialog 'Save filtered SSH log lines'
    [IO.File]::AppendAllText($liveOutput, "next live update$([char]10)")
    $null = Wait-Until 'the filtered view keeps following during export' {
        (Read-DisplayedHealthLog $window) -like '*next live update*'
    }
    $filtered = Save-To $filteredDialog (Join-Path $State 'filtered.txt') 'ssh-log-filtered.txt'
    $filterHeader, $filterBody = $filtered -split "\n\n", 2
    if (!$filterHeader.Contains("Filter${dot}Hide matches") -or $filtered.Contains('arrived') -or
        !$filterBody.StartsWith("Line`tText`n1`tdocker follow stderr`n2`t2026-07-01T00:06:00") -or
        !$filterBody.EndsWith("69`tretained event 68`n") -or $filtered.Contains('next live update')) {
        throw 'Filtered report lost older entries or included hidden or later rows'
    }
    Set-RangeField 'Log line number' '999'
    Click-Log 'Go to line'
    $null = Wait-Until 'invalid jumps keep filtering and identify the retained range' {
        (Find-Element 'Enter a line number from 1 to 71.') -and
            (Find-Element 'Pause follow' $button) -and (Find-Element 'Show all live lines' $button)
    }
    (Wait-CheckBox 'Hide matches' 'On').Toggle()
    $null = Wait-Until 'only the matching row remains before jumping' {
        (Read-DisplayedHealthLog $window) -like '*arrived after the dialog opened*'
    }
    Set-RangeField 'Log line number' '3'
    Click-Log 'Go to line'
    $null = Wait-Until 'jumping to an in-memory line returns to the start of the live buffer' {
        (Find-Element 'Showing line 3') -and (Find-Element 'Live follow paused') -and
            (Read-DisplayedHealthLog $window) -like '*3  retained event 2*'
    }
    Wait-LiveLogClose $followTrace $channel

    $bookmarkButton = 'Bookmark highlighted live line' + [char]0x2026
    $bookmarkTitle = 'Save SSH log snapshot and bookmark'
    $bookmarkedPath = Join-Path $State 'bookmarked live capture.txt'
    $bookmarkName = 'Container incident'
    Click-Log $bookmarkButton
    $dialog = Wait-OwnedDialog $bookmarkTitle
    $suggested = Get-ExportSuggestion $dialog $suggestion
    $null = Wait-Until 'cancel saving the live bookmark' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'the bookmark dialog closes' { !(Find-OwnedDialog $bookmarkTitle) }
    if ([IO.File]::Exists((Join-Path $State $suggested))) { throw 'Cancel wrote a bookmarked snapshot' }

    Click-Log $bookmarkButton
    $dialog = Wait-OwnedDialog $bookmarkTitle
    $null = Wait-Until 'name the bookmark for the highlighted line' {
        [FixtureDialog]::SetEditByValue($dialog, 'Line 3', $bookmarkName)
    }
    $bookmarked = Save-To $dialog $bookmarkedPath
    if (!$bookmarked.Contains('retained event 2') -or !$bookmarked.Contains('arrived after the dialog opened')) {
        throw 'The bookmarked snapshot did not capture the latest retained log'
    }
    $null = Wait-Until 'the saved snapshot has its bookmark and the live log stays open' {
        $listed = & $Cli list-ssh-log-bookmarks $bookmarkedPath | ConvertFrom-Json
        ($LASTEXITCODE -eq 0) -and $listed.ok -and $listed.result.bookmarks.Count -eq 1 -and
            $listed.result.bookmarks[0].line -eq 3 -and $listed.result.bookmarks[0].label -ceq $bookmarkName -and
            (Find-Element 'Showing line 3') -and (Find-Element 'Back to containers' $button)
    }

    $regex = Wait-Until 'regex checkbox' {
        Find-Element 'Regex' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $regex.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    # Without whole-word matching, the same expression also finds events 20 to 29.
    $word = Wait-Until 'whole word checkbox' {
        Find-Element 'Whole word' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $word.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Set-RangeField 'Find in container logs' 'retained event (2|68)'
    Click-Log 'Find'
    $null = Wait-Until 'live search spans both ends of the buffer' {
        Find-Element "Match 1 of 2${dot}line 3"
    }
    Click-Log ('Save matches' + [char]0x2026)
    $matchDialog = Wait-OwnedDialog 'Save SSH log matches'
    $matching = Save-To $matchDialog (Join-Path $State 'docker-matches.txt') 'ssh-log-matches.txt'
    $matchHeader, $matchRows = $matching -split "\n\n", 2
    foreach ($expected in 'w11term SSH log matches', "SSH $endpoint", "Container ID $containerId",
              "Search${dot}Regex${dot}Whole word${dot}Ignore case", 'Query retained event (2|68)', '2 matching lines') {
        if (!$matchHeader.Contains($expected)) { throw "Match export omitted '$expected'" }
    }
    if ($matchRows -cne "Line`tText`n3`tretained event 2`n69`tretained event 68`n") {
        throw 'Live match export changed the original numbering or included extra lines'
    }

    Click-Log 'Back to containers'
    Click-Log 'Back to Health'
    Click-Log 'Systemd services'
    Click-Log 'Journal for worker@demo.service'
    Click-Log $range
    Set-RangeField 'Log range from' '2026-07-01T00:05:00Z'
    Set-RangeField 'Log range before' '2026-07-01T00:10:00Z'
    Click-Log 'Load range'
    $null = Wait-Until 'historical journal loaded' {
        $view = Read-DisplayedHealthLog $window
        $view -and $view.Contains('historical journal record')
    }
    $journal = Save-To (Open-Save) (Join-Path $State 'journal-snapshot.txt')
    $from = Local-LogTimestamp '2026-07-01T00:05:00Z'
    $before = Local-LogTimestamp '2026-07-01T00:10:00Z'
    $stamp = Local-LogTimestamp '2026-07-01T00:05:03Z'
    foreach ($expected in "SSH $endpoint", 'Systemd journal for worker@demo.service',
              "From $from${dot}Before $before", 'Log timestamps in Windows local time', "$stamp historical journal record") {
        if (!$journal.Contains($expected)) { throw "Journal snapshot omitted '$expected'" }
    }
    if ($journal.Contains('recent journal record')) { throw 'Historical export included a previous snapshot' }

    Close-FixtureApp $app
    $dockerPath = Join-Path $State 'docker-snapshot.txt'
    $app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $dockerPath + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'saved-log-gui.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'offline control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $null = Wait-Until 'exported Docker snapshot reopens with its retained scope' {
        (Find-Element 'Saved SSH log snapshot') -and (Find-Element 'Retained live output') -and
            (Find-Element 'Docker logs for web') -and (Find-Element "ID $containerId") -and
            (Read-DisplayedHealthLog $window) -like '*retained event 68*'
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Reading the Docker export opened a terminal session' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
