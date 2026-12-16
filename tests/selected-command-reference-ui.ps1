param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$keymap.shortcuts.lookup_command_in_view = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$catalog = Join-Path $env:W11TERM_DATA_DIR 'command-reference/pages'
foreach ($platform in 'linux','windows') {
    $pages = Join-Path $catalog $platform
    $null = [IO.Directory]::CreateDirectory($pages)
    $label = if ($platform -ceq 'linux') { 'Linux' } else { 'Windows' }
    [IO.File]::WriteAllText((Join-Path $pages 'git-log.md'), "# $label Git review manual`n`n> Review Git history.`n")
    [IO.File]::WriteAllText((Join-Path $pages 'fleet-report.md'), "# $label fleet runbook`n`n> Investigate a fleet outage.`n")
}

$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$command = 'sudo -n /usr/bin/git log -5 --note=' + ('r' * 108) + '/end'

function Lookup-Selection([string]$Text) {
    Select-NativeTerminalText 'palette-ssh' $Text
    Invoke-NativeMenuAction 'Tab menu' 'Look up selected command' -Submenu 'Terminal'
}

function Reference-Query {
    $field = Find-Element 'Search command reference' $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh','--cols','160') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Text $remote 'selection-reference-ready'
    function Scroll-ManualPane([double]$Percent, [string]$Marker) {
        $document = Wait-Until 'SSH command document' {
            Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh') ([System.Windows.Automation.ControlType]::Document)
        }
        $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern).SetScrollPercent(-1, $Percent)
        $null = Wait-Until "visible output contains '$Marker'" {
            $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).GetVisibleRanges()[0].GetText(-1).Contains($Marker)
        }
    }
    Wait-Focus $remote
    Scroll-ManualPane 0 'earlier manual output'
    Press-Key 0x7c # F13 resolves the earlier reported command without selecting its text.
    $null = Wait-Until 'older Git subcommand opens offline without its private arguments' {
        (Find-Element 'Linux Git review manual') -and (Reference-Query) -ceq 'git-log'
    }
    Invoke-Button (Find-Element 'Close command reference' $button)
    $null = Wait-Until 'earlier manual closes' { !(Find-Element 'Search command reference' $edit) }
    Scroll-ManualPane 100 'selection-reference-ready'
    $action = 'Look up manual for command in view'
    $field = Open-Palette $action
    $field.GetCurrentPattern($value).SetValue($action)
    Invoke-PaletteResult "$action    F13"
    $null = Wait-Until 'the live edge uses the latest visible completion' {
        (Find-Element 'Linux fleet runbook') -and (Reference-Query) -ceq 'fleet-report'
    }
    Invoke-Button (Find-Element 'Close command reference' $button)
    $null = Wait-Until 'latest manual closes' { !(Find-Element 'Search command reference' $edit) }

    Lookup-Selection $command
    $null = Wait-Until 'the full SSH selection resolves to the Linux subcommand manual' {
        (Find-Element 'Linux Git review manual') -and (Reference-Query) -ceq 'git-log'
    }

    Select-NativeComboItem 'Command reference platform' 'Windows'
    $field = Find-Element 'Search command reference' $edit
    $field.GetCurrentPattern($value).SetValue('fleet outage')
    $null = Wait-Until 'the manual platform override is in use' {
        (Find-Element 'Windows fleet runbook') -and (Reference-Query) -ceq 'fleet outage'
    }

    Lookup-Selection $command
    $null = Wait-Until 'a new selected lookup respects the explicit Windows override' {
        (Find-Element 'Windows Git review manual') -and (Reference-Query) -ceq 'git-log'
    }

    Lookup-Selection 'fleet outage'
    $null = Wait-Until 'selected task text still searches the chosen platform' {
        (Find-Element 'Windows fleet runbook') -and (Reference-Query) -ceq 'fleet outage'
    }

    Invoke-Button (Find-Element 'Close command reference' $button)
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Text $local 'PS '
    Wait-Focus $local
    # Leave the command on the input line without pressing Enter.
    $pipeline = 'Write-Output 1 | Sort-Object | Select-Object'
    $null = Control @('send-text','--pane',"$local",'--no-paste',$pipeline)
    try { Wait-Text $local $pipeline } catch {
        $screen = (Control @('get-text','--pane',"$local")).text.TrimEnd()
        throw "Could not find a single-line PowerShell command. Screen was $screen"
    }
    Select-NativeTerminalText 'Palette PowerShell' $pipeline
    Invoke-NativeMenuAction 'Tab menu' 'Look up selected command' -Submenu 'Terminal'
    $null = Wait-Until 'a local PowerShell selection resolves Windows pipeline pages' {
        (Find-Element 'Write-Output') -and (Reference-Query) -ceq 'write-output' -and
            (Find-Element ('Windows ' + [char]0xb7 + ' w11term manual'))
    }
    foreach ($title in 'Select-Object','Sort-Object','Write-Output') {
        $stage = $title.ToLowerInvariant()
        Select-NativeComboItem 'Manuals on this line' ($stage + ' ' + [char]0xb7 + ' Windows')
        $null = Wait-Until 'the selected PowerShell manual and query agree' {
            (Find-Element $title) -and (Reference-Query) -ceq $stage
        }
    }
    if (!(Control @('get-text','--pane',"$local")).text.Contains($pipeline)) {
        throw 'Lookup changed the local shell input line'
    }
} finally {
    Close-FixtureApp $app
}
