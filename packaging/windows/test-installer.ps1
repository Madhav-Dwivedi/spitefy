# Run only on an ephemeral GitHub-hosted Windows VM, never in a user's profile.
param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:INSTALL_TEST_RUNNER -ne 'github-hosted' -or !$IsWindows) {
    throw 'Installer smoke tests require a disposable GitHub-hosted Windows runner'
}

function Invoke-InstallerTestProcess([string]$File, [string[]]$Options) {
    $process = Start-Process -FilePath $File -ArgumentList $Options -WindowStyle Hidden -PassThru -Wait
    if ($process.ExitCode -ne 0) { throw "$File exited with $($process.ExitCode)" }
}

$shared = 'HKCU:\Software\Classes\spotify'
$private = 'HKCU:\Software\Classes\spitefy.Spotify'
$capabilities = 'HKCU:\Software\spitefy\Capabilities'
$registration = 'HKCU:\Software\RegisteredApplications'
$directory = Join-Path $env:RUNNER_TEMP 'spitefy-install-test'
if ((Test-Path $shared) -or (Test-Path $private) -or (Test-Path $directory) -or
    (Test-Path $capabilities) -or (Get-ItemPropertyValue $registration spitefy -ErrorAction SilentlyContinue)) {
    throw 'Expected a clean runner profile'
}

# Simulate another app owning spotify: before setup, then changing it before uninstall.
$command = New-Item -Path "$shared\shell\open\command" -Force
Set-Item -LiteralPath $command.PSPath -Value 'previous-handler'
$quiet = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
$installOptions = $quiet + @('/TASKS=spotifyuri', "/DIR=`"$directory`"")
foreach ($phase in @('install','upgrade')) {
    Invoke-InstallerTestProcess $Installer $installOptions
    if ((Get-Item $command.PSPath).GetValue('') -ne 'previous-handler') {
        throw "Shared protocol handler changed during $phase"
    }
    if ((Get-ItemPropertyValue "$capabilities\URLAssociations" spotify) -ne 'spitefy.Spotify' -or
        (Get-ItemPropertyValue $registration spitefy) -ne 'Software\spitefy\Capabilities' -or
        !(Test-Path "$private\shell\open\command") -or !(Test-Path "$directory\spitefy.exe")) {
        throw "Incomplete installation during $phase"
    }
}
Set-Item -LiteralPath $command.PSPath -Value 'new-handler'
Invoke-InstallerTestProcess (Join-Path $directory 'unins000.exe') $quiet
if ((Get-Item $command.PSPath).GetValue('') -ne 'new-handler') {
    throw 'Uninstall changed the new handler'
}
if ((Test-Path $private) -or (Test-Path $capabilities) -or
    (Get-ItemPropertyValue $registration spitefy -ErrorAction SilentlyContinue)) {
    throw 'Uninstall left a stale registration'
}
