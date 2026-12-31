[CmdletBinding()]
param([Parameter(Mandatory)][string]$VulkanRuntime)

$ErrorActionPreference = 'Stop'
$mpv = (Resolve-Path -LiteralPath $VulkanRuntime).Path
$checksums = @(Get-Content -LiteralPath (Join-Path $mpv 'runtime.sha256'))
$files = @('libmpv-2.dll', 'libmpv.dll.a', 'LICENSE.LGPL')
if ($checksums.Count -ne $files.Count) { throw 'Incomplete Vulkan runtime manifest.' }
foreach ($file in $files) {
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $mpv $file)).Hash
    if ("$hash  $file" -notin $checksums) { throw "Vulkan runtime checksum mismatch for $file" }
}
$mpv
