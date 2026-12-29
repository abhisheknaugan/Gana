param([Parameter(Mandatory=$true)][string]$Source)
$ErrorActionPreference = 'Stop'
$destination = Join-Path $Source 'textures/ambientcg_grass001'
if (Test-Path -LiteralPath $destination) { throw 'Grass destination already exists' }
$archive = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString() + '.zip')
try {
    Invoke-WebRequest 'https://ambientcg.com/get?file=Grass001_1K-JPG.zip' -OutFile $archive -TimeoutSec 120
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($archive)
    try {
        $files = @{
            'Grass001_1K-JPG_Color.jpg' = 'Diffuse.jpg'
            'Grass001_1K-JPG_NormalGL.jpg' = 'nor_gl.jpg'
            'Grass001_1K-JPG_Roughness.jpg' = 'Rough.jpg'
        }
        foreach ($name in $files.Keys) {
            if (!$zip.GetEntry($name)) { throw "Missing archive entry $name" }
        }
        New-Item -ItemType Directory -Path $destination | Out-Null
        foreach ($name in $files.Keys) {
            $inputStream = $zip.GetEntry($name).Open()
            $outputStream = [IO.File]::Create((Join-Path $destination $files[$name]))
            try { $inputStream.CopyTo($outputStream) }
            finally { $outputStream.Dispose(); $inputStream.Dispose() }
        }
        @{
            source = 'https://ambientcg.com/view?id=Grass001'
            license = 'CC0'
            archiveSha256 = (Get-FileHash $archive -Algorithm SHA256).Hash
        } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $destination 'source.json')
    } finally { $zip.Dispose() }
} finally {
    if (Test-Path -LiteralPath $archive) { Remove-Item -LiteralPath $archive }
}
