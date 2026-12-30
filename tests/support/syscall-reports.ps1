function Choose-Report([string]$Path, [string]$Trace, [switch]$Save, [string]$Side, [string]$ExpectedName) {
    $ellipsis = [char]0x2026
    if ($Side) {
        Set-NativeExpansion 'Syscall comparison capture reports' $true
        Click "Verify $($Side.ToLowerInvariant()) capture report$ellipsis"
    } else {
        Set-NativeExpansion 'Syscall capture report' $true
        if ($Save) { Click "Save capture report$ellipsis" } else { Click "Verify capture report$ellipsis" }
    }
    $title = if ($Save) { 'Save syscall capture report' } else { 'Open syscall capture report' }
    $dialog = Wait-OwnedDialog $title
    if (!$Path) {
        $null = Wait-Until 'cancel the capture report picker' { [FixtureDialog]::ClickButton($dialog, 2) }
        return
    }
    $suggestion = [IO.Path]::GetFileName($Trace) + '.json'
    $null = Wait-Until "enter the filename in '$title'" {
        if ($ExpectedName) {
            return [FixtureDialog]::SetFilename($dialog, $Path, $ExpectedName)
        }
        [FixtureDialog]::SetFilename($dialog, $Path, $suggestion) -or
            [FixtureDialog]::SetCommonDialogFilename($dialog, $Path)
    }
    $null = Wait-Until 'accept the report filename' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Open-SavedTrace([string]$Path) {
    Click ('Open syscall trace' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Open syscall trace'
    $null = Wait-Until 'enter the saved trace path' { [FixtureDialog]::SetFilename($dialog, $Path, '') }
    $null = Wait-Until 'open the saved trace' { [FixtureDialog]::ClickButton($dialog, 1) }
}
