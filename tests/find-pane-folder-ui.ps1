param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'picker-address.txt'
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$folder = Join-Path $State 'Picker Work'
$null = [IO.Directory]::CreateDirectory($folder)
$shell = $catalog.profiles.'Palette PowerShell'
$shell | Add-Member NoteProperty powershell_integration $true
$shell | Add-Member NoteProperty cwd $folder
[IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 12))

function Report([string]$Request, [string]$Marker) {
    $null = Control @('send-text','--pane',"$ssh",'--no-paste',$Request)
    Wait-Text $ssh $Marker
}
function Pick-Folder([string]$Query, [string]$Path, [int]$Target) {
    Open-PickerQuery $Query
    $null = Wait-Until "only $Path matches" {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains($Path)
    }
    Press-Key 13
    $null = Wait-Until 'picker accepted' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
    Wait-Focus $Target
}
function Reject-Folder([string]$Query) {
    Open-PickerQuery $Query
    $null = Wait-Until "no result for $Query" {
        (Find-Element 'No matching panes') -and @(Get-PickerRows).Count -eq 0
    }
    Press-Key 27
    $null = Wait-Until 'picker dismissed' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','144','--rows','32') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = (Wait-Until 'SSH shell' { Sessions | Where-Object ssh_transport_id -gt 0 }).id
    Wait-Text $ssh 'ready'
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Text $local 'Picker Work>'
    Wait-Focus $local
    Report 'report-current' 'current-reported'
    Open-PickerQuery '/srv/Pilot'
    $copy = Wait-Until 'an SSH result offers address copy' {
        $item = Find-Element 'Copy selected pane address' ([System.Windows.Automation.ControlType]::Button)
        if ($item -and $item.Current.IsEnabled -and @(Get-PickerRows).Count -eq 1) { $item }
    }
    Report 'report-foreign' 'foreign-reported'
    Invoke-Button $copy
    $null = Wait-Until 'copy refreshes a stale result without leaving the search' {
        (Find-Element 'No matching panes') -and @(Get-PickerRows).Count -eq 0
    }
    if ([IO.File]::Exists($env:W11TERM_TEST_COPY_FILE)) { throw 'A stale folder result changed the clipboard' }
    Press-Key 27
    $null = Wait-Until 'stale search dismissed' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
    Reject-Folder '/srv/foreign'
    Report 'report-current-again' 'current-confirmed'
    Reject-Folder 'PowerShell /srv/'
    Wait-Focus $local
    Pick-Folder 'test@127.0.0.1 ^/srv/ Work$' "/srv/Pilot's Work" $ssh
    Pick-Folder 'ssh:here /srv/Pilot' "/srv/Pilot's Work" $ssh
    Pick-Folder 'PowerShell Picker\ Work$' '\Picker Work' $local
    Open-PickerQuery '/srv/Pilot'
    $null = Wait-Until 'one SSH folder before its report changes' { @(Get-PickerRows).Count -eq 1 }
    Report 'nested-host' 'nested-host-seen'
    Press-Key 13
    $null = Wait-Until 'the stale folder no longer selects a pane' {
        (Find-Element 'No matching panes') -and @(Get-PickerRows).Count -eq 0
    }
    Press-Key 27
    Wait-Focus $local
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
