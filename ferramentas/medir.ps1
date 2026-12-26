# Mede o que a Nimbo gasta durante 30 segundos, sem ninguem lhe mexer.
#   powershell -ExecutionPolicy Bypass -File medir.ps1
$segundos = 30
$antes = @{}
Get-Process nimbo* | ForEach-Object { $antes[$_.Id] = $_.TotalProcessorTime.TotalMilliseconds }
if ($antes.Count -eq 0) { Write-Host "A Nimbo nao esta aberta."; exit }
Write-Host "A medir $segundos segundos. Nao mexas no rato por cima da dock nem da barra..."
Start-Sleep -Seconds $segundos
Get-Process nimbo* | Where-Object { $antes.ContainsKey($_.Id) } | ForEach-Object {
    $cpu = ($_.TotalProcessorTime.TotalMilliseconds - $antes[$_.Id]) / ($segundos * 1000) * 100
    [pscustomobject]@{
        Programa          = $_.ProcessName
        "CPU de 1 nucleo" = "{0:N2} %" -f $cpu
        "Memoria privada" = "{0:N1} MB" -f ($_.PrivateMemorySize64 / 1MB)
        "Memoria em uso"  = "{0:N1} MB" -f ($_.WorkingSet64 / 1MB)
        Threads           = $_.Threads.Count
    }
} | Format-Table -AutoSize
