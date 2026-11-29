[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'pcap-review-trace'
$edit = [System.Windows.Automation.ControlType]::Edit
$combo = [System.Windows.Automation.ControlType]::ComboBox
$selection = [System.Windows.Automation.SelectionPattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$save = 'Capture and save' + [char]0x2026
$review = 'Review packet capture'

function Click-Capture([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $sourcePane = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$sourcePane",'--timeout','15')
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    $null = Control @('focus-pane','--pane',"$sourcePane")
    Wait-Focus $sourcePane
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Set-NativeExpansion 'Network' $true
    $null = Wait-Until 'Network offers capture for literal interface names' {
        (Find-Element '4 interfaces') -and (Find-Element 'Capture packets on lo' $button) -and
            (Find-Element 'Capture packets on eth0' $button) -and
            !(Find-Element 'Capture packets on any' $button) -and
            !(Find-Element 'Capture packets on 42' $button)
    }
    Click-Capture 'Capture packets on lo'
    $null = Wait-Until 'the selected interface prefills a fresh draft' {
        $field = Find-Element 'Linux network interface' $edit
        $reviewButton = Find-Element $review $button
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'lo' -and
            $reviewButton -and $reviewButton.Current.IsEnabled -and !(Find-Element $save $button)
    }
    if ((Get-Item -LiteralPath $trace).Length -ne 0) { throw 'Opening the draft inspected the host' }

    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    $null = Wait-Until 'a different SSH connection cannot review the prefilled interface' {
        $reviewButton = Find-Element $review $button
        $reviewButton -and !$reviewButton.Current.IsEnabled -and
            (Find-Element 'Return to the SSH pane where you selected this interface, or choose an interface here.')
    }
    Click-Capture 'List capture interfaces'
    $null = Wait-Until 'discovery on another connection leaves its interface picker unselected' {
        $picker = Find-Element 'Capture interfaces' $combo
        $reviewButton = Find-Element $review $button
        $picker -and $picker.GetCurrentPattern($selection).Current.GetSelection().Count -eq 0 -and
            $reviewButton -and !$reviewButton.Current.IsEnabled
    }
    $null = Control @('focus-pane','--pane',"$sourcePane")
    Wait-Focus $sourcePane
    Click-Capture $review
    $null = Wait-Until 'the explicit review permits saving on its source connection' {
        $saveButton = Find-Element $save $button
        $saveButton -and $saveButton.Current.IsEnabled
    }

    $null = Control @('focus-pane','--pane',"$other")
    Wait-Focus $other
    $null = Wait-Until 'the other connection cannot use the reviewed plan' {
        $saveButton = Find-Element $save $button
        $saveButton -and !$saveButton.Current.IsEnabled
    }
    $field = Wait-Until 'editable interface field' { Find-Element 'Linux network interface' $edit }
    $field.GetCurrentPattern($value).SetValue('eth0')
    $null = Wait-Until 'deliberately selecting a new interface clears the previous plan' {
        $reviewButton = Find-Element $review $button
        $reviewButton -and $reviewButton.Current.IsEnabled -and !(Find-Element $save $button)
    }
    Click-Capture $review
    $null = Wait-Until 'a new plan is reviewed on the current connection' {
        $saveButton = Find-Element $save $button
        $saveButton -and $saveButton.Current.IsEnabled
    }
    $null = Control @('focus-pane','--pane',"$sourcePane")
    Wait-Focus $sourcePane
    $null = Wait-Until 'the first connection cannot save the new reviewed plan' {
        $saveButton = Find-Element $save $button
        $saveButton -and !$saveButton.Current.IsEnabled
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
