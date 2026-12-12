param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.find_ssh_prompts = 'F13'
$keymap.shortcuts.next_tab = 'F14'
$keymap.shortcuts.toggle_tab_sidebar = 'F15'
$keymap.interaction = @{tabSidebar=$true; restoreWindowOnTabSwitch=$false}
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$edit = [System.Windows.Automation.ControlType]::Edit

function Wait-PromptSearch {
    $field = Wait-PickerEditor 'Find pane' 'find SSH prompts'
    $query = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $null = Wait-Until 'the live SSH prompt query' { $query.Current.Value.Trim() -ceq 'ssh:prompt' }
    return $query
}
function Wait-SidebarStatus([string]$Row, [string]$Expected) {
    $null = Wait-Until "$Row reports '$Expected'" {
        $item = Find-Element $Row $button -Visible
        $item -and $item.Current.ItemStatus -ceq $Expected
    }
}
function Wait-TabStatus([string]$Title, [string]$Expected) {
    $null = Wait-Until "tab tooltip reports '$Expected'" {
        $item = Find-Element $Title ([System.Windows.Automation.ControlType]::TabItem) -Visible
        $item -and ($item.Current.HelpText -split "`n")[0] -ceq $Expected
    }
}
function Cancel-Login([int]$Pane, [string]$Accept) {
    Wait-Focus $Pane
    $cancel = Wait-Until "selected pane $Pane asks before $Accept" {
        if ((Find-Element $Accept $button) -and !(Find-Element 'Find pane' $edit)) {
            Find-Element 'Cancel' $button -Visible
        }
    }
    Invoke-Button $cancel
    $null = Wait-Until "cancel prompt for $Pane" {
        !(Find-Element $Accept $button) -and (Control @('events','--pane',"$Pane")).restart_token
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    '"Local shell"','--cols','114','--rows','30') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $local = (Wait-Until 'local PowerShell' { Sessions | Where-Object label -eq 'Local shell' }).id
    Wait-Text $local 'PS '
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern).Resize(1130 * $scale, 520 * $scale)
    Run-Palette 'Find SSH prompts    F13' -Enter
    $query = Wait-PromptSearch
    $trust = (Control @('open','--profile','Trust host')).pane
    $null = Wait-Until 'the background host-key prompt appears without retyping' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Trust host') -and $rows[0].Contains('SSH host key required')
    }
    $trustRow = "Sidebar tab 2 $([char]0xb7) Trust host"
    Wait-SidebarStatus $trustRow 'SSH host key required'
    Wait-TabStatus 'Trust host' 'SSH host key required'
    $login = (Control @('split-pane','--pane',"$trust",'--profile','Password host','--axis','columns')).pane
    $null = Wait-Until 'both prompts appear without displaying either dialog' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and $rows[1].Contains('Password host') -and $rows[1].Contains('SSH sign-in required') -and
            !(Find-Element 'Sign in' $button) -and !(Find-Element 'Accept and save' $button)
    }
    Wait-Focus $local
    Press-Key 27
    $null = Wait-Until 'close the picker to inspect the sidebar' { !(Find-Element 'Find pane' $edit) }
    Wait-SidebarStatus $trustRow '2 SSH prompts'
    Invoke-Button (Wait-Until 'expand the background logins' { Find-Element 'Show 2 panes in tab 2' $button -Visible })
    $trustPane = "Sidebar pane $trust $([char]0xb7) Trust host"
    $loginPane = "Sidebar pane $login $([char]0xb7) Password host"
    Wait-SidebarStatus $trustPane 'Last focused, SSH host key required'
    Wait-SidebarStatus $loginPane 'SSH sign-in required'
    Wait-TabStatus 'Trust host' '2 SSH prompts'
    Press-Key 0x7e # F15
    $null = Wait-Until 'hide the expanded sidebar' { !(Find-Element $trustRow $button -Visible) }
    Post-Key 0x100 0x7d # Hold next_tab to inspect the Ctrl+Tab preview.
    $null = Wait-Until 'the tab switcher shows both prompts ahead of the focused destination' {
        $row = Find-Element "Tab 2 $([char]0xb7) Trust host" $button -Visible
        $row -and $row.Current.ItemStatus -ceq 'Selected' -and
            $row.Current.HelpText.StartsWith("2 SSH prompts $([char]0xb7) ") -and
            $row.Current.HelpText.Contains('127.0.0.1:')
    }
    Press-Key 27
    Post-Key 0x101 0x7d
    $null = Wait-Until 'dismiss tab previews' { !(Find-Element 'Switch tab' ([System.Windows.Automation.ControlType]::Text)) }
    Wait-Focus $local
    Press-Key 0x7c
    $query = Wait-PromptSearch
    $query.SetValue('ssh:prompt sign-in')
    $null = Wait-Until 'sign-in filter chooses the password prompt' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Password host')
    }
    Press-Key 13
    Cancel-Login $login 'Sign in'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Wait-TabStatus 'Password host' "1 SSH prompt $([char]0xb7) 1 offline"
    Press-Key 0x7e
    Wait-SidebarStatus $trustPane 'SSH host key required'
    Press-Key 0x7c # F13
    $null = Wait-PromptSearch
    $null = Wait-Until 'only host verification is still pending' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Trust host')
    }
    Press-Key 13
    Cancel-Login $trust 'Accept and save'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Wait-TabStatus 'Trust host' '2 SSH offline'
    foreach ($row in @($loginPane, $trustPane)) {
        $null = Wait-Until "$row clears its prompt on cancellation" {
            $item = Find-Element $row $button -Visible
            $item -and $item.Current.ItemStatus -notmatch 'required'
        }
    }
    Press-Key 0x7c
    $null = Wait-PromptSearch
    if (@(Get-PickerRows).Count) { throw 'Cancelled prompts remained in search' }
    Press-Key 27
    $null = Wait-Until 'Escape returns to PowerShell' { !(Find-Element 'Find pane' $edit) }
    Wait-Focus $local
    Type-Line "Write-Output ('search-' + 'closed')"
    Wait-Text $local 'search-closed'
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
