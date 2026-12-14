param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '150', '--rows', '40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $remote = (Control @('list')).sessions[0].id
    $login = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click 'Systemd services'
    Click 'System journal'
    Set-Field 'Log line number' '2'
    Click 'Go to line'
    Click ('Explain log entry with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'live source available in analysis without the remote tools' {
        $preview = Find-Element 'OpenRouter request preview' $edit
        $preview -and $preview.GetCurrentPattern($value).Current.Value -like '*System journal*Selected log line 2*2: second event*' -and
            (Find-Element 'Close source log' $button) -and !(Find-Element 'Follow log' $button)
    }
    Set-Field 'Log line number' '3'
    Click 'Go to line'
    $null = Wait-Until 'navigating cached journal rows leaves the original request alone' {
        $preview = Find-Element 'OpenRouter request preview' $edit
        (Find-Element 'Showing line 3') -and $preview.GetCurrentPattern($value).Current.Value.Contains('Selected log line 2')
    }
    Click 'Close source log'
    $null = Wait-Until 'the detached draft is still editable' {
        !(Find-Element 'Log line number') -and (Find-Element 'OpenRouter request preview' $edit)
    }
    if ((Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')).connection_generation -ne $login.connection_generation) {
        throw 'Review changed the SSH connection'
    }
} finally { Close-FixtureApp $app }
