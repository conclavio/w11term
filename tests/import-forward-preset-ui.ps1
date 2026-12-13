[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/forward-http.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$fingerprint = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'.host_key
$aliasName = 'imported-loopback'
$importedPort = [int][IO.File]::ReadAllText((Join-Path $State 'local-port'))
$manualPort = [int][IO.File]::ReadAllText((Join-Path $State 'manual-port'))
$localPort = $importedPort
$remotePort = [int][IO.File]::ReadAllText((Join-Path $State 'target-port'))
$wildcard = [int][IO.File]::ReadAllText((Join-Path $State 'wildcard-port'))
$token = [IO.File]::ReadAllText((Join-Path $State 'token'))
$ports = Join-Path $State 'client-ports'
$loopback = [Net.IPAddress]::Loopback
$preset = "Windows $localPort " + [char]0x2192 + " remote $remotePort"
$use = 'Use saved forward' + [char]0x2026
$action = 'Forward a local port' + [char]0x2026
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$text = [System.Windows.Automation.ControlType]::Text
$menu = [System.Windows.Automation.ControlType]::MenuItem
$valuePattern = [System.Windows.Automation.ValuePattern]::Pattern

function Click([string]$Name, $Type = $button) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $entry = Find-Element $Name $Type
        if ($entry -and $entry.Current.IsEnabled) { $entry }
    })
}
function Elements($Type) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $Type)
    $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)
}
function Preview-Diagnostics {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $pathBox = Find-Element 'OpenSSH config path' $edit
    $path = if ($pathBox) { $pathBox.GetCurrentPattern($valuePattern).Current.Value }
    $preview = Find-Element 'Preview hosts' $button
    $enabled = if ($preview) { $preview.Current.IsEnabled } else { 'absent' }
    $aliasPicker = Find-Element 'Host alias' ([System.Windows.Automation.ControlType]::ComboBox)
    $selection = if ($aliasPicker) {
        $aliasPicker.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection() | ForEach-Object { $_.Current.Name }
    }
    $labels = @(Elements $text | ForEach-Object { $_.Current.Name } | Where-Object { $_ } | Select-Object -Last 24)
    return ("Window {0}; config '{1}'; Preview hosts enabled: {2}; selected alias '{3}'; expected '{4}'; UI text: {5}" -f $root.Current.BoundingRectangle, $path, $enabled, ($selection -join ', '), $preset, ($labels -join ' | '))
}
function Field([string]$Name) {
    (Wait-Until $Name { Find-Element $Name $edit }).GetCurrentPattern($valuePattern)
}
function Select-Keyless {
    $auth = Wait-Until 'authentication selector with Windows SSH agent selected' {
        foreach ($combo in (Elements ([System.Windows.Automation.ControlType]::ComboBox))) {
            $selection = $combo.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            if ($selection.Count -and $selection[0].Current.Name -eq 'Windows SSH agent') { return $combo }
        }
    }
    $auth.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    $choice = Wait-Until 'keyless loopback authentication' {
        Find-Element 'None (keyless server)' ([System.Windows.Automation.ControlType]::ListItem)
    }
    $choice.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'keyless authentication selected in the profile editor' {
        $current = Find-Element 'Authentication' ([System.Windows.Automation.ControlType]::ComboBox)
        if ($current) {
            $selected = $current.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq 'None (keyless server)'
        }
    }
}
function Saved-Profile { ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.$aliasName }
function Assert-OnlyPair {
    $pairs = @( (Saved-Profile).local_forwards )
    if ($pairs.Count -ne 1 -or $pairs[0].local_port -ne $localPort -or $pairs[0].remote_port -ne $remotePort) {
        throw "Unexpected saved forwarding presets: $($pairs | ConvertTo-Json -Compress)"
    }
}
function Apply-Preset {
    Click $use
    Click $preset $menu
    $route = "Windows 127.0.0.1:$localPort " + [char]0x2192 + " remote 127.0.0.1:$remotePort"
    $null = Wait-Until 'preset fills both draft fields and previews the route' {
        (Field 'Remote localhost port').Current.Value -ceq "$remotePort" -and
            (Field 'Windows local port').Current.Value -ceq "$localPort" -and (Find-Element $route $text)
    }
    if (Find-Element "Stop forwarding port $localPort" $button) { throw 'Selecting a preset created a listener' }
    Expect-Refused $localPort
}

for ($launch = 1; $launch -le 2; $launch++) {
    $source = if ($launch -eq 1) { @('--demo') } else { @('--profile',$aliasName) }
    $argsForGui = @('--profiles',('"' + $profiles + '"'),'--cols','86','--rows','15') + $source
    $log = Join-Path $State 'gui.log'
    $app = Start-Process -FilePath $Gui -ArgumentList $argsForGui -WindowStyle Hidden -PassThru -RedirectStandardError $log
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        if ($launch -eq 1) {
            Run-Palette 'Settings'
            Click ('Import OpenSSH config' + [char]0x2026)
            $configPath = Join-Path $State 'config'
            # Preview starts enabled for ~/.ssh/config. Observing it disable and
            # re-enable proves the app processed the path change before invoking it.
            (Field 'OpenSSH config path').SetValue('')
            $null = Wait-Until 'empty path disables Preview hosts' {
                $preview = Find-Element 'Preview hosts' $button
                $preview -and !$preview.Current.IsEnabled
            }
            (Field 'OpenSSH config path').SetValue($configPath)
            $null = Wait-Until 'fixture config path enables Preview hosts' {
                $preview = Find-Element 'Preview hosts' $button
                $box = Find-Element 'OpenSSH config path' $edit
                $preview -and $preview.Current.IsEnabled -and $box -and $box.GetCurrentPattern($valuePattern).Current.Value -ceq $configPath
            }
            Click 'Preview hosts'
            $null = Wait-Until 'supported endpoints in import preview' { Find-Element $preset $text }
            $null = Wait-Until 'warning identifies the unsupported wildcard bind' {
                (Elements $text) | Where-Object { $_.Current.Name.Contains('LocalForward') -and $_.Current.Name.Contains("*:$wildcard") }
            }
            if (Saved-Profile) { throw 'Preview saved a profile before confirmation' }
            Click 'Save profile'
            $null = Wait-Until 'saved imported profile' { Find-Element "Saved profile $aliasName" $text }
            Assert-OnlyPair
            Expect-Refused $localPort
            Expect-Refused $wildcard
            # The imported config defaults to the Windows agent. Configure the
            # real keyless test peer and its fingerprint in the regular editor.
            Run-Palette 'Settings'
            Click "Edit profile $aliasName"
            Select-Keyless
            Set-NativeExpansion 'Connection settings' $true
            (Field 'Host fingerprint').SetValue($fingerprint)
            $null = Wait-Until 'the editor displays the fixture host fingerprint' {
                (Field 'Host fingerprint').Current.Value -ceq $fingerprint
            }
            Click 'Save profile changes'
            # Await commit feedback before opening the catalog. ReadAllText can
            # otherwise deny delete sharing while the editor replaces that file.
            $null = Wait-Until 'keyless profile save completed' { Find-Element 'Changes saved.' $text }
            $saved = Saved-Profile
            if ($saved.auth -cne 'none' -or $saved.host_key -cne $fingerprint) {
                throw "The editor saved the wrong authentication or fingerprint for $aliasName"
            }
            Assert-OnlyPair

            Set-NativeExpansion 'Saved local forwards' $true
            $removeImported = "Remove $preset"
            $null = Wait-Until 'imported pair has a Remove action' { Find-Element $removeImported $button }
            $windowsPort = Field 'Saved forward Windows port'
            (Field 'Saved forward remote port').SetValue("$remotePort")
            $windowsPort.SetValue("$manualPort")
            $null = Wait-Until 'manual pair can be added' {
                (Find-Element 'Add saved forward' $button).Current.IsEnabled
            }
            $windowsPort.SetValue('0')
            $null = Wait-Until 'zero cannot be saved as a port' {
                $add = Find-Element 'Add saved forward' $button
                $add -and !$add.Current.IsEnabled
            }
            $windowsPort.SetValue("$importedPort")
            $null = Wait-Until 'the existing pair still cannot be added' {
                $add = Find-Element 'Add saved forward' $button
                $add -and !$add.Current.IsEnabled -and $windowsPort.Current.Value -ceq "$importedPort" -and
                    (Find-Element 'This port pair is already in Saved local forwards.' $text) -and
                    !(Find-Element 'Save profile changes' $button).Current.IsEnabled
            }
            Click 'Clear ports'
            $null = Wait-Until 'clearing a duplicate leaves the imported pair available' {
                (Find-Element $removeImported $button) -and (Find-Element 'Save profile changes' $button).Current.IsEnabled -and
                    $windowsPort.Current.Value -ceq '' -and (Field 'Saved forward remote port').Current.Value -ceq ''
            }
            (Field 'Saved forward remote port').SetValue("$remotePort")
            $windowsPort.SetValue("$manualPort")
            Click 'Add saved forward'
            $localPort = $manualPort
            $preset = "Windows $localPort " + [char]0x2192 + " remote $remotePort"
            $null = Wait-Until 'the manually entered pair is staged' { Find-Element "Remove $preset" $button }
            $localPort = $importedPort
            Assert-OnlyPair
            Click $removeImported
            $null = Wait-Until 'imported pair has been removed from the draft' {
                !(Find-Element $removeImported $button)
            }
            Set-NativeExpansion 'Saved local forwards' $false
            Click 'Save profile changes'
            $null = Wait-Until 'edited pairs saved with the profile' { Find-Element 'Changes saved.' $text }
            $localPort = $manualPort
            Assert-OnlyPair
            Expect-Refused $importedPort
            Expect-Refused $localPort
            continue
        }
        $pane = ((Control @('list')).sessions | Where-Object label -eq $aliasName).id
        $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','ready')
        $generation = ((Control @('list')).sessions | Where-Object id -eq $pane).connection_generation
        Expect-Refused $localPort
        Run-Palette $action
        Apply-Preset
        Click 'Start forwarding'
        $null = Wait-Until 'explicitly started saved port' { Find-Element "Stop forwarding port $localPort" $button }
        $client = Open-Client $localPort
        Confirm-HttpEcho $client
        Expect-Refused $wildcard
        Expect-Refused $importedPort
        [IO.File]::Delete([IO.File]::ReadAllText((Join-Path $State 'disconnect-gate')))
        Expect-Closed $client
        $null = Wait-Until 'same imported pane on a new SSH transport' {
            $s = (Control @('list')).sessions | Where-Object id -eq $pane
            $s.connection_generation -gt $generation -and $s.label -eq $aliasName
        }
        Expect-Refused $localPort
        Picker-Query $aliasName
        Press-Key 13
        Wait-Focus $pane
        Run-Palette $action
        Apply-Preset
        Assert-OnlyPair
    } catch {
        $failure = "$_ on launch $launch at $($_.ScriptStackTrace)"
        if ($launch -eq 1 -and !$app.HasExited) {
            try { $failure += [Environment]::NewLine + (Preview-Diagnostics) }
            catch { $failure += [Environment]::NewLine + "Preview diagnostics unavailable: $_" }
        }
        throw $failure
    } finally {
        Close-FixtureApp $app
    }
}
