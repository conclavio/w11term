param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'tab-address.txt'
$tab = [System.Windows.Automation.ControlType]::TabItem
$menu = [System.Windows.Automation.ControlType]::MenuItem
$edit = [System.Windows.Automation.ControlType]::Edit
$button = [System.Windows.Automation.ControlType]::Button
$value = [System.Windows.Automation.ValuePattern]::Pattern
$config = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
foreach ($label in 'Left shell','Keep shell','Right shell','Pinned shell') {
    $config.profiles | Add-Member -NotePropertyName $label -NotePropertyValue $config.profiles.'Palette PowerShell'
}
[IO.File]::WriteAllText($profiles, ($config | ConvertTo-Json -Depth 8))

. (Join-Path $PSScriptRoot 'support/tab-context.ps1')

# Debug builds use the console subsystem. Hide the startup console so its
# Windows Terminal window cannot cover the independently activated WinUI tabs.
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    'palette-ssh', '--cols', '115', '--rows', '26') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = (Wait-Until 'SSH session' { (Control @('list')).sessions | Where-Object label -eq 'palette-ssh' }).id
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','15','ready')
    $shell = (Control @('open','--profile','Palette PowerShell')).pane
    Wait-Focus $ssh
    $renamed = 'Background shell'
    Invoke-Button (Open-Context 'Palette PowerShell' ('Rename tab' + [char]0x2026))
    $field = Wait-Until 'tab name editor' { Find-Element 'Tab name' $edit -Visible }
    $field.GetCurrentPattern($value).SetValue($renamed)
    Invoke-Button (Wait-Until 'Save the background tab name' { Find-Element 'Save' $button -Visible })
    $null = Wait-Until 'only the background shell was renamed' {
        $sessions = (Control @('list')).sessions
        ($sessions | Where-Object id -eq $shell).tab_title -ceq $renamed -and
            !($sessions | Where-Object id -eq $ssh).tab_title -and
            !(Find-Element 'Tab name' $edit -Visible)
    }
    Wait-Focus $ssh
    Invoke-Button (Open-Context $renamed 'Pin tab')
    $pinned = "Pinned: $renamed"
    $null = Wait-Until 'the pinned tab moved ahead of SSH' {
        $first = Find-Element $pinned $tab -Visible
        $next = Find-Element 'palette-ssh' $tab -Visible
        $first -and $next -and $first.Current.BoundingRectangle.Left -lt $next.Current.BoundingRectangle.Left
    }
    Wait-Focus $ssh
    $close = Open-Context $pinned 'Close tab'
    $unpin = Wait-Until 'the clicked menu belongs to the pinned tab' { Find-Element 'Unpin tab' $menu -Visible }
    if ($close.Current.IsEnabled) { throw 'Pinned tab could be closed' }
    if (Find-Element 'Copy SSH address' $menu -Visible) { throw 'Local PowerShell offered an SSH address' }
    Invoke-Button $unpin
    $null = Wait-Until 'the background tab was unpinned' { Find-Element $renamed $tab -Visible }
    Wait-Focus $ssh
    $colors = Open-Context $renamed 'Tab color'
    $colors.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Invoke-Button (Wait-Until 'blue tab color' { Find-Element 'Set tab color to Blue' $menu -Visible })
    $colored = "$renamed (Blue tab)"
    $null = Wait-Until 'the background tab changed color' { Find-Element $colored $tab -Visible }
    Wait-Focus $ssh
    $null = Control @('focus-pane','--pane',"$shell")
    Wait-Focus $shell
    $peer = $config.profiles.'palette-ssh'
    $address = "$($peer.user)@$($peer.host):$($peer.port)"
    $copyAddress = Open-Context 'palette-ssh' 'Copy SSH address'
    if (Find-Element 'Copy current directory' $menu -Visible) { throw 'Missing folder was offered' }
    if (Find-Element 'Open files here' $menu -Visible) { throw 'Files was offered without a folder' }
    Invoke-Button $copyAddress
    $null = Wait-Until 'background SSH tab copied its own address' { (Read-ClipboardFixture) -ceq $address }
    Wait-Focus $shell
    Report-TabFolder $ssh 'file://127.0.0.1/srv/Build%20Logs' 'folder-ready'
    $null = Wait-Until 'SSH tab shows the decoded path' {
        (Find-Element 'palette-ssh' $tab -Visible).Current.HelpText -like '*/srv/Build Logs*'
    }
    $copyFolder = Open-Context 'palette-ssh' 'Copy current directory'
    $null = Wait-Until 'the SSH menu offers Files' { Find-Element 'Open files here' $menu -Visible }
    Invoke-Button $copyFolder
    $null = Wait-Until 'background SSH tab copied its own folder' { (Read-ClipboardFixture) -ceq '/srv/Build Logs' }
    Wait-Focus $shell
    Report-TabFolder $ssh 'file://foreign.invalid/srv/no' 'foreign-ready'
    $null = Wait-Until 'the foreign report clears the old preview' {
        (Find-Element 'palette-ssh' $tab -Visible).Current.HelpText -ceq $address
    }
    $copyAddress = Open-Context 'palette-ssh' 'Copy SSH address'
    if (Find-Element 'Copy current directory' $menu -Visible) { throw 'Foreign folder was offered' }
    if (Find-Element 'Open files here' $menu -Visible) { throw 'Files was offered for a foreign folder' }
    Invoke-Button $copyAddress
    $null = Wait-Until 'address still works after a foreign report' { (Read-ClipboardFixture) -ceq $address }
    $null = Control @('focus-pane','--pane',"$ssh")
    Wait-Focus $ssh
    foreach ($ch in 'still-in-ssh'.ToCharArray()) { Post-Key 0x102 ([uint32]$ch) }
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','12','still-in-ssh')

    $command = "[Console]::Write([string][char]27 + ']7;file:///C:/Project%20Root' + [char]7); 'local-' + 'ready'" + [char]13
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($command))
    $null = Control @('send-text','--pane',"$shell",'--no-paste','--base64',$encoded)
    $null = Control @('wait-for-text','--pane',"$shell",'--timeout','15','local-ready')
    $copyFolder = Open-Context $colored 'Copy current directory'
    $null = Wait-Until 'the local menu offers Explorer' { Find-Element 'Open current folder in File Explorer' $menu -Visible }
    if (Find-Element 'Open files here' $menu -Visible) { throw 'Local folder offered SSH browsing' }
    Invoke-Button $copyFolder
    $null = Wait-Until 'renamed PowerShell tab copied a native Windows path' {
        (Read-ClipboardFixture) -ceq 'C:\Project Root'
    }
    Wait-Focus $ssh
    Invoke-Button (Open-Context $colored 'Duplicate tab layout')
    $copy = Wait-Until 'a new local session from the clicked tab is active' {
        $session = (Control @('list')).sessions | Where-Object {
            $_.id -ne $shell -and $_.id -ne $ssh -and $_.active -and $_.tab_title -ceq $renamed
        }
        if ($session) { $session.id }
    }
    $null = Control @('wait-for-text','--pane',"$copy",'--timeout','15','PS ')
    $null = Control @('close-pane','--pane',"$copy")
    $sshHeader = Wait-Until 'SSH tab header' { Find-Element 'palette-ssh' $tab -Visible }
    $sshHeader.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Wait-Focus $ssh
    # The control pipe can report SSH focus before WinUI has removed the
    # identical duplicate header and updated the selected tab's preview.
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $tabItems = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $tab)
    $null = Wait-Until 'the original shell and selected SSH destination remain in the strip' {
        try {
            $headers = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $tabItems)
            if ($headers.Count -ne 2) { return }
            $target = Find-Element 'palette-ssh' $tab -Visible
            $target -and $target.Current.HelpText -ceq $address -and
                $target.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Current.IsSelected -and
                (Find-Element $colored $tab -Visible)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    Invoke-Button (Open-Context $colored 'Close tab')
    $null = Wait-Until 'the clicked shell closed and the original SSH remains active' {
        $sessions = @((Control @('list')).sessions)
        $sessions.Count -eq 1 -and $sessions[0].id -eq $ssh -and $sessions[0].active
    }

    $left = (Control @('open','--profile','Left shell')).pane
    $anchor = (Control @('open','--profile','Keep shell')).pane
    $right = (Control @('open','--profile','Right shell')).pane
    $saved = (Control @('open','--profile','Pinned shell')).pane
    Invoke-Button (Open-Context 'Pinned shell' 'Pin tab')
    $null = Wait-Until 'the protected shell is pinned' { Find-Element 'Pinned: Pinned shell' $tab -Visible }
    Invoke-Button (Open-Context 'Keep shell' 'Close tabs to the right')
    $null = Wait-Until 'only the tab to the right of the clicked tab closes' {
        $sessions = @((Control @('list')).sessions)
        $sessions.Count -eq 4 -and $ssh -in $sessions.id -and $left -in $sessions.id -and
            $anchor -in $sessions.id -and $saved -in $sessions.id -and $right -notin $sessions.id
    }
    Wait-Focus $ssh
    foreach ($ch in '-after-close-right'.ToCharArray()) { Post-Key 0x102 ([uint32]$ch) }
    $null = Control @('wait-for-text','--pane',"$ssh",'--timeout','12','still-in-ssh-after-close-right')

    $right = (Control @('open','--profile','Right shell','--activate')).pane
    Wait-Focus $right
    Invoke-Button (Open-Context 'Keep shell' 'Close tabs to the left')
    $null = Wait-Until 'the background boundary keeps the pinned shell and everything on its right' {
        $sessions = @((Control @('list')).sessions)
        $sessions.Count -eq 3 -and $anchor -in $sessions.id -and $saved -in $sessions.id -and $right -in $sessions.id
    }
    Wait-Focus $right
    Invoke-Button (Open-Context 'Keep shell' 'Close other tabs')
    $null = Wait-Until 'Close other tabs preserves the clicked anchor and the separate pin' {
        $sessions = @((Control @('list')).sessions)
        $sessions.Count -eq 2 -and $anchor -in $sessions.id -and $saved -in $sessions.id
    }
    Wait-Focus $anchor
    $null = Control @('wait-for-text','--pane',"$anchor",'--timeout','15','PS ')
} finally {
    Close-FixtureApp $app
}
