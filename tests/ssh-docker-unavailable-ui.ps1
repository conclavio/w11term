param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-docker.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$mode = Join-Path $fixture 'docker-mode'

function Refresh-Inventory([string]$Response) {
    [IO.File]::WriteAllText($mode, $Response)
    Click-Docker 'Refresh Docker containers'
}

function Wait-InventoryError([string]$Message) {
    $null = Wait-Until "$Message without a false empty result or enabled tools" {
        $labels = @(Get-NativeTextLabels)
        $activity = Find-Element 'Docker activity' $button
        ($labels -like "*$Message*") -and ($labels -notcontains '0 of 0 containers') -and
            (!$activity -or !$activity.Current.IsEnabled)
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
    Wait-InventoryError 'Docker CLI unavailable'
    Refresh-Inventory 'list-denied'
    Wait-InventoryError 'Docker access denied'
    Refresh-Inventory 'list-unreachable'
    Wait-InventoryError 'Docker daemon unreachable'

    Refresh-Inventory 'list-empty'
    $null = Wait-Until 'a successful empty list enables access to Docker activity' {
        $labels = @(Get-NativeTextLabels)
        $activity = Find-Element 'Docker activity' $button
        ($labels -contains '0 of 0 containers') -and $activity -and $activity.Current.IsEnabled -and
            !($labels -like '*Docker daemon unreachable*')
    }
    Refresh-Inventory 'ok'
    $null = Wait-Until 'a populated Docker inventory' { Find-Element '5 of 5 containers' }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    (Find-Element 'Filter Docker containers').GetCurrentPattern($value).SetValue('name:web')
    $null = Wait-Until 'one matching container' { Find-Element '1 of 5 containers' }

    Refresh-Inventory 'list-unreachable'
    $null = Wait-Until 'a failed refresh keeps the previous filtered rows and marks them stale' {
        $field = Find-Element 'Filter Docker containers'
        ((Get-NativeTextLabels) -like 'Previous result*Docker daemon unreachable*') -and
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'name:web' -and
            (Find-Element '1 of 5 containers') -and (Find-Element 'Logs for web' $button) -and
            !(Find-Element 'Logs for web-shadow' $button)
    }
} finally {
    Close-FixtureApp $app
}
