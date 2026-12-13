# Runs twice against one temporary profile catalog and the fixture's loopback SSH listener.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$profiles = Join-Path $State 'profiles.json'
$sshName = 'palette-ssh'
$localName = 'Palette PowerShell'
$ssh = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.$sshName
$sshLabel = "$sshName    $($ssh.user)@$($ssh.host):$($ssh.port)"
$localLabel = "$localName " + [char]0xb7 + ' Local'
$button = [System.Windows.Automation.ControlType]::Button
$menuItem = [System.Windows.Automation.ControlType]::MenuItem

function Click([string]$Name, [System.Windows.Automation.ControlType]$Type) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $Type
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Settings {
    Click 'Tab menu' $button
    Click 'Settings' $menuItem
}
function Select-StartupProfile([string]$Choice) {
    Click 'Startup profile, Terminal lab' $button
    Click $Choice $menuItem
    # A successful save publishes the selected name. Wait for that before
    # opening the catalog, so the fixture cannot hold the file during replacement.
    $owners = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $texts = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Text)
    $null = Wait-Until "Startup selector shows '$Choice'" {
        $current = Find-Element "Startup profile, $Choice" $button
        if ($current) { return $current }
        $saveError = $owners.FindAll([System.Windows.Automation.TreeScope]::Descendants, $texts) |
            ForEach-Object { $_.Current.Name } | Where-Object { $_ -like 'Could not set startup profile*' }
        if ($saveError) { throw "Startup selection failed with '$saveError'" }
    }
    $startupName = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).startup_profile
    if ($startupName -cne $localName) { throw "Startup catalog contains '$startupName' rather than '$localName'" }
}
function Wait-SettingsOrder([string]$First, [string]$Second) {
    $null = Wait-Until "Settings to show '$First', '$Second', and disabled end controls" {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $condition = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        $rows = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)
        $up = @($rows | Where-Object { $_.Current.Name -clike 'Move * up' })
        $down = @($rows | Where-Object { $_.Current.Name -clike 'Move * down' })
        # Windows can also offer discovered local shells after these saved profiles.
        if ($up.Count -lt 2 -or $up.Count -ne $down.Count -or
            $up[0].Current.Name -cne "Move $First up" -or $up[1].Current.Name -cne "Move $Second up") { return $false }
        for ($i = 0; $i -lt $up.Count; $i++) {
            if ($up[$i].Current.IsEnabled -ne ($i -gt 0) -or
                $down[$i].Current.IsEnabled -ne ($i -lt $down.Count - 1)) { return $false }
        }
        $up[0].Current.BoundingRectangle.Top -lt $up[1].Current.BoundingRectangle.Top
    }
}
function Set-ProfileFilter([string]$Query) {
    $edit = [System.Windows.Automation.ControlType]::Edit
    $filter = Wait-Until 'profile filter in Settings' { Find-Element 'Filter profiles' $edit }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}
function Launch-FromMenu([string]$First, [string]$Last, [string]$Choice) {
    Click 'New tab' $button
    $null = Wait-Until "the + menu to display '$First' above '$Last'" {
        $top = Find-Element $First $menuItem
        $bottom = Find-Element $Last $menuItem
        $top -and $bottom -and $top.Current.BoundingRectangle.Height -gt 0 -and
            $bottom.Current.BoundingRectangle.Height -gt 0 -and
            $top.Current.BoundingRectangle.Top -lt $bottom.Current.BoundingRectangle.Top
    }
    Click $Choice $menuItem
}
function Active-Pane([string]$Name) {
    Wait-Until "active pane for '$Name'" {
        $match = @((Control @('list')).sessions | Where-Object { $_.active -and $_.label -ceq $Name })
        if ($match.Count -eq 1) { $match[0].id }
    }
}

for ($launch = 1; $launch -le 2; $launch++) {
    # Only the saved catalog is shared between launches.
    $env:W11TERM_DATA_DIR = Join-Path $State "data-$launch"
    $env:W11TERM_SETTINGS_PATH = Join-Path $State "appearance-$launch.json"
    $arguments = @('--profiles',('"' + $profiles + '"'))
    if ($launch -eq 1) { $arguments += '--demo' }
    $app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        if ($launch -eq 1) {
            Launch-FromMenu $sshLabel $localLabel $localLabel
            $local = Active-Pane $localName
            $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
            Settings
            Wait-SettingsOrder $sshName $localName
            Set-ProfileFilter ("^palette pltssh :$($ssh.port)" + '$ !local')
            $null = Wait-Until 'filter keeps the SSH row and hides the neighboring local profile' {
                (Find-Element "Move $sshName down" $button) -and
                    !(Find-Element "Edit local profile $localName" $button)
            }
            Click "Move $sshName down" $button
            $null = Wait-Until 'the filtered move uses the full profile order' {
                $up = Find-Element "Move $sshName up" $button
                $up -and $up.Current.IsEnabled
            }
            Set-ProfileFilter ''
            Wait-SettingsOrder $localName $sshName

            # Keep this row's original action while another writer restores SSH first.
            $stale = Find-Element "Move $localName down" $button
            $catalog = Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json
            $catalog.profile_order = @($sshName, $localName) + @(
                $catalog.profile_order | Where-Object { $_ -cne $sshName -and $_ -cne $localName }
            )
            $external = $catalog | ConvertTo-Json -Depth 16
            [IO.File]::WriteAllText($profiles, $external)
            Invoke-Button $stale
            $errorText = "Could not move ${localName}: Profile order changed on disk; refresh before moving. Review the current order and try again."
            $null = Wait-Until 'the stale move to report the competing catalog edit' {
                Find-Element $errorText ([System.Windows.Automation.ControlType]::Text)
            }
            Wait-SettingsOrder $sshName $localName
            if ([IO.File]::ReadAllText($profiles) -cne $external) { throw 'The stale move rewrote the catalog' }
            Click "Move $sshName down" $button
            Wait-SettingsOrder $localName $sshName
            Select-StartupProfile $localLabel
            Set-ProfileFilter 'is:startup type:local'
            $null = Wait-Until 'the startup profile is searchable as soon as it changes' {
                (Find-Element "Edit local profile $localName" $button) -and !(Find-Element "Edit profile $sshName" $button)
            }
            Set-ProfileFilter ''
        } else {
            $startup = Active-Pane $localName
            $null = Control @('wait-for-text','--pane',"$startup",'--timeout','15','PS ')
            if (@((Control @('list')).sessions).Count -ne 1) { throw 'Expected only the startup profile on implicit launch' }
            Settings
        }
        Wait-SettingsOrder $localName $sshName
        if ($launch -eq 1) {
            Click "Pin $sshName to New Tab" $button
            $null = Wait-Until 'pinned state for the SSH profile' {
                Find-Element "Unpin $sshName from New Tab" $button
            }
            Launch-FromMenu $sshLabel 'Other profiles' $sshLabel
            $remote = Active-Pane $sshName
            $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
            foreach ($c in 'ordered-ssh'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
            $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','ordered-ssh')
        } else {
            $null = Wait-Until 'SSH pin survives restart' {
                Find-Element "Unpin $sshName from New Tab" $button
            }
            Set-ProfileFilter 'is:pinned type:ssh'
            $null = Wait-Until 'the saved SSH pin matches after a restart' {
                (Find-Element "Unpin $sshName from New Tab" $button) -and !(Find-Element "Edit local profile $localName" $button)
            }
            Set-ProfileFilter ''
            Wait-SettingsOrder $localName $sshName
            Invoke-Button (Get-NativeMenuAction 'New tab' $localLabel -Submenu 'Other profiles')
            $other = Active-Pane $localName
            if ($other -eq $startup) { throw 'The Other profiles menu did not start a new local shell' }
            $null = Control @('wait-for-text','--pane',"$other",'--timeout','15','PS ')
            $tab = [System.Windows.Automation.ControlType]::TabItem
            $settingsTab = Wait-Until 'existing Settings tab' { Find-Element 'Settings' $tab }
            $settingsTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
            Click "Unpin $sshName from New Tab" $button
            $null = Wait-Until 'unpinned state for the SSH profile' {
                Find-Element "Pin $sshName to New Tab" $button
            }
            Launch-FromMenu $localLabel $sshLabel $localLabel
            $local = Active-Pane $localName
            $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
            foreach ($c in "'ordered-local-' + (40+2)".ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
            Press-Key 13
            $null = Control @('wait-for-text','--pane',"$local",'--timeout','10','ordered-local-42')
        }
    } finally {
        Close-FixtureApp $app
    }
}
