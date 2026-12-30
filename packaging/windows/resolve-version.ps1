param([string]$Tag, [string]$PreviewSha)
$ErrorActionPreference = 'Stop'
$metadata = cargo metadata --manifest-path "$PSScriptRoot/../../Cargo.toml" --locked --no-deps --format-version 1
if ($LASTEXITCODE -ne 0) { throw "Cannot read workspace version" }
$packages = ($metadata | ConvertFrom-Json).packages
$version = ($packages | Where-Object name -eq "spite-app").version
$core = ($packages | Where-Object name -eq "spite-core").version
if (!$version -or $version -cne $core) { throw "Application and updater versions must agree" }
if (!$Tag -and $PreviewSha -match '^[0-9a-f]{7,64}$') {
    $Tag = "v$version-" + $PreviewSha.Substring(0,7)
} elseif ($Tag -cne "v$version") {
    throw "Expected release tag v$version, got '$Tag'"
}
[pscustomobject]@{ Tag = $Tag; Version = $version }
