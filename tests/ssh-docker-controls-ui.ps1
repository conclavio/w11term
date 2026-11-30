[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'docker-control-trace'
$mode = Join-Path $fixture 'docker-control-mode'
$release = Join-Path $fixture 'docker-control-release'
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
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'a successful restart refreshes the selected container state' {
        (Find-Element "Restart web on ${endpoint}${dot}Completed") -and
            (Find-Element "running${dot}Up after restart")
    }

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
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
