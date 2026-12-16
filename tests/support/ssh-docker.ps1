function Click-Docker([string]$Name) {
    $viewport = @{}
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { return $item }
        Move-NativeControlIntoView (Find-Element $Name $button) $viewport
    })
}
