param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
[IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR) | Out-Null
$placement = Join-Path $env:W11TERM_DATA_DIR 'windows.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"select_tab_1":"F8","select_tab_2":"F9"}}')

function Wait-Grid([string]$Name, [int]$Cols, [int]$Rows) {
    Wait-Until "$Name active with $Cols columns and $Rows rows" {
        (Control @('list')).sessions | Where-Object {
            $_.active -and $_.label -eq $Name -and $_.cols -eq $Cols -and $_.rows -eq $Rows
        }
    }
}

function Start-PlacementFixture([string]$Log) {
    [IO.File]::WriteAllText($placement, '{
        "palette-ssh":{"x":30,"y":40,"width":800,"height":530,"maximized":false,"cols":79,"rows":21},
        "Palette PowerShell":{"x":80,"y":65,"width":900,"height":580,"maximized":false,"cols":92,"rows":24}
    }')
    Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State $Log)
}

$app = Start-PlacementFixture 'gui.log'
try {
    $window = Wait-InputWindow
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = Wait-Grid 'palette-ssh' 79 21
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Wait-Grid 'Palette PowerShell' 92 24
    Invoke-NativeMenuAction 'Tab menu' 'Settings'
    $search = Wait-Until 'search settings' { Find-Element 'Search settings' ([System.Windows.Automation.ControlType]::Edit) -Visible }
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('window size')
    $setting = Wait-Until 'placement follows the profile by default' {
        $name = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty,'Restore window size and position on tab switch')
        $toggle = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::IsTogglePatternAvailableProperty,$true)
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.AndCondition]::new($name,$toggle))
        if ($item) {
            $pattern = $item.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
            if ($pattern.Current.ToggleState -eq 'On') { $pattern }
        }
    }
    $setting.Toggle()
    $null = Wait-Until 'placement preference is saved' {
        (Get-Content $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json).interaction.restoreWindowOnTabSwitch -eq $false
    }
    $bounds = $root.Current.BoundingRectangle
    Press-Key 0x77 # F8
    $null = Wait-Grid 'palette-ssh' 92 24
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Returning to SSH moved the window' }
    $null = Control @('resize','--pane',"$($ssh.id)",'--cols','86','--rows','22')
    $null = Wait-Grid 'palette-ssh' 86 22
    $bounds = $root.Current.BoundingRectangle
    Press-Key 0x78 # F9
    $null = Wait-Grid 'Palette PowerShell' 86 22
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'Returning to PowerShell moved the window' }
} finally {
    Close-FixtureApp $app
}

# A new window should still restore its launch profile even with tab restoration off.
$app = Start-PlacementFixture 'relaunch.log'
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'second control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $null = Wait-Grid 'palette-ssh' 79 21
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Wait-Grid 'Palette PowerShell' 79 21
} finally {
    Close-FixtureApp $app
}
