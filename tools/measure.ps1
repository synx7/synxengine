# Measures the running wallpaper: CPU as a share of one core, memory, and handles.
#   powershell -ExecutionPolicy Bypass -File tools\measure.ps1 [-Seconds 20] [-Name synxengine]
param([int]$Seconds = 20, [string]$Name = 'synxengine')
$p = Get-Process $Name -ErrorAction Stop | Sort-Object StartTime | Select-Object -First 1
$cpu = $p.TotalProcessorTime.TotalMilliseconds
$clock = [Diagnostics.Stopwatch]::StartNew()
Start-Sleep -Seconds $Seconds
$p.Refresh()
$share = ($p.TotalProcessorTime.TotalMilliseconds - $cpu) / $clock.ElapsedMilliseconds * 100
$private = (Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($p.Id)").WorkingSetPrivate
[pscustomobject]@{
    'CPU % of one core'      = [math]::Round($share, 2)
    'Private working set MB' = [math]::Round($private / 1MB, 1)
    'Private bytes MB'       = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
    'Working set MB'         = [math]::Round($p.WorkingSet64 / 1MB, 1)
    'Threads'                = $p.Threads.Count
    'Handles'                = $p.HandleCount
}
