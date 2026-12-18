# Windows 11 Arm hosted images can expose a taskbar while rejecting every
# NIM_ADD. Probe the stock shell separately so a helper regression fails CI.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -Name Shell -Namespace Probe -MemberDefinition @'
[DllImport("shell32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
public static extern bool Shell_NotifyIconW(uint command, IntPtr data);
'@
$form = New-Object System.Windows.Forms.Form
$marshal = [Runtime.InteropServices.Marshal]
# NOTIFYICONDATAW, native 64-bit layout with a stock system icon.
$buf = $marshal::AllocHGlobal(976)
try {
    $marshal::Copy([byte[]]::new(976), 0, $buf, 976)
    $marshal::WriteInt32($buf, 0, 976)
    $marshal::WriteIntPtr($buf, 8, $form.Handle)
    $marshal::WriteInt32($buf, 16, 1)
    $marshal::WriteInt32($buf, 20, 2)
    $marshal::WriteIntPtr($buf, 32, [System.Drawing.SystemIcons]::Application.Handle)
    $available = [Probe.Shell]::Shell_NotifyIconW(0, $buf)
    $code = $marshal::GetLastWin32Error()
    if ($available) { [void][Probe.Shell]::Shell_NotifyIconW(2, $buf) }
} finally {
    $marshal::FreeHGlobal($buf)
    $form.Dispose()
}
if ($available) {
    ./fixture/host.exe tests/windows.mjs
} elseif ($code -eq -2147467259) {
    Write-Host "::warning::Stock NIM_ADD failed with E_FAIL. ARM64 covers hidden handoff, process controls and visible tray rollback."
    ./fixture/host.exe tests/windows.mjs --no-shell
} else {
    throw "Unexpected Windows shell failure: $code"
}
exit $LASTEXITCODE
