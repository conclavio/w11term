[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$picker = 'Search scrollback bookmarks'
$find = 'Find scrollback bookmark' + [char]0x2026

function Document {
    Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh') ([System.Windows.Automation.ControlType]::Document)
}

function Visible {
    try {
        $doc = Document
        if ($doc) {
            $pattern = $doc.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
            $pattern.GetVisibleRanges()[0].GetText(-1)
        }
    } catch {
        if ($_.Exception.GetBaseException() -isnot [System.Windows.Automation.ElementNotAvailableException]) { throw }
    }
}

function Scroll-Viewport([string]$Description, [scriptblock]$Change) {
    $null = Wait-Until $Description {
        try {
            $doc = Document
            if ($doc) {
                $scroll = $doc.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
                if ($scroll.Current.VerticallyScrollable) {
                    & $Change $scroll
                    return $true
                }
            }
        } catch {
            if ($_.Exception.GetBaseException() -isnot [System.Windows.Automation.ElementNotAvailableException]) { throw }
        }
    }
}

function Buttons {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $type = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Button)
    foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $type)) {
        if ($item.Current.IsEnabled) { $item.Current.Name }
    }
}

function Bookmark-Button([string]$Prefix) {
    Buttons | Where-Object { $_.StartsWith($Prefix) } |
        Select-Object -First 1
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','deploy-stream-ready')
    Scroll-Viewport 'scroll to oldest row' { param($scroll) $scroll.SetScrollPercent(-1, 0) }
    $null = Wait-Until 'oldest row' { (Visible) -like 'ready*' }
    Scroll-Viewport 'scroll to Alpha anchor' {
        param($scroll)
        $scroll.Scroll([System.Windows.Automation.ScrollAmount]::NoAmount, [System.Windows.Automation.ScrollAmount]::SmallIncrement)
    }
    $null = Wait-Until 'Alpha anchor' { (Visible) -like 'Deploy Alpha checkpoint*' }
    Run-Palette 'Toggle scrollback bookmark'

    Scroll-Viewport 'scroll to Omega anchor' {
        param($scroll)
        $scroll.Scroll([System.Windows.Automation.ScrollAmount]::NoAmount, [System.Windows.Automation.ScrollAmount]::SmallIncrement)
    }
    $null = Wait-Until 'Omega anchor' { (Visible) -like 'Deploy Omega checkpoint*' }
    Run-Palette 'Toggle scrollback bookmark'

    Scroll-Viewport 'return to live output' { param($scroll) $scroll.SetScrollPercent(-1, 100) }
    $null = Wait-Until 'live tail' { (Visible) -like '*deploy-stream-ready*' }
    $before = Wait-Until 'live SSH viewport' { Visible }
    Run-Palette $find
    $field = Wait-PickerEditor $picker 'Find scrollback bookmark'
    try {
        $null = Wait-Until 'both bookmark previews' {
            (Bookmark-Button 'Deploy Alpha checkpoint') -and (Bookmark-Button 'Deploy Omega checkpoint')
        }
    } catch {
        throw "$_ Visible buttons: $((Buttons) -join ', ')"
    }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $field.GetCurrentPattern($value).SetValue('missing-marker')
    $null = Wait-Until 'empty bookmark search' { Find-Element 'No matching scrollback bookmarks' }
    $query = "^deploy 'alpha' | 'omega' back$"
    $field.GetCurrentPattern($value).SetValue($query)
    $null = Wait-Until 'alternatives and the position suffix keep both marked lines' {
        (Bookmark-Button 'Deploy Alpha checkpoint') -and (Bookmark-Button 'Deploy Omega checkpoint')
    }
    Press-Key 0x70 # F1 opens syntax help.
    $null = Wait-Until 'syntax help keeps the query' {
        (Find-Element 'Scrollback bookmark search syntax') -and
            (Find-Element $picker).GetCurrentPattern($value).Current.Value -ceq $query
    }
    Press-Key 0x70
    $null = Wait-Until 'syntax help closes' { !(Find-Element 'Scrollback bookmark search syntax') }
    $null = Wait-PickerEditor $picker 'closing bookmark syntax help'
    Press-Key 27
    $null = Wait-Until 'bookmark search closes without scrolling' {
        !(Find-Element $picker) -and (Visible) -ceq $before
    }

    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','20','PS ')
    $null = Control @('send-text','--pane',"$local",'--no-paste','#markZebra')
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','markZebra')
    Run-Palette 'Toggle scrollback bookmark'
    $windowFind = 'Find bookmarks across panes' + [char]0x2026
    $windowPicker = 'Search bookmarks across panes'
    Run-Palette $windowFind
    $field = Wait-PickerEditor $windowPicker 'window bookmark search'
    $null = Wait-Until 'marked lines identify both source panes' {
        $rows = Buttons
        ($rows -like "Deploy Alpha checkpoint*Pane $pane *palette-ssh*") -and
            ($rows -like "*markZebra*Pane $local *Palette PowerShell*")
    }
    $field.GetCurrentPattern($value).SetValue('^deploy omega palette-ssh')
    $null = Wait-Until 'window search combines the line with the original profile name' {
        (Bookmark-Button 'Deploy Omega checkpoint') -and !(Bookmark-Button 'Deploy Alpha checkpoint')
    }
    Press-Key 27
    $null = Wait-Until 'Escape leaves the local tab focused' { !(Find-Element $windowPicker) }
    Wait-Focus $local
    Run-Palette $windowFind
    $field = Wait-PickerEditor $windowPicker 'reopen window bookmark search'
    $field.GetCurrentPattern($value).SetValue('^deploy omega palette-ssh')
    $null = Wait-Until 'the remote bookmark can be reached from PowerShell' {
        (Bookmark-Button 'Deploy Omega checkpoint') -and !(Bookmark-Button 'Deploy Alpha checkpoint')
    }
    Press-Key 13
    Wait-Focus $pane
    $null = Wait-Until 'the original SSH viewport begins at the chosen mark' {
        !(Find-Element $windowPicker) -and (Visible) -like 'Deploy Omega checkpoint*'
    }

    $split = (Control @('split-pane','--pane',"$pane",'--profile','Palette PowerShell','--axis','columns','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$split",'--timeout','20','PS ')
    $null = Control @('zoom-pane','--pane',"$split",'--on')
    $null = Wait-Until 'the SSH pane is hidden behind the zoomed PowerShell split' {
        $states = (Control @('list')).sessions
        ($states | Where-Object { $_.id -eq $split -and $_.active }) -and
            ($states | Where-Object { $_.id -eq $pane -and !$_.visible })
    }
    Run-Palette $windowFind
    $field = Wait-PickerEditor $windowPicker 'search the hidden SSH split'
    $field.GetCurrentPattern($value).SetValue('^deploy dplalph')
    $null = Wait-Until 'the hidden SSH split has its own matching mark' {
        Bookmark-Button 'Deploy Alpha checkpoint'
    }
    Press-Key 13
    Wait-Focus $pane
    try {
        $null = Wait-Until 'zoom follows the chosen SSH bookmark' {
            $states = (Control @('list')).sessions
            ($states | Where-Object { $_.id -eq $split -and !$_.visible }) -and
                (Visible) -like 'Deploy Alpha checkpoint*'
        }
    } catch {
        $states = (Control @('list')).sessions | Select-Object id,active,visible,cols,rows,label
        $top = [string](Visible)
        throw "$_ panes $($states | ConvertTo-Json -Compress), visible $($top.Substring(0,[Math]::Min(110,$top.Length)))"
    }
    Scroll-Viewport 'return to live output before focused search' { param($scroll) $scroll.SetScrollPercent(-1, 100) }
    $null = Wait-Until 'live after the zoomed jump' { (Visible) -like '*deploy-stream-ready*' }

    Run-Palette $find
    $field = Wait-PickerEditor $picker 'Find scrollback bookmark'
    $field.GetCurrentPattern($value).SetValue('^deploy dplalph !omega')
    $null = Wait-Until 'filtered Alpha bookmark' {
        (Bookmark-Button 'Deploy Alpha checkpoint') -and !(Bookmark-Button 'Deploy Omega checkpoint')
    }
    Press-Key 13
    $null = Wait-Until 'selected bookmark at the top of the SSH viewport' {
        !(Find-Element $picker) -and (Visible) -like 'Deploy Alpha checkpoint*'
    }
    Wait-Focus $pane
    foreach ($c in 'after-bookmark'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','10','after-bookmark')
} finally {
    Close-FixtureApp $app
}
