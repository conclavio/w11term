[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-docker.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$id = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
$filter = 'name:web id:AAAAAAAAAAAA state:restarting health:none attention:true nginx'

function Set-InventoryFilter([string]$Query, [int]$Count) {
    $field = Wait-Until 'Docker inventory filter' { Find-Element 'Filter Docker containers' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
    $null = Wait-Until "Docker filter '$Query' selects $Count containers" {
        Find-Element "$Count of 5 containers"
    }
}

$launch = @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-Docker 'Docker containers'
    $null = Wait-Until 'the unfiltered inventory includes both similarly named containers' {
        (Find-Element '5 of 5 containers') -and (Find-Element 'Logs for web' $button) -and
            (Find-Element 'Logs for web-shadow' $button)
    }
    Set-InventoryFilter 'name:Web' 0
    Set-InventoryFilter 'name:web' 1
    Set-InventoryFilter 'id:AAAAAAAAAAAA' 2
    Set-InventoryFilter $filter 1
    $null = Wait-Until 'only web remains in the filtered inventory' {
        (Find-Element 'Logs for web' $button) -and !(Find-Element 'Logs for web-shadow' $button)
    }

    $snapshot = (Control @('ssh-docker-usage-snapshot', '--pane', "$remote", '--filter', $filter)).snapshot
    if ($snapshot.scope.filter -cne $filter -or $snapshot.reported_containers -ne 1 -or
        $snapshot.containers.Count -ne 1 -or $snapshot.containers[0].name -cne 'web' -or
        $snapshot.containers[0].id -cne $id -or $snapshot.containers[0].usage.memory_used_bytes -ne 32MB) {
        throw 'CLI usage snapshot did not preserve the inventory query and exact measured container'
    }
    Click-Docker 'Compare Docker usage'
    $null = Wait-Until 'the ranking contains only the selected container' {
        $labels = @(Get-NativeTextLabels)
        ($labels -like 'Usage reported for 1 of 1 containers*') -and ($labels -contains 'web') -and
            !($labels -contains 'web-shadow') -and ($labels -like 'CPU 218.75%*')
    }
    Invoke-NativeMenuAction 'Record Docker usage' 'Record for 5 seconds'
    $null = Wait-Until 'the matching inventory survives both timed samples' {
        (Find-Element 'Docker usage recording ready') -and (Find-Element '2 of 2 Docker samples captured')
    }
    Click-Docker 'Inspect Docker usage recording'
    $null = Wait-Until 'the recording keeps the exact filter and a single measured container' {
        (Find-Element 'Captured in SSH Health') -and (Find-Element '2 of 2 samples captured') -and
            (Find-Element 'Capture filter') -and (Find-Element $filter) -and
            (Find-Element 'Usage reported for 1 of 1 containers')
    }
} finally { Close-FixtureApp $app }
