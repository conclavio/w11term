[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$folder = 'Open running command directory in Files'
$search = 'Search running commands'
$fuzzy = 'Fuzzy running command search'
$query = 'duration:>=0ms bld ^test@'
$back = 'Go back in active view'

function Click-RunningTool([string]$Label) {
    Invoke-Button (Wait-Until "enabled button '$Label'" {
        $item = Find-Element $Label $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Assert-RunningSearch {
    $field = Wait-PickerEditor $search 'restore the search that opened Files'
    if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $query) {
        throw 'Back lost the running command query'
    }
    $null = Wait-CheckBox $fuzzy On
    Wait-Focus $local
}
function Test-BuildHit([string]$Position) {
    # The SSH fixture writes a grid-size marker each time Files resizes its
    # pane. Check the command and hit independently of those trailing bytes.
    $rootView = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $kind = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $prefix = $source + $Position + 'build-started part-A part-B'
    foreach ($item in $rootView.FindAll([System.Windows.Automation.TreeScope]::Descendants, $kind)) {
        $name = $item.Current.Name
        if ($name -and $name.StartsWith($prefix) -and $name.EndsWith($sep + 'build') -and !$item.Current.IsOffscreen) {
            return $true
        }
    }
    return $false
}
function Visit-NestedReport {
    Click-RunningTool 'reports/'
    Click-RunningTool 'Open folder'
    $null = Wait-Until 'the nested report' { Find-Element 'done.txt' $button }
    Click-RunningTool $back
    $null = Wait-Until 'Back first returns to the command directory' { Find-Element 'build.txt' $button }
    Click-RunningTool $back
}
function Open-RunningFolder {
    Click-RunningTool $folder
    Wait-Focus $remote
    $null = Wait-Until 'the SSH folder at command start, even after OSC 7 changed it' {
        (Find-Element '/srv/Project One') -and (Find-Element 'build.txt' $button) -and !(Find-Element $search)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $manifest = Get-ControlManifestPath $app.Id
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath $manifest }
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','build-started')
    $dot = [char]0xb7
    Run-Palette "New tab with Palette PowerShell $dot Local"
    $local = Wait-Until 'new PowerShell pane' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Run-Palette ('Find running commands' + [char]0x2026)
    $field = Wait-PickerEditor $search 'open the running command picker'
    $filter = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    # The first build finished immediately. The next one is held open until
    # replacement.vt arrives, even though OSC 7 has since changed the folder.
    $filter.SetValue('slower:1h build')
    $null = Wait-Until 'a high slowdown threshold hides the build and its actions' {
        (Find-Element 'No matching running commands') -and !(Find-Element 'Notify when selected command finishes')
    }
    $filter.SetValue("slower:1ms is:unwatched $query")
    Press-Key 0x75 # F6
    $null = Wait-CheckBox $fuzzy On
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $rows = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $null = Wait-Until 'the background SSH build shows its slowdown in fuzzy search' {
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $rows) |
            Where-Object { $_.Current.Name -like "Pane $remote *build    *over median*" } | Select-Object -First 1
    }
    Invoke-Button (Wait-Until 'watch the slower build' { Find-Element 'Notify when selected command finishes' $button })
    $null = Wait-Until 'the build leaves the unwatched list' { Find-Element 'No matching running commands' }
    $filter.SetValue("is:watched slower:1ms $query")
    Invoke-Button (Wait-Until 'disarm the same slower build' { Find-Element 'Cancel selected command notification' $button })
    $null = Wait-Until 'the build leaves the watched list' { Find-Element 'No matching running commands' }
    Wait-Focus $local
    $filter.SetValue($query)
    Click-RunningTool 'Show recent command output'
    $null = Wait-Until 'preview of the original build' { Find-Element 'Hide recent command output' }
    Open-RunningFolder
    Visit-NestedReport
    Assert-RunningSearch
    $null = Wait-Until 'Back restores the original preview' {
        (Find-Element 'Hide recent command output' $button) -and (Find-Element $folder $button)
    }

    Open-RunningFolder
    $wire = [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $State 'replacement.vt')))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$wire)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','replacement-started')
    Click-RunningTool $back
    Assert-RunningSearch
    $null = Wait-Until 'the replacement has no inherited preview or trusted working directory' {
        (Find-Element 'Show recent command output' $button) -and !(Find-Element $folder $button) -and
            !(Find-Element 'Open shell in running command directory' $button) -and
            !(Find-Element 'Hide recent command output' $button)
    }
    $field = Wait-PickerEditor $search 'filter the replacement command'
    $filter = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $filter.SetValue('slower:1ms build')
    $null = Wait-Until 'a different command has no previous run' { Find-Element 'No matching running commands' }
    $filter.SetValue('faster:1ms')
    $null = Wait-Until 'faster stays literal for an unfinished command' { Find-Element 'Show recent command output' $button }
    Press-Key 0x1b
    $null = Wait-Until 'Escape closes the restored picker' { !(Find-Element $search) }
    Wait-Focus $local

    # The original build has finished. The newer result has a foreign OSC 7
    # authority pointing at the same path and must not inherit the Files action.
    $history = 'Search commands across panes'
    $open = 'Open command directory in Files'
    $terms = 'exit:0 out:part'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $ssh = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
    $sep = " $dot "
    $source = "Pane $remote$sep$($ssh.user)@$($ssh.host):$($ssh.port)${sep}palette-ssh${sep}exit 0$sep"
    $foreign = "${source}part-X${sep}review"
    $second = "2 of 2$sep"
    Run-Palette ('Find command history' + [char]0x2026)
    $field = Wait-PickerEditor $history 'search the two completed SSH commands from PowerShell'
    $field.GetCurrentPattern($value).SetValue($terms)
    $null = Wait-Until 'the newest output result cannot open a foreign folder' {
        (Find-Element $foreign $button -Visible) -and (Test-BuildHit '') -and
            !(Find-Element $open $button)
    }
    Press-Key 0x73 # F4
    $null = Wait-Until 'F4 rejects the foreign directory without leaving history' {
        (Find-Element 'No usable working directory for this command.') -and (Find-Element $history)
    }
    Wait-Focus $local
    Press-Key 0x28 # Down selects the older build.
    $null = Wait-Until 'the original build offers Files' { Find-Element $open $button -Visible }
    Click-RunningTool 'Next output match'
    $null = Wait-Until 'the second build output marker is selected' { Test-BuildHit $second }
    Click-RunningTool $open
    Wait-Focus $remote
    $null = Wait-Until 'Files uses the completed build directory rather than the later OSC 7 path' {
        (Find-Element '/srv/Project One') -and (Find-Element 'build.txt' $button) -and !(Find-Element $history)
    }
    Visit-NestedReport
    $field = Wait-PickerEditor $history 'return to completed commands'
    Wait-Focus $local
    $null = Wait-Until 'Back restores the exact output query and second hit on the older result' {
        $field.GetCurrentPattern($value).Current.Value -ceq $terms -and (Find-Element $foreign $button) -and
            (Test-BuildHit $second) -and (Find-Element $open $button -Visible)
    }
    Press-Key 0x26 # Up selects the foreign command again.
    $null = Wait-Until 'Files is no longer offered after moving away from the build' {
        (Find-Element $foreign $button) -and !(Find-Element $open $button)
    }
} finally {
    Close-FixtureApp $app
}
