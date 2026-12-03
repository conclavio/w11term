[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profilePath = Join-Path $State 'profiles.json'
$profiles = ([IO.File]::ReadAllText($profilePath) | ConvertFrom-Json).profiles
$button = [System.Windows.Automation.ControlType]::Button
$before = $profiles.'reference-ssh'
$after = $profiles.'comparison-ssh'
$beforeLabel = "$($before.user)@$($before.host):$($before.port)"
$afterLabel = "$($after.user)@$($after.host):$($after.port)"
$beforeWire = [IO.File]::ReadAllText((Join-Path $State 'before-wire'))
$afterWire = [IO.File]::ReadAllText((Join-Path $State 'after-wire'))
$beforeFile = [IO.File]::ReadAllText((Join-Path $State 'before-file'))

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Text-In([string]$Name, [string]$Text) {
    $item = Find-Element $Name
    if ($item) {
        $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains($Text)
    }
}

function Open-FilePreview([string]$ExpectedLine) {
    Run-Palette 'Open files here'
    Click 'config.txt'
    Invoke-SftpEntryAction ('Preview text' + [char]0x2026)
    $null = Wait-Until "file preview contains '$ExpectedLine'" { Text-In 'File contents' $ExpectedLine }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profilePath + '"'),'--profile','reference-ssh') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $source = ((Control @('list')).sessions | Where-Object label -eq 'reference-ssh').id
    $null = Control @('wait-for-text','--pane',"$source",'--timeout','15','src/trace.rs')
    Open-FilePreview 'pinned on first host'
    Click 'Set as window reference'
    $null = Wait-Until 'the source preview identifies the window reference' {
        (Get-NativeTextLabels) -like "Window reference  $beforeLabel* /shell directory/config.txt"
    }
    [IO.File]::WriteAllText($beforeFile, 'changed on the first host')
    Click 'Close preview'
    $target = (Control @('open','--profile','comparison-ssh','--activate')).pane
    Wait-Focus $target
    $null = Control @('wait-for-text','--pane',"$target",'--timeout','15','src/trace.rs')
    $null = Control @('close-pane','--pane',"$source")
    Open-FilePreview 'live on second host'
    $beforeCapture = [IO.File]::ReadAllText($beforeWire)
    $afterCapture = [IO.File]::ReadAllText($afterWire)
    Click 'Compare with window reference'
    $null = Wait-Until 'the comparison identifies both captured files and their distinct SSH destinations' {
        $labels = Get-NativeTextLabels
        ($labels -like "Reference  $beforeLabel* /shell directory/config.txt") -and
            ($labels -like "Current preview  $afterLabel* /shell directory/config.txt") -and
            (Text-In 'Text differences' 'pinned on first host') -and
            (Text-In 'Text differences' 'live on second host') -and
            !(Text-In 'Text differences' 'changed on the first host')
    }
    if ([IO.File]::ReadAllText($beforeWire) -cne $beforeCapture -or
        [IO.File]::ReadAllText($afterWire) -cne $afterCapture) {
        throw 'Comparing the captured previews contacted SSH'
    }
    Click 'Return to preview'
    Click 'Clear window reference'
    $null = Wait-Until 'clearing removes the old reference from the open preview' {
        !(Find-Element 'Compare with window reference' $button)
    }
    Click 'Set as window reference'
    Click 'Compare with window reference'
    $null = Wait-Until 'comparison uses the new reference in the same preview' {
        Find-Element 'The current preview matches the reference.'
    }
} finally {
    Close-FixtureApp $app
}
