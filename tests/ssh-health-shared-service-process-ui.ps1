param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$memory = Join-Path $fixture 'process-memory-trace'
$handles = Join-Path $fixture 'process-handles-trace'
$services = Join-Path $fixture 'services-trace'
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$canonical = "Canonical unit$($dot)worker@canonical.service"
$main = "Main PID$($dot)42"
$rss = "RSS history$($dot)Peak 4.0 MiB"
$pss = "PSS history$($dot)Peak 1.5 MiB"

function Wait-WorkerList {
    $null = Wait-Until 'only the worker matches the service filter' {
        $field = Find-Element 'Filter systemd services' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'worker' -and
            (Find-Element '1 of 2 services') -and (Find-Element 'Inspect service worker@demo.service' $button)
    }
}

function Wait-WorkerDetails {
    $null = Wait-Until 'the service worker and its checked main process' {
        (Find-Element $main) -and (Find-Element '/usr/bin/service-worker') -and
            (Find-Element 'Inspect process memory' $button) -and (Find-Element 'Back to service details' $button)
    }
}

function Wait-PausedMemory {
    $null = Wait-Until 'paused service memory history and the original RSS and PSS readings' {
        (Find-Element 'Resume memory history' $button) -and (Find-Element $rss) -and
            (Find-Element $pss) -and (Find-Element '4.0 MiB') -and (Find-Element '1.5 MiB')
    }
}

function Wait-WorkerSocket {
    $null = Wait-Until 'the filtered service socket and its peer' {
        $field = Find-Element 'Filter open files and handles' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '192.0.2.1' -and
            (Find-Element '1 of 4 handles') -and (Find-Element 'socket:[90]') -and
            (Find-Element "Local 127.0.0.1:8080$($dot)Peer 192.0.2.1:49153")
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click 'Systemd services'
    $null = Wait-Until 'both services loaded' { Find-Element '2 of 2 services' }
    Set-Field 'Filter systemd services' 'worker'
    Wait-WorkerList
    Click 'Inspect service worker@demo.service'
    $null = Wait-Until 'the worker alias resolves to its canonical unit' { Find-Element $canonical }
    $before = @(Read-LiveLogTrace $services).Count
    $checks = 'Review service checks in SSH scratchpad'
    Click ('Review service snapshot with OpenRouter' + [char]0x2026)
    $draft = Read-AnalysisField 'OpenRouter request preview'
    if (!$draft.Contains('LoadState=loaded') -or !$draft.Contains('ActiveState=active') -or
            $draft -match 'worker|canonical|MainPID|InvocationID|0123456789|palette-ssh' -or
            (Find-Element 'Attach latest command output' $button) -or (Find-Element 'Scratchpad command' $edit)) {
        throw 'The service review omitted state or inherited private identifiers or a shell'
    }
    Set-Field 'OpenRouter request preview' 'Edited service snapshot'
    $null = Wait-Until 'the snapshot is an editable draft' {
        (Read-AnalysisField 'OpenRouter request preview') -ceq 'Edited service snapshot'
    }
    Click 'Go back in active view'
    Wait-Focus $first
    $null = Wait-Until 'Back from a snapshot restores the same inspection' {
        (Find-Element $canonical) -and (Find-Element $checks $button).Current.IsEnabled
    }
    Click 'Return to snapshot review'
    if ((Read-AnalysisField 'OpenRouter request preview') -cne 'Edited service snapshot') {
        throw 'Returning to the same service snapshot overwrote the draft'
    }
    Click 'Go back in active view'
    Wait-Focus $first
    $null = Wait-Until 'the inspection still has a return path after the second Back' {
        (Find-Element $canonical) -and (Find-Element 'Return to snapshot review' $button)
    }
    if (@(Read-LiveLogTrace $services).Count -ne $before) {
        throw 'Reviewing an existing snapshot repeated the service lookup'
    }
    Click $checks
    $null = Wait-Until 'the canonical service has two editable checks before model setup' {
        $stateCheck = Read-AnalysisField 'Scratchpad command'
        $logCheck = Read-AnalysisField 'Scratchpad command 2'
        $stateCheck.StartsWith('systemctl --system --no-pager show -p Id,') -and
            $stateCheck.EndsWith(" -- 'worker@canonical.service'") -and
            $logCheck -ceq "journalctl --system --no-pager -n 60 -o short-iso-precise --unit='worker@canonical.service'" -and
            (Find-Element 'Run 2 together' $button) -and !(Find-Element 'OpenRouter request preview' $edit)
    }
    # A reusable check set can take the resolved service name for this review.
    Set-Field 'Scratchpad command' 'systemctl status -- {{unit}}'
    Set-Field 'Scratchpad command 2' 'journalctl -u {{unit}}'
    Click 'Fill check placeholders'
    Click 'Use inspected unit'
    $null = Wait-Until 'the preview uses the quoted canonical unit in both commands' {
        (Find-Element "systemctl status -- 'worker@canonical.service'`njournalctl -u 'worker@canonical.service'") -and
            !(Find-Element 'Run 2 together' $button)
    }
    Click 'Apply to checks'
    $null = Wait-Until 'applying the preview returns to the two editable commands' {
        (Read-AnalysisField 'Scratchpad command') -ceq "systemctl status -- 'worker@canonical.service'" -and
            (Read-AnalysisField 'Scratchpad command 2') -ceq "journalctl -u 'worker@canonical.service'" -and
            (Find-Element 'Run 2 together' $button)
    }
    Set-Field 'Scratchpad command 2' 'my unsent draft'
    $null = Wait-Until 'the second command is editable' {
        (Read-AnalysisField 'Scratchpad command 2') -ceq 'my unsent draft'
    }
    Click 'Cancel'
    $null = Wait-Until 'the service check review has closed' { !(Find-Element 'Scratchpad command' $edit) }
    Click 'Go back in active view'
    Wait-Focus $first
    $null = Wait-Until 'Back restores the service inspection' {
        (Find-Element $canonical) -and (Find-Element $checks $button).Current.IsEnabled
    }
    if (Find-Element 'Return to snapshot review' $button) {
        throw 'The old snapshot still points to the analysis tab after a scratchpad replaced it'
    }
    if (@(Read-LiveLogTrace $services).Count -ne $before) {
        throw 'Opening or canceling a service check repeated the service lookup'
    }
    Click $checks
    $null = Wait-Until 'the original service checks can be reopened after cancel' {
        (Read-AnalysisField 'Scratchpad command 2') -ceq "journalctl --system --no-pager -n 60 -o short-iso-precise --unit='worker@canonical.service'" -and (Find-Element 'Run 2 together' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'approve-service-checks'), '')
    Click 'Run 2 together'
    Click 'Include local summaries only'
    $null = Wait-Until 'the review has service readings without identifying metadata or raw journal entries' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('Result 1' + $dot + 'Local summary' + $dot + 'Service active (running)') -and
            $text.Contains('Automatic restarts 4') -and
            $text.Contains('Result 2' + $dot + 'Local summary' + $dot + 'Service journal') -and
            $text.Contains('Entries 3') -and $text.Contains('Peak entries in 1 s 2') -and
            $text.Contains('Failure messages 1') -and $text.Contains('Restart scheduling messages 1') -and
            $text -notmatch 'canonical|worker|private|43215|2026-|timeout|PID|systemctl|journalctl' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove scratchpad results'
    Click 'Go back in active view'
    Wait-Focus $first
    $null = Wait-Until 'Back from service readings restores the same service' {
        (Find-Element $canonical) -and (Find-Element 'Inspect main process' $button)
    }
    if (@(Read-LiveLogTrace $services).Count -ne $before) {
        throw 'Reviewing service results repeated the inventory lookup'
    }
    Click 'Inspect main process'
    Wait-WorkerDetails
    Click 'Review process checks in SSH scratchpad'
    $null = Wait-Until 'service process uses the inspected PID and start time' {
        $io = Read-AnalysisField 'Scratchpad command 2'
        $io.Contains('cd /proc/42') -and $io.Contains('[ "${20}" = "7" ]') -and
            !$io.Contains('worker@') -and !$io.Contains('service-worker')
    }
    Set-Field 'Scratchpad command' 'ps -p {{pid}}'
    Set-Field 'Scratchpad command 2' 'cat /proc/{{pid}}/io'
    Click 'Fill check placeholders'
    Click 'Use inspected PID'
    $null = Wait-Until 'a service main process fills the numeric PID only' {
        (Find-Element "ps -p 42`ncat /proc/42/io") -and !(Find-Element 'Use inspected unit' $button)
    }
    Set-Field 'Value for pid' '786'
    $null = Wait-Until 'the suggestion cannot replace a manual value' {
        (Find-Element "ps -p 786`ncat /proc/786/io") -and !(Find-Element 'Use inspected PID' $button).Current.IsEnabled
    }
    Click 'Cancel placeholder values'
    $null = Wait-Until 'cancel preserves the templates' {
        (Read-AnalysisField 'Scratchpad command') -ceq 'ps -p {{pid}}' -and
            (Read-AnalysisField 'Scratchpad command 2') -ceq 'cat /proc/{{pid}}/io'
    }
    Click 'Cancel'
    $null = Wait-Until 'the process check review was dismissed' { !(Find-Element 'Scratchpad command' $edit) }
    Click 'Go back in active view'
    Wait-Focus $first
    Wait-WorkerDetails
    Click 'Inspect process memory'
    $null = Wait-Until 'the initial memory reading' { Find-Element '4.0 MiB' }
    Click 'Watch process memory'
    $null = Wait-Until 'the first live service memory sample' {
        (Find-Element $rss) -and (Find-Element $pss) -and (Find-Element 'Pause memory history' $button)
    }
    Click 'Pause memory history'
    Wait-PausedMemory
    $paused = @(Read-LiveLogTrace $memory).Count
    $checked = @(Read-LiveLogTrace $services).Count
    [IO.File]::WriteAllText((Join-Path $fixture 'process-memory-mode'), 'resident')

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-PausedMemory
    if (@(Read-LiveLogTrace $memory).Count -ne $paused -or @(Read-LiveLogTrace $services).Count -ne $checked) {
        throw 'Opening a sibling shell reread the service, main process or paused memory snapshot'
    }
    Click 'Resume memory history'
    $null = Wait-Until 'the sibling collects a fresh reading for the checked main process' {
        (Find-Element "RSS history$($dot)Peak 8.0 MiB") -and (Find-Element '8.0 MiB') -and
            (Find-Element 'Proportional memory unavailable') -and (@(Read-LiveLogTrace $memory) -contains 'resident')
    }
    Click 'Back to process details'
    Wait-WorkerDetails
    Click 'Open files and handles'
    $null = Wait-Until 'the worker handle snapshot' { Find-Element '4 of 4 handles' }
    Set-Field 'Filter open files and handles' '192.0.2.1'
    Wait-WorkerSocket
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-WorkerSocket
    if (@(Read-LiveLogTrace $handles).Count -ne 1 -or @(Read-LiveLogTrace $services).Count -ne $checked) {
        throw 'Returning to the first shell reread the handle snapshot or its service process'
    }
    Click 'Back to process details'
    Wait-WorkerDetails
    Click 'Back to service details'
    $null = Wait-Until 'the original service details' {
        (Find-Element $canonical) -and (Find-Element 'Inspect main process' $button)
    }
    Click $checks
    Set-Field 'Scratchpad command 2' 'keep my second draft'
    Click 'Go back in active view'
    Wait-Focus $first
    $null = Wait-Until 'Back preserves service details and protects the unsent command' {
        $review = Find-Element $checks $button
        $review -and !$review.Current.IsEnabled -and (Find-Element $canonical)
    }
    Run-Palette ('Open SSH scratchpad' + [char]0x2026)
    $null = Wait-Until 'the same service draft reopens with its edit intact' {
        (Read-AnalysisField 'Scratchpad command 2') -ceq 'keep my second draft' -and
            !(Find-Element $canonical)
    }
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    $null = Wait-Until 'returning to the terminal restores the service and protects the same draft' {
        $review = Find-Element $checks $button
        $review -and !$review.Current.IsEnabled -and (Find-Element $canonical)
    }
    if (@(Read-LiveLogTrace $services).Count -ne $checked) {
        throw 'Revisiting the draft repeated the service lookup'
    }
    Click 'Back to services'
    Wait-WorkerList

    # A restarted unit no longer owns the process that was selected.
    # The sibling should open the list instead of carrying an invalid lookup.
    $mode = Join-Path $fixture 'service-main-process-mode'
    [IO.File]::WriteAllText($mode, 'changed')
    Click 'Inspect service worker@demo.service'
    Click 'Inspect main process'
    $null = Wait-Until 'the stale invocation is refused' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('The service main process changed') }) -and
            !(Find-Element 'Inspect process memory' $button)
    }
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    Wait-WorkerList
    [IO.File]::WriteAllText($mode, 'ok')
    Click 'Inspect service worker@demo.service'
    Click 'Inspect main process'
    Wait-WorkerDetails
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    $null = Wait-Until 'a separate login starts with no service filter or main process selected' {
        $field = Find-Element 'Filter systemd services' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '' -and
            (Find-Element '2 of 2 services') -and !(Find-Element $main) -and
            !(Find-Element $canonical) -and !(Find-Element 'Inspect process memory' $button)
    }
} finally {
    Close-FixtureApp $app
}
