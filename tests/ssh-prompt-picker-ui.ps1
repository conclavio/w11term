param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.find_ssh_prompts = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$edit = [System.Windows.Automation.ControlType]::Edit

function Wait-PromptSearch {
    $field = Wait-PickerEditor 'Find pane' 'find SSH prompts'
    $query = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $null = Wait-Until 'the live SSH prompt query' { $query.Current.Value.Trim() -ceq 'ssh:prompt' }
    return $query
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
    Run-Palette 'Find SSH prompts    F13' -Enter
    $query = Wait-PromptSearch
    $trust = (Control @('open','--profile','Trust host')).pane
    $null = Wait-Until 'the background host-key prompt appears without retyping' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Trust host') -and $rows[0].Contains('SSH host key required')
    }
    $login = (Control @('open','--profile','Password host')).pane
    $null = Wait-Until 'both prompts appear without displaying either dialog' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and $rows[1].Contains('Password host') -and $rows[1].Contains('SSH sign-in required') -and
            !(Find-Element 'Sign in' $button) -and !(Find-Element 'Accept and save' $button)
    }
    Wait-Focus $local
    $query.SetValue('ssh:prompt sign-in')
    $null = Wait-Until 'sign-in filter chooses the password prompt' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Password host')
    }
    Press-Key 13
    Cancel-Login $login 'Sign in'
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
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
