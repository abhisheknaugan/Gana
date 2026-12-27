param(
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][string]$World,
    [Parameter(Mandatory = $true)][string]$Hlod,
    [Parameter(Mandatory = $true)][string]$Output,
    [string]$FixtureLabel = 'reference-world-v1',
    [string]$BuildLabel = 'release',
    [ValidateRange(1, 10)][int]$Tiles = 10,
    [ValidateRange(0.1, 100.0)][double]$Speed = 30,
    [ValidateRange(1, 20)][int]$Runs = 3,
    [ValidateRange(1, [long]::MaxValue)][long]$MaxCellBytes = 8388608
)

$ErrorActionPreference = 'Stop'
$exePath = (Resolve-Path -LiteralPath $Executable).Path
$worldPath = (Resolve-Path -LiteralPath $World).Path
$hlodPath = (Resolve-Path -LiteralPath $Hlod).Path
$speedText = $Speed.ToString([System.Globalization.CultureInfo]::InvariantCulture)
$results = @()
for ($run = 0; $run -lt $Runs; $run++) {
    $start = [System.Diagnostics.ProcessStartInfo]::new($exePath)
    $start.Arguments = '"{0}" {1} {2} --hlod "{3}" --max-cell-bytes {4}' -f $worldPath, $Tiles, $speedText, $hlodPath, $MaxCellBytes
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $start
    try {
        [void]$process.Start()
        $peak = 0L
        do {
            try {
                $process.Refresh()
                $peak = [Math]::Max($peak, $process.PeakWorkingSet64)
            } catch [System.InvalidOperationException] {
                # The process may exit between samples.
            }
        } while (-not $process.WaitForExit(10))
        $outputText = $process.StandardOutput.ReadToEnd()
        if ($process.ExitCode -ne 0 -or $peak -le 0) { throw 'Speed verifier or memory sampling failed' }
        $result = $outputText | ConvertFrom-Json
        $result | Add-Member -NotePropertyName peak_process_working_set_bytes -NotePropertyValue $peak
        $results += $result
    } finally {
        $process.Dispose()
    }
}

$report = [ordered]@{
    format = 1
    date = (Get-Date -Format 'yyyy-MM-dd')
    fixture = $FixtureLabel
    build = $BuildLabel
    tiles_per_side = $Tiles
    requested_speed = $Speed
    max_cell_bytes = $MaxCellBytes
    machine = (Get-CimInstance Win32_Processor | Select-Object -First 1 -ExpandProperty Name).Trim()
    os = [System.Environment]::OSVersion.VersionString
    measurement = 'Headless character speed probe. Wall seconds exclude world open. OS peak working set sampled every 10 ms may miss the final peak.'
    limitations = @('No vehicle dynamics, rendering or audio output', 'Estimated cell bytes exclude global resources and GPU allocations')
    runs = $results
}
$json = $report | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText([System.IO.Path]::GetFullPath($Output), $json + "`n", [System.Text.UTF8Encoding]::new($false))
