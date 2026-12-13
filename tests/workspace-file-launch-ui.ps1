[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$catalog = Join-Path $env:W11TERM_DATA_DIR 'workspaces.json'
$recipe = Join-Path $State 'shared cockpit.json'
$originalCatalog = [IO.File]::ReadAllText($catalog)
$originalRecipe = [IO.File]::ReadAllText($recipe)
$dot = [char]0xb7
$target = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'Test SSH'
$label = "Test SSH $dot $($target.user)@$($target.host):$($target.port)"
$value = [System.Windows.Automation.ValuePattern]::Pattern

foreach ($operation in 'Missing','Cancel','Save') {
    $path = if ($operation -eq 'Missing') { Join-Path $State 'missing cockpit.json' } else { $recipe }
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'),
        '--import-workspace', ('"' + $path + '"')) -WindowStyle Hidden -PassThru `
        -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'the control instance is registered' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        if ($operation -eq 'Missing') {
            $null = Wait-Until 'the workspace tab reports the missing file' {
                Get-NativeTextLabels | Where-Object { $_.StartsWith('Opening ') -and $_.Contains('missing cockpit.json') }
            }
        } else {
            $field = Wait-Until 'the workspace recipe is open for review' {
                if (Find-Element 'Review imported workspace') { Find-Element 'Imported workspace name' }
            }
            if ($field.GetCurrentPattern($value).Current.Value -cne 'Portable cockpit') {
                throw 'The import review lost the portable name'
            }
            $null = Wait-Until 'the review explains the change to inline SSH authentication' {
                Get-NativeTextLabels | Where-Object {
                    $_.StartsWith('Inline SSH credentials and device keys were omitted.')
                }
            }
            if ($operation -eq 'Cancel') {
                Invoke-Button (Find-Element 'Cancel' ([System.Windows.Automation.ControlType]::Button))
                $null = Wait-Until 'the cancelled review returns to Workspaces' { !(Find-Element 'Review imported workspace') }
            } else {
                Select-NativeComboItem 'Imported SSH profile Old SSH' $label
                $null = Wait-Until 'the review shows the replacement profile' {
                    Get-NativeTextLabels | Where-Object { $_.Contains('SSH profile Test SSH') }
                }
                $field.GetCurrentPattern($value).SetValue('')
                $null = Wait-Until 'an empty name disables Save' {
                    $save = Find-Element 'Save imported workspace'
                    $save -and !$save.Current.IsEnabled
                }
                $field.GetCurrentPattern($value).SetValue('Reviewed cockpit')
                Invoke-Button (Wait-Until 'the reviewed name enables Save' {
                    $save = Find-Element 'Save imported workspace'
                    if ($save -and $save.Current.IsEnabled) { $save }
                })
                $null = Wait-Until 'the reviewed workspace is saved' { Find-Element 'Imported workspace Reviewed cockpit' }
            }
        }
        if (@((Control @('list')).sessions | Where-Object { $_ }).Count) {
            throw 'Opening or saving the review started a terminal session'
        }
        if ($operation -ne 'Save' -and [IO.File]::ReadAllText($catalog) -cne $originalCatalog) {
            throw 'The workspace catalog changed without a save'
        }
        if ([IO.File]::ReadAllText($recipe) -cne $originalRecipe) { throw 'The portable file changed' }
    } finally {
        Close-FixtureApp $app
    }
}
