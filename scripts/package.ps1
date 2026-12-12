# Builds DuoPlayer and its command line tool and lays out a release in dist\:
# DuoPlayer.exe, duo.exe, DuoPlayer-<version>-win-x64.zip and SHA256SUMS.txt.
# Updates look for the assets DuoPlayer.exe and duo.exe by these names.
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

$sums = Get-ChildItem $dist -File | Sort-Object Name | ForEach-Object {
    "{0}  {1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name
}
$sums | Set-Content (Join-Path $dist "SHA256SUMS.txt") -Encoding ascii
Get-ChildItem $dist | Select-Object Name, Length
