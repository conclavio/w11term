Add-Type -Path (Join-Path $PSScriptRoot 'save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = Join-Path $State 'exports'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_EXPORT_SMOKE_DIR)

function Save-OpenTerminalText([string]$Title, [string]$Name) {
    Click ($Title + [char]0x2026)
    $dialog = Wait-Until $Title { Find-OwnedDialog $Title }
    Set-ExportFixtureName $dialog $Name
    $null = Wait-Until "publish $Name" { [FixtureDialog]::ClickButton($dialog, 1) }
    $path = Join-Path $env:W11TERM_EXPORT_SMOKE_DIR $Name
    $null = Wait-Until "saved $Name" { [IO.File]::Exists($path) }
    [IO.File]::ReadAllText($path, [Text.UTF8Encoding]::new($false, $true))
}

function Assert-OpenTerminalSave([string]$Saved, [string]$Draft) {
    if (!$Saved -or $Saved -cne ($Draft -replace '\r\n?', "`n")) {
        throw 'The saved Open Terminal text differs from the staged evidence'
    }
}
