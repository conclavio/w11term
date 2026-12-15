# Launch fixtures open two independent windows in a single GUI process.
# Process.CloseMainWindow() can only ask one of them to close.
Add-Type -Path (Join-Path $PSScriptRoot 'save-dialog.cs')

function Get-LaunchFixtureWindows {
    [FixtureDialog]::Windows($app.Id) | Where-Object {
        [FixtureDialog]::GetWindow($_, 4) -eq [IntPtr]::Zero
    }
}

function Close-LaunchFixtureWindow([IntPtr]$Handle) {
    if ($app.HasExited -or @(Get-LaunchFixtureWindows) -notcontains $Handle) {
        throw "Refusing to close an unverified launch fixture window $Handle"
    }
    if (![FixtureMessages]::PostMessage($Handle, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)) {
        throw "Could not close launch fixture window $Handle"
    }
}

function Close-LaunchSibling([IntPtr]$Original, [long]$WindowId, [long]$PaneId) {
    $sibling = Wait-Until 'one sibling beside the original launch window' {
        $handles = @(Get-LaunchFixtureWindows)
        if ($handles.Count -eq 2 -and $handles -contains $Original) {
            $handles | Where-Object { $_ -ne $Original }
        }
    }
    Close-LaunchFixtureWindow $sibling
    $null = Wait-Until 'only the original window and SSH pane remain' {
        $handles = @(Get-LaunchFixtureWindows)
        if ($handles.Count -ne 1 -or $handles[0] -ne $Original) { return }
        $remaining = @(Sessions)
        $remaining.Count -eq 1 -and $remaining[0].id -eq $PaneId -and
            $remaining[0].window_id -eq $WindowId
    }
    Wait-Text $PaneId 'ready'
}

function Close-LastLaunchWindow([IntPtr]$Original) {
    $manifest = Get-ControlManifestPath $app.Id
    Close-LaunchFixtureWindow $Original
    if (!$app.WaitForExit(10000)) { throw 'Closing the final launch window did not stop w11term' }
    if (Test-Path -LiteralPath $manifest) { throw 'The control manifest survived window shutdown' }
}
