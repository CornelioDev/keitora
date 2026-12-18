# SPDX-License-Identifier: MIT OR Apache-2.0

<#
.SYNOPSIS
Registers Keitora's native messaging host for Chrome and Edge, for the
current user, so that an unpacked development build of the extension can
reach it.

.DESCRIPTION
Writes a native messaging manifest (UTF-8 without a BOM) that names the host
executable and allows only the extension with the given id, and points both
browsers' registry keys at it:

  <RegistryRoot>\Google\Chrome\NativeMessagingHosts\io.github.corneliodev.keitora
  <RegistryRoot>\Microsoft\Edge\NativeMessagingHosts\io.github.corneliodev.keitora

Running it again overwrites both. With -Unregister it removes those two keys
and nothing else; the manifest file is left where it is.

This is for development only: the MSI registers the installed host.

.PARAMETER ExtensionId
The id Chrome or Edge shows for the unpacked extension: exactly 32 letters
from a to p, lowercase. Required to register.

.PARAMETER HostPath
The host executable. Defaults to the workspace's debug build,
target\debug\keitora-nmh.exe (build it with `cargo build -p keitora-nmh`).

.PARAMETER ManifestDir
Where the manifest is written. Defaults to target\nmh-dev in the workspace.

.PARAMETER RegistryRoot
The registry key under which the browsers' keys go, as a PowerShell path.
Defaults to HKCU:\Software. Tests pass a key of their own.

.PARAMETER Unregister
Removes both registrations instead. Needs no -ExtensionId.

.EXAMPLE
pwsh installer/dev/register-nmh.ps1 -ExtensionId abcdefghijklmnopabcdefghijklmnop

.EXAMPLE
pwsh installer/dev/register-nmh.ps1 -Unregister
#>

param(
    [string] $ExtensionId,
    [string] $HostPath,
    [string] $ManifestDir,
    [string] $RegistryRoot = 'HKCU:\Software',
    [switch] $Unregister
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# The host's name, in the manifest and both registry keys.
$HostName = 'io.github.corneliodev.keitora'

function Fail([string] $Message) {
    $Host.UI.WriteErrorLine("register-nmh: $Message")
    exit 1
}

# A path made absolute against PowerShell's current location; it needn't
# exist.
function Get-AbsolutePath([string] $Path) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
}

$root = $RegistryRoot.TrimEnd('\')
$keys = @(
    "$root\Google\Chrome\NativeMessagingHosts\$HostName",
    "$root\Microsoft\Edge\NativeMessagingHosts\$HostName"
)

try {
    if ($Unregister) {
        foreach ($key in $keys) {
            if (Test-Path -LiteralPath $key) {
                Remove-Item -LiteralPath $key -Recurse -Force
                Write-Host "Removed $key"
            }
        }
        exit 0
    }

    # Checked before anything is written. `\z`, not `$`, so that a trailing
    # newline doesn't pass; `-cmatch` so that uppercase doesn't either.
    if ($ExtensionId -cnotmatch '^[a-p]{32}\z') {
        Fail 'the extension id must be exactly 32 lowercase letters from a to p, as the browser shows it.'
    }

    # Two folders up from installer\dev. A script started through a verbatim
    # path (`\\?\C:\...`) gets one in $PSScriptRoot, where `..` isn't
    # resolved, so the prefix is dropped and no `..` is used.
    $scriptDir = $PSScriptRoot -replace '^\\\\\?\\(?=[A-Za-z]:\\)', ''
    $workspace = Split-Path -Parent (Split-Path -Parent $scriptDir)
    if (-not $HostPath) {
        $HostPath = Join-Path $workspace 'target\debug\keitora-nmh.exe'
    }
    if (-not $ManifestDir) {
        $ManifestDir = Join-Path $workspace 'target\nmh-dev'
    }
    $HostPath = Get-AbsolutePath $HostPath
    $ManifestDir = Get-AbsolutePath $ManifestDir
    if (-not (Test-Path -LiteralPath $HostPath -PathType Leaf)) {
        Write-Warning "$HostPath doesn't exist yet; build it before the extension connects."
    }

    $manifest = [ordered]@{
        name            = $HostName
        description     = 'Keitora native messaging host (development build).'
        path            = $HostPath
        type            = 'stdio'
        allowed_origins = @("chrome-extension://$ExtensionId/")
    }
    $json = ConvertTo-Json -InputObject $manifest -Depth 3
    $null = New-Item -ItemType Directory -Path $ManifestDir -Force
    $manifestPath = Join-Path $ManifestDir "$HostName.json"
    [System.IO.File]::WriteAllText($manifestPath, $json, [System.Text.UTF8Encoding]::new($false))

    foreach ($key in $keys) {
        if (-not (Test-Path -LiteralPath $key)) {
            $null = New-Item -Path $key -Force
        }
        Set-ItemProperty -LiteralPath $key -Name '(default)' -Value $manifestPath
        Write-Host "Registered $key"
    }
    Write-Host "Manifest: $manifestPath"
    Write-Host "Host: $HostPath"
    exit 0
}
catch {
    Fail $_.Exception.Message
}
