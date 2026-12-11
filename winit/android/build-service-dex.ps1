<#
.SYNOPSIS
Backward-compatible entry point for the APK-root DEX build.

.DESCRIPTION
This script used to compile only AudioService.java. The APK now also needs the
custom activity (rs.iced.activity.IcedActivity), so the build moved to
build-classes-dex.ps1, which compiles winit/android/classes-src together with
winit/android/service and validates the complete class list.

The old name is kept as a thin forwarder because existing callers and tools/pack-apk.ps1
and existing shell history still call it; both names must keep producing the
same winit/android/classes.dex. Run from any directory: the target script is
resolved next to this file.

.PARAMETER AndroidHome
Android SDK root forwarded to build-classes-dex.ps1.

.PARAMETER JavaHome
JDK forwarded to build-classes-dex.ps1.

.PARAMETER TempRoot
Intermediate directory forwarded to build-classes-dex.ps1.
#>
[CmdletBinding()]
param(
    # Empty defaults: build-classes-dex.ps1 resolves the SDK, the JDK and the
    # scratch directory from the environment and the workspace layout.
    [string]$AndroidHome = '',
    [string]$JavaHome = '',
    [string]$TempRoot = ''
)

$ErrorActionPreference = 'Stop'

# Every parameter is forwarded explicitly instead of relying on the child's
# defaults: the two scripts must build the same bytes even if one default is
# changed later for a different machine.
& (Join-Path $PSScriptRoot 'build-classes-dex.ps1') `
    -AndroidHome $AndroidHome `
    -JavaHome $JavaHome `
    -TempRoot $TempRoot
