[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'service-control-trace'
$mode = Join-Path $fixture 'service-control-mode'
$release = Join-Path $fixture 'service-control-release'
$source = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($source.user)@$($source.host):$($source.port)"
$unit = 'worker@demo.service'
$dot = ' ' + [char]0xb7 + ' '

function Click-Service([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Review-Service([string]$Action) {
    Click-Service "$Action service"
    $null = Wait-Until 'review shows the exact SSH endpoint, unit and action' {
        (Find-Element "Review $Action service") -and
            (Find-Element "SSH $endpoint") -and
            (Find-Element "$Action $unit") -and
            (Find-Element "Confirm $Action" $button)
    }
}

function Assert-NotSent {
    if (([IO.File]::ReadAllLines($trace)).Count -ne 0) { throw 'An unreviewed service action reached SSH' }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-Service 'Systemd services'
    Click-Service "Journal for $unit"

    Review-Service 'Stop'
    Assert-NotSent
    Click-Service 'Cancel'
    $null = Wait-Until 'cancel closes the review' { !(Find-Element 'Confirm Stop' $button) }
    Assert-NotSent

    Review-Service 'Stop'
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Wait-Until 'switching panes retires the old review' {
        (Sessions | Where-Object id -eq $local).active -and !(Find-Element 'Confirm Stop' $button)
    }
    Assert-NotSent
    $null = Control @('focus-pane','--pane',"$remote")
    Click-Service "Journal for $unit"

    Review-Service 'Restart'
    Assert-NotSent
    Click-Service 'Confirm Restart'
    $null = Wait-Until 'restart reaches a sibling channel and a second action is disabled' {
        $buttonState = Find-Element 'Restart service' $button
        $buttonState -and !$buttonState.Current.IsEnabled -and
            ([IO.File]::ReadAllText($trace).Contains("restart -- '$unit'"))
    }
    $marker = 'interactive-shell-during-service-control/'
    $payload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("`r`n$marker`r`n"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$payload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$marker)
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'a successful restart refreshes the service state' {
        (Find-Element "Restart $unit on $endpoint${dot}Completed") -and
            (Find-Element "active${dot}running (loaded)${dot}enabled")
    }

    [IO.File]::WriteAllText($mode, 'denied')
    Review-Service 'Start'
    Click-Service 'Confirm Start'
    $null = Wait-Until 'systemctl permission failure is surfaced' {
        Find-Element "Start $unit on $endpoint${dot}Failed (exit 1)${dot}Access denied by the service manager"
    }

    [IO.File]::WriteAllText($mode, 'no-status')
    Review-Service 'Stop'
    Click-Service 'Confirm Stop'
    $null = Wait-Until 'an unacknowledged action is reported alongside refreshed state' {
        (Find-Element "Stop $unit on $endpoint${dot}Outcome unconfirmed${dot}The action channel ended without an exit status. Check the service state before trying again.") -and
            (Find-Element "inactive${dot}dead (loaded)${dot}enabled")
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
