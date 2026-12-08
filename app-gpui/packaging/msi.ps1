$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$version = ((Get-Content Cargo.toml | Select-String '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value)
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "Invalid MSI version: $version" }
$wixBin = if ($env:WIX) { Join-Path $env:WIX 'bin' } else { Join-Path ${env:ProgramFiles(x86)} 'WiX Toolset v3.14\bin' }
$candle = Join-Path $wixBin 'candle.exe'
$light = Join-Path $wixBin 'light.exe'
if (!(Test-Path $candle)) { $candle = (Get-Command candle.exe -ErrorAction Stop).Source }
if (!(Test-Path $light)) { $light = (Get-Command light.exe -ErrorAction Stop).Source }
New-Item -ItemType Directory -Force dist | Out-Null
& $candle -nologo -arch x64 "-dVersion=$version" -out target/gpui.wixobj packaging/windows.wxs
if ($LASTEXITCODE -ne 0) { throw "WiX candle failed: $LASTEXITCODE" }
& $light -nologo -out dist/code-action-gpui-windows-x64.msi target/gpui.wixobj
if ($LASTEXITCODE -ne 0) { throw "WiX light failed: $LASTEXITCODE" }
$msi = (Resolve-Path dist/code-action-gpui-windows-x64.msi).Path
$install = Join-Path $env:RUNNER_TEMP 'CodeActionMsiAcceptance'
$shortcut = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'Code Action GPUI.lnk'
$installLog = Join-Path $env:RUNNER_TEMP 'code-action-msi-install.log'
$uninstallLog = Join-Path $env:RUNNER_TEMP 'code-action-msi-uninstall.log'
$proc = Start-Process msiexec.exe -ArgumentList "/i `"$msi`" /qn /norestart /L*v `"$installLog`" INSTALLFOLDER=`"$install`"" -Wait -PassThru
if ($proc.ExitCode -ne 0 -or !(Test-Path "$install\code-action-gpui.exe") -or !(Test-Path $shortcut)) {
    if (Test-Path $installLog) { Get-Content $installLog -Tail 100 }
    throw "MSI installation or Start Menu shortcut failed: $($proc.ExitCode)"
}
$link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
if ($link.TargetPath -ne (Join-Path $install 'code-action-gpui.exe')) { throw "Incorrect Start Menu target: $($link.TargetPath)" }
$proc = Start-Process msiexec.exe -ArgumentList "/x `"$msi`" /qn /norestart /L*v `"$uninstallLog`"" -Wait -PassThru
if ($proc.ExitCode -ne 0 -or (Test-Path "$install\code-action-gpui.exe") -or (Test-Path $shortcut)) {
    if (Test-Path $uninstallLog) { Get-Content $uninstallLog -Tail 100 }
    throw "MSI uninstall or shortcut removal failed: $($proc.ExitCode)"
}
