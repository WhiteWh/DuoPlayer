# Builds DuoPlayer and its command line tool and lays out a release in dist\:
# DuoPlayer.exe, duo.exe, DuoPlayer-<version>-win-x64.zip, DuoPlayer.mcpb, the plug-ins for
# Blender and ComfyUI (DuoPlayer-Blender.zip, DuoPlayer-ComfyUI.zip) and SHA256SUMS.txt.
# Updates look for the assets DuoPlayer.exe and duo.exe by these names.
# DuoPlayer.mcpb is the MCP bundle (Claude Desktop and other MCPB clients): both exes, with
# `duo mcp` as the server. server.json (the MCP Registry entry) is rewritten to point at it in
# the release of this version.
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

cargo build --release --bins
if ($LASTEXITCODE) { throw "build failed" }

$dist = Join-Path $root "dist"
if (Test-Path $dist) { Get-ChildItem $dist | Remove-Item -Recurse -Force }
New-Item -ItemType Directory -Force $dist | Out-Null
Copy-Item target\release\duoplayer.exe (Join-Path $dist "DuoPlayer.exe")
Copy-Item target\release\duo.exe (Join-Path $dist "duo.exe")

$stage = Join-Path $dist "DuoPlayer-$version"
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item (Join-Path $dist "DuoPlayer.exe"), (Join-Path $dist "duo.exe"), README.md, LICENSE $stage
$zip = Join-Path $dist "DuoPlayer-$version-win-x64.zip"
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
Remove-Item $stage -Recurse -Force

# The MCP bundle: its manifest gets this version and the tools `duo mcp` lists.
$bundle = Join-Path $dist "mcpb"
New-Item -ItemType Directory -Force (Join-Path $bundle "server") | Out-Null
Copy-Item (Join-Path $dist "DuoPlayer.exe"), (Join-Path $dist "duo.exe") (Join-Path $bundle "server")
Copy-Item docs\icon.png, LICENSE $bundle
$list = '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | & (Join-Path $dist "duo.exe") mcp | ConvertFrom-Json
$manifest = Get-Content scripts\mcpb-manifest.json -Raw | ConvertFrom-Json
$manifest.version = $version
$manifest.tools = @($list.result.tools | ForEach-Object { [ordered]@{ name = $_.name; description = $_.description } })
$manifest | ConvertTo-Json -Depth 10 | Set-Content (Join-Path $bundle "manifest.json") -Encoding utf8NoBOM
$mcpb = Join-Path $dist "DuoPlayer.mcpb"
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($bundle, $mcpb, [System.IO.Compression.CompressionLevel]::Optimal, $false)
Remove-Item $bundle -Recurse -Force

# The MCP Registry entry, for this version's release.
$server = Get-Content server.json -Raw | ConvertFrom-Json
$server.version = $version
$server.packages[0].version = $version
$server.packages[0].identifier = "https://github.com/WhiteWh/DuoPlayer/releases/download/v$version/DuoPlayer.mcpb"
$server.packages[0].fileSha256 = (Get-FileHash $mcpb -Algorithm SHA256).Hash.ToLower()
($server | ConvertTo-Json -Depth 10) + "`n" | Set-Content server.json -Encoding utf8NoBOM -NoNewline

# The Claude Code plugin takes the same version.
$plugin = Get-Content plugin\.claude-plugin\plugin.json -Raw | ConvertFrom-Json
$plugin.version = $version
($plugin | ConvertTo-Json -Depth 10) + "`n" | Set-Content plugin\.claude-plugin\plugin.json -Encoding utf8NoBOM -NoNewline

# Plug-ins, by names that stay the same (links to releases/latest/download/...):
# DuoPlayer-Blender.zip, the Blender extension (its files at the root, as Blender installs it),
# and DuoPlayer-ComfyUI.zip, a folder to unpack into ComfyUI\custom_nodes.
function Pack-Folder($from, $zipPath, $folderName) {
    $tmp = Join-Path $dist "pack"
    $inner = if ($folderName) { Join-Path $tmp $folderName } else { $tmp }
    New-Item -ItemType Directory -Force $inner | Out-Null
    Get-ChildItem $from -File | Where-Object { $_.Extension -ne ".pyc" } | Copy-Item -Destination $inner
    [System.IO.Compression.ZipFile]::CreateFromDirectory($tmp, $zipPath, [System.IO.Compression.CompressionLevel]::Optimal, $false)
    Remove-Item $tmp -Recurse -Force
}
Pack-Folder integrations\blender\duoplayer_review (Join-Path $dist "DuoPlayer-Blender.zip") $null
Pack-Folder integrations\comfyui (Join-Path $dist "DuoPlayer-ComfyUI.zip") "comfyui-duoplayer"

$sums = Get-ChildItem $dist -File | Sort-Object Name | ForEach-Object {
    "{0}  {1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name
}
$sums | Set-Content (Join-Path $dist "SHA256SUMS.txt") -Encoding ascii
Get-ChildItem $dist | Select-Object Name, Length
