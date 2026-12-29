param([Parameter(Mandatory=$true)][string]$Destination)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $Destination) { throw 'Destination must be new' }
New-Item -ItemType Directory -Path $Destination | Out-Null
$headers = @{'User-Agent'='GanaIsland/1.0 (https://github.com/)'}
$records = [System.Collections.Generic.List[object]]::new()
function Save-IslandAsset($entry, $relative) {
    $path = Join-Path $Destination $relative
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $path) | Out-Null
    Invoke-WebRequest -Uri $entry.url -Headers $headers -OutFile $path
    if ((Get-FileHash -LiteralPath $path -Algorithm MD5).Hash.ToLowerInvariant() -ne $entry.md5) {
        throw "Checksum mismatch: $relative"
    }
    $records.Add(@{path=$relative; url=$entry.url; md5=$entry.md5})
}
foreach ($id in @('island_tree_01','island_tree_02','island_tree_03','fern_02','coast_rocks_01','sand_rocks_small_01','dead_tree_trunk','boulder_01','grass_medium_01')) {
    $files = Invoke-RestMethod "https://api.polyhaven.com/files/$id" -Headers $headers
    $model = $files.gltf.'1k'.gltf
    if (!$model) { throw "Missing glTF for $id" }
    Save-IslandAsset $model "$id/${id}_1k.gltf"
    foreach ($item in $model.include.PSObject.Properties) {
        if ($item.Name -match '(^[a-zA-Z]:|^[/\\]|\.\.)') { throw 'Unsafe asset path' }
        Save-IslandAsset $item.Value "$id/$($item.Name)"
    }
}
foreach ($id in @('leafy_grass','coast_sand_01','rock_boulder_dry','snow_02')) {
    $files = Invoke-RestMethod "https://api.polyhaven.com/files/$id" -Headers $headers
    foreach ($channel in @('Diffuse','nor_gl','Rough')) {
        Save-IslandAsset $files.$channel.'1k'.png "textures/$id/$channel.png"
    }
}
@{credit='Poly Haven, CC0'; license='https://polyhaven.com/license'; files=$records} |
    ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $Destination 'sources.json') -Encoding UTF8
