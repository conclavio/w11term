param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$before = [IO.File]::ReadAllText($profiles)
$peer = ($before | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($peer.user)@$($peer.host):$($peer.port)"
$null = [IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR)
$history = Join-Path $env:W11TERM_DATA_DIR 'recent-ssh-addresses.json'
$existing = 'former@retired.test:2222'
$replacement = "ssh://$existing"
$recent = "ssh://$endpoint"
$finder = 'Find recent SSH address' + [char]0x2026
$search = 'Search recent SSH addresses'
$quick = 'Quick connect' + [char]0x2026
$edit = [System.Windows.Automation.ControlType]::Edit
$tab = [System.Windows.Automation.ControlType]::TabItem
$value = [System.Windows.Automation.ValuePattern]::Pattern

function Write-History([string]$Address) {
    [IO.File]::WriteAllText($history, (@{ version=1; addresses=@($recent,$Address) } | ConvertTo-Json))
}
function Wait-Destination([string]$Expected) {
    $null = Wait-Until "draft address '$Expected'" {
        $field = Find-Element 'SSH destination' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $Expected
    }
}

Write-History $existing
$launch = @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '110', '--rows', '30')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control manifest' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $origin = (Sessions)[0].id
    Run-Palette $quick
    $draft = Wait-PickerEditor 'SSH destination' 'original draft'
    $draft.GetCurrentPattern($value).SetValue('unchanged@draft')
    Wait-Destination 'unchanged@draft'
    Run-Palette $finder
    $field = Wait-PickerEditor $search 'history search'
    $field.GetCurrentPattern($value).SetValue('frmr :2222$ !other')
    $null = Wait-Until 'one fuzzy login match' {
        (Find-Element $existing $button -Visible) -and !(Find-Element $recent $button)
    }
    # Another window changes the spelling of the destination. The old row
    # must refresh in place instead of invoking its replacement.
    Write-History $replacement
    $expected = [IO.File]::ReadAllText($history)
    Press-Key 13
    $null = Wait-Until 'revalidated history' { Find-Element $replacement $button -Visible }
    $null = Wait-PickerEditor $search 'stale result rejection'
    Press-Key 13
    Wait-Destination $replacement
    $null = Wait-Until 'separate review tab' { Find-Element 'Quick connect review' $tab }
    Invoke-Button (Find-Element 'Cancel' $button)
    $null = Wait-Until 'review closed independently' { !(Find-Element 'Quick connect review' $tab) }
    Run-Palette $quick
    Wait-Destination 'unchanged@draft'
    Invoke-Button (Get-NativeMenuAction 'Recent addresses' $finder -VisibleItem)
    $null = Wait-PickerEditor $search 'Quick Connect history menu'
    Press-Key 27
    $null = Wait-PickerEditor 'SSH destination' 'returning to original draft'
    Wait-Destination 'unchanged@draft'
    if ([IO.File]::ReadAllText($history) -cne $expected -or [IO.File]::ReadAllText($profiles) -cne $before -or
        @((Sessions)).Count -ne 1 -or (Sessions)[0].id -ne $origin) {
        throw 'Reviewing a recent address changed the history, profiles or SSH sessions'
    }
} finally {
    Close-FixtureApp $app
}
