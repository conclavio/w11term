[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = Join-Path $State 'picker'
$env:W11TERM_TEST_EXPLORER_TRACE = Join-Path $State 'explorer-transfer-folder.json'
$profiles = Join-Path $State 'profiles.json'
$preferred = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR 'preferred downloads'
$outbox = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR 'preferred uploads'
$button = [System.Windows.Automation.ControlType]::Button
$menu = [System.Windows.Automation.ControlType]::MenuItem
$ellipsis = [char]0x2026

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Invoke-TransferFolderSetting([string]$Direction, [string]$Name) {
    $submenu = "Default $Direction folder"
    $triggerName = 'More folder actions'
    $nextOpen = @{ At = [DateTime]::MinValue }
    try {
        $null = Wait-Until "invoke '$Name' from '$submenu'" {
            try {
                $item = Find-Element $Name $menu -Visible
                if ($item -and $item.Current.IsEnabled) {
                    Invoke-Button $item
                    return $true
                }
                $category = Find-Element $submenu $menu -Visible
                if ($category) {
                    $expand = $category.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
                    if ($expand.Current.ExpandCollapseState -eq 'Collapsed') { $expand.Expand() }
                    return
                }
                # Opening Explorer or dismissing a file dialog can close the flyout.
                # Allow it to appear before retrying the trigger with a current provider.
                if ([DateTime]::UtcNow -ge $nextOpen.At) {
                    $trigger = Find-Element $triggerName $button -Visible
                    if ($trigger -and $trigger.Current.IsEnabled) {
                        Invoke-Button $trigger
                        $nextOpen.At = [DateTime]::UtcNow.AddSeconds(1)
                    }
                }
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
        $null = Wait-Until "'$submenu' closes after '$Name'" {
            !(Find-Element $submenu $menu -Visible) -and !(Find-Element $Name $menu -Visible)
        }
    } catch {
        throw "$($_.Exception.Message) (SFTP drawer status: $(Get-ListingStatus))"
    }
}

function Get-ListingStatus {
    $byId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-listing-status')
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byId)
    if ($item) { $item.Current.Name }
}

function Wait-TransferFolderStatus([string]$Description, [string]$Expected) {
    try {
        $null = Wait-Until $Description {
            $status = Get-ListingStatus
            if ($status -like 'Saving profiles*') { throw $status }
            $status -like $Expected
        }
    } catch {
        $status = if (!$app.HasExited) { Get-ListingStatus }
        throw "$($_.Exception.Message) (SFTP drawer status: $status)"
    }
}

function Read-TransferFolder([string]$Direction) {
    # Reading the catalog during a write can block its atomic replacement on Windows.
    $field = "sftp_${Direction}_folder"
    (Get-Content -LiteralPath $profiles -Raw -Encoding utf8 | ConvertFrom-Json).profiles.'palette-ssh'.$field
}

function Wait-DialogFolder([string]$Title, [string]$Marker) {
    $dialog = Wait-Until "owned '$Title' dialog" { Find-OwnedDialog $Title }
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($dialog)
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Marker)
    $null = Wait-Until "'$Marker' in the starting folder" {
        $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
    }
    return $dialog
}

function Open-DownloadDialog([string]$Entry, [string]$Action, [string]$Title, [string]$Marker) {
    Click $Entry
    Click $Action
    Wait-DialogFolder $Title $Marker
}

function Cancel-TransferDialog([IntPtr]$Dialog, [string]$Title) {
    $null = Wait-Until 'cancel the destination picker' { [FixtureDialog]::ClickButton($Dialog, 2) }
    $null = Wait-Until 'the destination picker closes' { !(Find-OwnedDialog $Title) }
}

function Assert-OpenedFolder([string]$Direction, [string]$Expected) {
    [IO.File]::Delete($env:W11TERM_TEST_EXPLORER_TRACE)
    $label = "Open default $Direction folder in File Explorer"
    Invoke-TransferFolderSetting $Direction $label
    $trace = Wait-Until "Explorer opens the saved $Direction folder" {
        try {
            [IO.File]::ReadAllText($env:W11TERM_TEST_EXPLORER_TRACE) | ConvertFrom-Json
        } catch [IO.FileNotFoundException] {
            return
        } catch [IO.IOException] {
            if (($_.Exception.HResult -band 0xffff) -in 32,33) { return }
            throw
        }
    }
    if ($trace.action -cne 'explore' -or !(Test-Path -LiteralPath $trace.path -PathType Container) -or
        [FixtureDialog]::DirectoryPath($trace.path) -ine [FixtureDialog]::DirectoryPath($Expected)) {
        throw "Explorer received the wrong transfer folder: $($trace | ConvertTo-Json -Compress)"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    $null = Wait-Until 'remote directory contents' { Find-Element 'payload.bin' $button -Visible }

    Invoke-TransferFolderSetting 'download' "Choose default download folder$ellipsis"
    $dialog = Wait-Until 'owned default download folder picker' {
        Find-OwnedDialog 'Choose the default SFTP download folder'
    }
    Select-DialogItem $dialog 'preferred downloads'
    $null = Wait-Until 'confirm the preferred folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-TransferFolderStatus 'the app saved the profile download folder' 'Default download folder for palette-ssh: *'
    $saved = Read-TransferFolder 'download'
    if (!$saved -or [FixtureDialog]::DirectoryPath($saved) -ine [FixtureDialog]::DirectoryPath($preferred)) {
        throw "The saved profile download folder was '$saved'. Expected '$preferred'."
    }

    Invoke-TransferFolderSetting 'upload' "Choose default upload folder$ellipsis"
    $dialog = Wait-Until 'owned default upload folder picker' {
        Find-OwnedDialog 'Choose the default SFTP upload folder'
    }
    Select-DialogItem $dialog 'preferred uploads'
    $null = Wait-Until 'confirm the preferred upload folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-TransferFolderStatus 'the app saved the profile upload folder' 'Default upload folder for palette-ssh: *'
    $savedUpload = Read-TransferFolder 'upload'
    if (!$savedUpload -or [FixtureDialog]::DirectoryPath($savedUpload) -ine [FixtureDialog]::DirectoryPath($outbox) -or
        (Read-TransferFolder 'download') -cne $saved) {
        throw 'The upload and download folders were not saved independently'
    }
    Assert-OpenedFolder 'download' $preferred
    Assert-OpenedFolder 'upload' $outbox

    Click "Upload$ellipsis"
    $dialog = Wait-DialogFolder 'Choose files to upload' 'upload marker'
    Select-DialogItem $dialog 'outbound.bin'
    $null = Wait-Until 'upload the explicitly selected file' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'uploaded file appears in the remote listing' { Find-Element 'outbound.bin' $button -Visible }

    Invoke-Button (Get-NativeMenuAction 'More folder actions' "Upload folder$ellipsis")
    $dialog = Wait-DialogFolder 'Choose a folder to upload' 'upload marker'
    Cancel-TransferDialog $dialog 'Choose a folder to upload'

    Invoke-TransferFolderSetting 'upload' 'Use Windows default upload folder'
    Wait-TransferFolderStatus 'the app cleared the profile upload folder' "Uploads will use the Windows dialog's usual starting folder."
    if ((Read-TransferFolder 'upload') -or (Read-TransferFolder 'download') -cne $saved) {
        throw 'Resetting the upload folder changed the other preference'
    }
    Click "Upload$ellipsis"
    $dialog = Wait-DialogFolder 'Choose files to upload' 'usual marker'
    Cancel-TransferDialog $dialog 'Choose files to upload'

    $dialog = Open-DownloadDialog 'payload.bin' "Download$ellipsis" 'Save As' 'preferred marker'
    Cancel-TransferDialog $dialog 'Save As'
    if (Test-Path -LiteralPath (Join-Path $preferred 'payload.bin')) { throw 'Cancelled download created a file' }

    $dialog = Open-DownloadDialog 'snapshot/' "Download folder$ellipsis" 'Choose a download destination folder' 'preferred marker'
    Cancel-TransferDialog $dialog 'Choose a download destination folder'

    $dialog = Open-DownloadDialog 'payload.bin' "Download$ellipsis" 'Save As' 'preferred marker'
    $null = Wait-Until 'save in the preferred folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    $savedFile = Join-Path $preferred 'payload.bin'
    $null = Wait-Until 'downloaded file in the preferred folder' { Test-Path -LiteralPath $savedFile }

    Invoke-TransferFolderSetting 'download' 'Use Windows default folder'
    Wait-TransferFolderStatus 'the app cleared the profile download folder' "Downloads will use the Windows dialog's usual starting folder."
    if (Read-TransferFolder 'download') { throw 'The saved profile download folder was not cleared' }
    $dialog = Open-DownloadDialog 'payload.bin' "Download$ellipsis" 'Save As' 'usual marker'
    Cancel-TransferDialog $dialog 'Save As'
} finally {
    Close-FixtureApp $app
}
