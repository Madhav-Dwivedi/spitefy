$ErrorActionPreference = 'Stop'
$resolve = Join-Path $PSScriptRoot 'resolve-version.ps1'
$preview = & $resolve -PreviewSha 'abcd1234'
if ($preview.Tag -cne "v$($preview.Version)-abcd123") { throw "Bad preview version" }
$release = & $resolve -Tag "v$($preview.Version)"
if ($release.Version -cne $preview.Version) { throw "Bad release version" }
foreach ($bad in @('', 'v9999.0.0', $preview.Tag)) {
    try {
        & $resolve -Tag $bad
        throw "Accepted mismatched tag '$bad'"
    } catch {
        if ($_.Exception.Message -notlike 'Expected release tag *') { throw }
    }
}

# A shared handler can change owners between setup and uninstall.
$installer = Get-Content -Raw -LiteralPath "$PSScriptRoot/spitefy.iss"
if ($installer -match 'Classes\\spotify(\\|")' -or
    $installer -match 'RegisteredApplications[^\r\n]*uninsdeletekey') {
    throw 'Setup or uninstall could change another Spotify handler'
}
if ($installer -notmatch 'Classes\\spitefy\.Spotify\\shell\\open\\command' -or
    $installer -notmatch 'Capabilities\\URLAssociations[^\r\n]*"spotify"[^\r\n]*"spitefy\.Spotify"' -or
    $installer -notmatch 'RegisteredApplications[^\r\n]*"spitefy"[^\r\n]*uninsdeletevalue') {
    throw 'Incomplete application registration'
}
Write-Output "Release checks passed for $($release.Tag)"
