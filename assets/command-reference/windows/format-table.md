# Format-Table

> Display properties in columns. Finish filtering and sorting before formatting the result for the screen.
> See also: `Select-Object`, `Sort-Object`, `Out-String`.
> More information: <https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.utility/format-table?view=powershell-5.1>.

- Fit service names and status to the available width

`Get-Service | Format-Table Name, Status -AutoSize`

- Wrap long values across lines

`Get-ChildItem -File | Format-Table FullName, Length -Wrap`

- Give each service state its own table

`Get-Service | Sort-Object Status | Format-Table Name, DisplayName -GroupBy Status`
