# 把 cor3-node 注册成 Windows 服务。管理员 PowerShell 执行。
# 用法: .\install-service.ps1 -ExePath C:\cor3-node\cor3-node.exe -ConfigPath C:\cor3-node\node.json
param(
    [Parameter(Mandatory = $true)][string]$ExePath,
    [Parameter(Mandatory = $true)][string]$ConfigPath,
    [string]$ServiceName = "cor3-node"
)

$ErrorActionPreference = "Stop"
if (-not (Test-Path $ExePath)) { throw "找不到 $ExePath" }
if (-not (Test-Path $ConfigPath)) { throw "找不到 $ConfigPath" }

$binPath = '"{0}" "{1}"' -f (Resolve-Path $ExePath), (Resolve-Path $ConfigPath)

if (Get-Service -Name $ServiceName -ErrorAction SilentlyContinue) {
    Write-Host "服务已存在，先停止并删除"
    Stop-Service $ServiceName -Force -ErrorAction SilentlyContinue
    sc.exe delete $ServiceName | Out-Null
    Start-Sleep -Seconds 2
}

sc.exe create $ServiceName binPath= $binPath start= auto DisplayName= "COR3 Node" | Out-Null
sc.exe description $ServiceName "COR3 节点：连接服务器并操作本机指纹浏览器" | Out-Null
# 崩溃后自动重启：5 秒、10 秒、30 秒
sc.exe failure $ServiceName reset= 86400 actions= restart/5000/restart/10000/restart/30000 | Out-Null
Start-Service $ServiceName
Write-Host "已安装并启动 $ServiceName"
