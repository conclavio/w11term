param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.interaction = @{tabSidebar=$true; restoreWindowOnTabSwitch=$false}
$keymap.shortcuts.split_right = 'F13'
$keymap.shortcuts.mark_source_read = 'F14'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$dot = " $([char]0xb7) "
$esc = [string][char]27

function Send-Notices([int]$Pane, [string]$Text) {
    $bytes = [Text.Encoding]::UTF8.GetBytes("notification-fixture:$Text")
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',[Convert]::ToBase64String($bytes))
}
function Wait-Badge([int]$Pane, [string]$Status) {
    $name = "Sidebar pane $Pane" + $dot + 'palette-ssh'
    Wait-Until "$name with status '$Status'" {
        $row = Find-Element $name $button -Visible
        if ($row -and $row.Current.ItemStatus -ceq $Status) { $row }
    }
}
function Expand-Panes([int]$Number) {
    Invoke-Button (Wait-Until "expand split $Number" {
        Find-Element "Show 2 panes in tab $Number" $button -Visible
    })
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','110','--rows','25') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $left = (Wait-Until 'first SSH shell' { Sessions | Where-Object active }).id
    Wait-Text $left 'ready'
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern).Resize(1130 * $scale, 510 * $scale)
    Press-Key 0x7c
    $right = (Wait-Until 'second SSH shell' { Sessions | Where-Object { $_.active -and $_.id -ne $left } }).id
    Wait-Text $right 'ready'
    $null = Control @('zoom-pane','--pane',"$right",'--on')
    $localPane = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $localPane
    Send-Notices $left "$esc]99;i=one:a=report;Alpha$esc\$esc]99;i=two:a=report;Beta$esc\"
    Send-Notices $right "$esc]99;i=one:a=report;Gamma$esc\"
    $null = Wait-Until 'three notices in the inbox' { Find-Element 'Attention inbox, 3 unread' $button }
    Expand-Panes 1
    $null = Wait-Badge $right 'Last focused, zoomed, 1 unread alert'
    $row = Wait-Badge $left '2 unread alerts'
    Wait-Focus $localPane
    Invoke-Button $row
    Wait-Focus $left
    $null = Wait-Badge $left 'Selected, zoomed, 2 unread alerts'
    $null = Control @('zoom-pane','--pane',"$left",'--off')
    $null = Control @('focus-pane','--pane',"$localPane")
    $null = Control @('move-pane','--pane',"$left",'--target-pane',"$localPane",'--direction','left')
    Expand-Panes 2
    Invoke-Button (Wait-Badge $left '2 unread alerts')
    Wait-Focus $left
    Press-Key 0x7d # Mark only this source read.
    $null = Wait-Badge $left 'Selected'
    $null = Wait-Until 'the other pane still has an unread alert' {
        Find-Element 'Attention inbox, 1 unread' $button
    }
} finally {
    Close-FixtureApp $app
}
