# 安装开机自启：把服务器和节点写进当前用户的 Run 键，登录即启动。
#
# 为什么不用计划任务：这台机器的安全策略禁掉了 schtasks，写 HKCU\...\Run 不需要管理员。
# 为什么用 .cmd 包一层：脚本里有 :loop，进程崩了会自动重起，不用等人。
#
# 用法（普通 PowerShell，不需要管理员）：
#   .\scripts\install-autostart.ps1
#   .\scripts\install-autostart.ps1 -NodeConfig C:\cor3-fleet\data\node-a.json

param(
    [string]$Root = "C:\cor3-fleet",
    [string]$ServerCmd = "",
    [string]$NodeCmd = "",
    [string]$NodeConfig = ""
)

$ErrorActionPreference = "Stop"

if (-not $ServerCmd) { $ServerCmd = Join-Path $Root "data\run-server.cmd" }
if (-not $NodeCmd) { $NodeCmd = Join-Path $Root "data\run-node.cmd" }
if (-not $NodeConfig) { $NodeConfig = Join-Path $Root "data\node-a.json" }

$serverExe = Join-Path $Root "target\release\cor3-server.exe"
$nodeExe = Join-Path $Root "target\release\cor3-node.exe"

foreach ($p in @($serverExe, $nodeExe)) {
    if (-not (Test-Path $p)) { throw "缺少可执行文件：$p（先 cargo build --release）" }
}

# 节点启动脚本：带上配置文件路径
$nodeCmdBody = @"
@echo off
cd /d $Root
:loop
"$nodeExe" "$NodeConfig" >> $Root\data\node.log 2>&1
timeout /t 10 /nobreak >nul
goto loop
"@
Set-Content -Path $NodeCmd -Value $nodeCmdBody -Encoding ASCII

foreach ($p in @($ServerCmd, $NodeCmd)) {
    if (-not (Test-Path $p)) { throw "缺少启动脚本：$p" }
}

$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"

New-ItemProperty -Path $runKey -Name "COR3-Server" -Value "`"$ServerCmd`"" -PropertyType String -Force | Out-Null
New-ItemProperty -Path $runKey -Name "COR3-Node" -Value "`"$NodeCmd`"" -PropertyType String -Force | Out-Null

Write-Host "已写入开机自启："
Get-ItemProperty -Path $runKey | Select-Object COR3-Server, COR3-Node | Format-List | Out-String

# 顺手把当前没跑起来的拉起来
foreach ($name in @("cor3-server", "cor3-node")) {
    if (-not (Get-Process $name -ErrorAction SilentlyContinue)) {
        Write-Host "启动 $name"
    }
}
if (-not (Get-Process cor3-server -ErrorAction SilentlyContinue)) {
    Start-Process -FilePath $ServerCmd -WindowStyle Hidden
}
if (-not (Get-Process cor3-node -ErrorAction SilentlyContinue)) {
    Start-Process -FilePath $NodeCmd -WindowStyle Hidden
}

Start-Sleep -Seconds 3
Get-Process cor3-server, cor3-node -ErrorAction SilentlyContinue |
    Select-Object Name, Id, StartTime | Format-Table | Out-String
