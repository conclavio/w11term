[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$config = (Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json).profiles
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Set-Field([string]$Name, [string]$Text) {
    $value = Wait-Until "editable '$Name'" {
        $item = Find-Element $Name $edit
        $provider = $null
        if ($item -and $item.TryGetCurrentPattern(
                [System.Windows.Automation.ValuePattern]::Pattern, [ref]$provider)) { $provider }
    }
    $value.SetValue($Text)
}

function Remote-Path([string]$HostName) {
    Join-Path ([IO.File]::ReadAllText((Join-Path $State $HostName))) 'server.conf'
}

$launch = @('--profiles',('"' + $profiles + '"'),'--profile','"Audit East"','--tab','"Audit West"',
    '--tab','"Audit North"','--tab','"Audit Missing"','--tab','"Audit Stale"','--tab','Witness','--cols','110','--rows','35')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $sessions = @((Control @('list')).sessions)
    $targets = @{}
    foreach ($session in $sessions) {
        $name = $session.label
        $port = $config.$name.port
        $targets[$name] = "$name$($dot)test@127.0.0.1:$port$($dot)Pane $($session.id)"
        $null = Control @('wait-for-text','--pane',"$($session.id)",'--timeout','15','ready')
    }
    Run-Palette 'SSH host group'
    Click 'Select shown'
    foreach ($target in $targets.Values) { $null = Wait-CheckBox $target On }
    Set-Field 'Host filter' 'Audit'
    $null = Wait-Until 'filtered group' { Find-Element '1 selected host is hidden by the filter.' }
    Invoke-NativeMenuAction 'Roster actions' "Compare file$ellipsis"
    $null = Wait-Until 'review shows the filtered hosts' {
        (Find-Element 'Compare file across SSH hosts') -and (Find-Element $targets['Audit West']) -and
        (Find-Element $targets['Audit Stale']) -and !(Find-Element $targets['Witness'])
    }
    Set-Field 'Remote file path' '/etc/../server.conf'
    $null = Wait-Until 'invalid filename explained' {
        $item = Find-Element 'Compare on 5 hosts' $button
        $item -and !$item.Current.IsEnabled -and (Find-Element 'Enter an absolute path with a filename, such as /etc/hosts.')
    }
    Set-Field 'Remote file path' '/server.conf'
    $stale = $sessions | Where-Object label -eq 'Audit Stale'
    $null = Control @('send-text','--pane',"$($stale.id)",'--no-paste','--base64','BA==')
    $token = Wait-Until 'shell exits' { (Control @('events','--pane',"$($stale.id)")).restart_token }
    $null = Control @('restart','--pane',"$($stale.id)",'--exit-token',"$token")
    $null = Wait-Until 'replacement connection' {
        $current = (Control @('list')).sessions | Where-Object id -eq $stale.id
        $current.connection_generation -gt $stale.connection_generation
    }
    Click 'Compare on 5 hosts'
    $null = Wait-Until 'two versions, missing file and replaced connection' {
        (Find-Element "2 versions across 3 files$($dot)2 unavailable") -and
        (Find-Element "Version 1$dot$($targets['Audit East'])$($dot)12 bytes") -and
        (Find-Element "Version 2$dot$($targets['Audit West'])$($dot)11 bytes") -and
        (Find-Element "Version 1$dot$($targets['Audit North'])$($dot)12 bytes") -and
        (Find-Element "Unavailable$dot$($targets['Audit Stale'])$($dot)SSH connection changed")
    }
    [IO.File]::Copy((Remote-Path 'Audit East'), (Remote-Path 'Audit West'), $true)
    [IO.File]::Copy((Remote-Path 'Audit East'), (Remote-Path 'Audit Missing'))
    Click 'Compare again'
    $null = Wait-Until 'fresh read stays on reviewed connections' {
        Find-Element "4 readable files match$($dot)1 unavailable"
    }
    Click 'Back to host group'
    $null = Wait-CheckBox $targets['Audit East'] On
} catch {
    throw ($_.Exception.Message + [Environment]::NewLine + $_.ScriptStackTrace)
} finally {
    Close-FixtureApp $app
}
