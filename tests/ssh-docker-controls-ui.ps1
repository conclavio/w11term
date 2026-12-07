[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'docker-control-trace'
$mode = Join-Path $fixture 'docker-control-mode'
$release = Join-Path $fixture 'docker-control-release'
$inventoryTrace = Join-Path $fixture 'docker-trace'
$inventoryMode = Join-Path $fixture 'docker-mode'
$inventoryRelease = Join-Path $fixture 'docker-release'
$id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
$source = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($source.user)@$($source.host):$($source.port)"
$dot = ' ' + [char]0xb7 + ' '

function Click-Control([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Review-Container([string]$Action) {
    Click-Control "$Action container"
    $null = Wait-Until 'review shows the SSH endpoint, name, full ID and action' {
        (Find-Element "Review $Action container") -and
            (Find-Element "SSH $endpoint") -and
            (Find-Element "$Action web") -and
            (Find-Element "Reviewed ID $id") -and
            (Find-Element "Confirm $Action" $button)
    }
}

function Assert-ActionCount([int]$Expected) {
    if (([IO.File]::ReadAllLines($trace)).Count -ne $Expected) {
        throw "Expected $Expected submitted Docker actions"
    }
}

function Get-InventoryRequestCount {
    @((Read-LiveLogTrace $inventoryTrace) | Where-Object {
        $_ -like '* LC_ALL=C docker container ls --all --no-trunc --format *'
    }).Count
}

function Set-RestartRetries([string]$Value) {
    $field = Wait-Until 'the maximum retries field is available' {
        Find-Element 'Maximum retries' ([System.Windows.Automation.ControlType]::Edit)
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Value)
}

function Review-RestartPolicy([string]$Current, [string]$Next) {
    Click-Control 'Review restart policy'
    $null = Wait-Until 'the restart policy review shows both versions and the exact container' {
        (Find-Element 'Review restart policy') -and
            (Find-Element "SSH $endpoint") -and
            (Find-Element "Container${dot}web") -and
            (Find-Element "Reviewed ID $id") -and
            (Find-Element "Current policy${dot}$Current") -and
            (Find-Element "New policy${dot}$Next")
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-Control 'Docker containers'
    Click-Control 'Logs for web'

    Review-Container 'Stop'
    Assert-ActionCount 0
    Click-Control 'Cancel'
    $null = Wait-Until 'cancel closes the review' { !(Find-Element 'Confirm Stop' $button) }
    Assert-ActionCount 0

    Review-Container 'Restart'
    Assert-ActionCount 0
    Click-Control 'Confirm Restart'
    $null = Wait-Until 'restart is submitted and controls are disabled until it returns' {
        $item = Find-Element 'Restart container' $button
        $item -and !$item.Current.IsEnabled -and [IO.File]::ReadAllText($trace).Contains("restart $id")
    }
    $marker = 'interactive-shell-during-container-control/'
    $newline = [string][char]13 + [char]10
    $payload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$newline$marker$newline"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$payload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$marker)
    $previousInventoryRequests = Get-InventoryRequestCount
    [IO.File]::WriteAllText($inventoryMode, 'hold')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'restart completes and its inventory refresh reaches SSH' {
        (Find-Element "Restart web on ${endpoint}${dot}Completed") -and
            ((Get-InventoryRequestCount) -gt $previousInventoryRequests)
    }
    Click-Control 'Back to containers'
    $null = Wait-Until 'the container list is visible before releasing its inventory reply' {
        Find-Element 'Filter Docker containers' -Visible
    }
    if (Find-Element "running${dot}Up after restart") {
        throw 'The container list changed before the fixture released its inventory reply'
    }
    [IO.File]::WriteAllText($inventoryRelease, '')
    $null = Wait-Until 'the container list shows the restarted state without manual refresh' {
        (Find-Element 'Logs for web' $button -Visible) -and
            (Find-Element "running${dot}Up after restart")
    }
    [IO.File]::WriteAllText($inventoryMode, 'ok')
    Click-Control 'Logs for web'

    [IO.File]::WriteAllText($mode, 'replaced')
    Review-Container 'Stop'
    Click-Control 'Confirm Stop'
    $null = Wait-Until 'a changed ID fails the check before Docker runs the requested action' {
        Find-Element "Stop web on ${endpoint}${dot}Failed (exit 1)${dot}Docker no longer reports the reviewed container ID"
    }
    Assert-ActionCount 1

    [IO.File]::WriteAllText($mode, 'denied')
    Review-Container 'Start'
    Click-Control 'Confirm Start'
    $null = Wait-Until 'Docker permission failure is surfaced' {
        Find-Element "Start web on ${endpoint}${dot}Failed (exit 1)${dot}Access denied by the Docker daemon"
    }

    [IO.File]::WriteAllText($mode, 'no-status')
    Review-Container 'Stop'
    Click-Control 'Confirm Stop'
    $null = Wait-Until 'a missing acknowledgement stays visible alongside refreshed state' {
        (Find-Element "Stop web on ${endpoint}${dot}Outcome unconfirmed${dot}The action channel ended without an exit status. Check the container state before trying again.") -and
            (Find-Element "exited${dot}Exited after stop")
    }
    Assert-ActionCount 3

    $policyTrace = Join-Path $fixture 'docker-restart-trace'
    Click-Control 'Inspect container web'
    Click-Control 'Change restart policy'
    $null = Wait-Until 'the observed policy cannot be submitted as a change' {
        $review = Find-Element 'Review restart policy' $button
        $review -and !$review.Current.IsEnabled -and (Find-Element "Current policy${dot}no")
    }
    Select-NativeComboItem 'New restart policy' 'On failure' -Close
    Set-RestartRetries '4294967296'
    $null = Wait-Until 'an invalid retry limit disables review' {
        $review = Find-Element 'Review restart policy' $button
        $review -and !$review.Current.IsEnabled -and
            (Find-Element 'Enter a whole number from 0 to 4,294,967,295.')
    }
    Set-RestartRetries '3'
    Review-RestartPolicy 'no' 'on-failure:3'
    Click-Control 'Back to restart policy'
    if ([IO.File]::ReadAllText($policyTrace)) { throw 'An unconfirmed restart policy reached SSH' }
    Review-RestartPolicy 'no' 'on-failure:3'
    Click-Control 'Apply restart policy'
    $null = Wait-Until 'a concurrent restart policy change is surfaced and refreshes the inspector' {
        $edit = Find-Element 'Change restart policy' $button
        $edit -and $edit.Current.IsEnabled -and
            (Find-Element "Change restart policy for web on $endpoint${dot}Failed (exit 1)${dot}The container or its restart policy changed. Refresh container details.")
    }

    [IO.File]::WriteAllText((Join-Path $fixture 'docker-restart-mode'), 'ok')
    Click-Control 'Change restart policy'
    Select-NativeComboItem 'New restart policy' 'On failure' -Close
    Set-RestartRetries '3'
    Review-RestartPolicy 'unless-stopped' 'on-failure:3'
    Click-Control 'Apply restart policy'
    $null = Wait-Until 'the new policy is confirmed' {
        Find-Element "Change restart policy for web on $endpoint${dot}Completed"
    }
    Click-Control 'Change restart policy'
    $null = Wait-Until 'the editor shows the persisted retry limit' {
        $limit = Find-Element 'Maximum retries' ([System.Windows.Automation.ControlType]::Edit)
        (Find-Element "Current policy${dot}on-failure:3") -and $limit -and
            $limit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq '3'
    }
    Assert-ActionCount 3
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    try {
        [IO.File]::WriteAllText($release, '')
        [IO.File]::WriteAllText($inventoryRelease, '')
    } finally {
        Close-FixtureApp $app
    }
}
