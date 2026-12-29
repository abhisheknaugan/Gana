param([Parameter(Mandatory=$true)][string]$Destination)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $Destination) { throw 'Destination must be new' }
$base = 'https://elevation.nationalmap.gov/arcgis/rest/services/3DEPElevation/ImageServer/exportImage'
$query = 'bbox=446420,2454050,448420,2456050&bboxSR=32604&imageSR=32604&size=257,257&format=tiff&pixelType=F32&compression=NONE&interpolation=RSP_BilinearInterpolation&f=image'
Invoke-WebRequest "$base`?$query" -OutFile $Destination -TimeoutSec 120
$bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Destination))
if ($bytes.Length -lt 8 -or $bytes[0] -ne 73 -or $bytes[1] -ne 73 -or $bytes[2] -ne 42) {
    throw 'USGS did not return a little-endian TIFF'
}
Get-FileHash -LiteralPath $Destination -Algorithm SHA256
