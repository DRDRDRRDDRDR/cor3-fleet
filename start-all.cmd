@echo off
rem ===========================================================================
rem  COR3 Fleet - start everything (machine A)
rem
rem  Usage: double-click this file.
rem         or:  start-all.cmd stop
rem
rem  Why this file exists:
rem  Starting the whole system needs 9 environment variables scattered across
rem  the code (main.rs reads them one by one via env_or). Typing them by hand
rem  is error prone, and missing one fails silently -- forget COR3_ADMIN_TOKEN
rem  and the server starts fine but the panel is always 401, which looks like
rem  "the panel is broken" instead of "a variable is missing".
rem
rem  NOTE: sleeping uses `ping`, not `timeout`. timeout requires an interactive
rem  console; when this script is launched non-interactively it dies with
rem  "Input redirection is not supported" and the start-up check gets skipped.
rem  ping -n N waits roughly N-1 seconds and works in both cases.
rem
rem  NOTE: keep this file pure ASCII. cmd.exe reads .cmd as the OEM codepage
rem  (GBK on this machine); UTF-8 Chinese comments break the parser and you get
rem  a pile of "'xxx' is not recognized". Plain English avoids that entirely.
rem ===========================================================================

setlocal
set "ROOT=%~dp0"
cd /d "%ROOT%"

rem ---- binaries ----
set "SERVER_EXE=%ROOT%target\release\cor3-server.exe"
set "NODE_EXE=%ROOT%target\release\cor3-node.exe"
set "NODE_CFG=%ROOT%data\node-a.json"

rem ---- server ----
set "COR3_LISTEN=0.0.0.0:27070"
set "COR3_STATE=%ROOT%data\cor3-state.json"
set "COR3_ADMIN_TOKEN=f85b0986739aa62feeb3521d5b5d59ff"
set "COR3_REGISTER_CODE=338b94fc5058866d"
set "COR3_EVIDENCE_DIR=%ROOT%data\evidence"
set "COR3_PLAYBOOKS=%ROOT%playbooks"
set "COR3_LOG_DIR=%ROOT%logs"

rem ---- AI upstream: opencode's own aggregate router (NOT the LiteLLM gateway) ----
rem
rem 18736 is the local OpenAI-compatible endpoint that opencode-cli exposes for its
rem provider hub. Model names there carry a `vendor/` prefix, e.g.
rem `aggregate/deepseek-v4-1-flash`. That is what the planner should talk to.
rem
rem Why not 4000 (LiteLLM): that was an extra hop we maintained ourselves. The
rem hub is already running because opencode is running, it already holds the
rem account credentials, and it already does its own failover across accounts.
rem Removing the hop removes one thing that can be down.
rem
rem The key lives in gateway\.env (UPSTREAM_KEY) -- not in this file, because a
rem .cmd gets copied around and committed. Read it at start, fail loudly if absent.
set "COR3_GATEWAY_URL=http://127.0.0.1:18736/v1"
set "COR3_MODEL=aggregate/deepseek-v4-1-flash"
set "COR3_GATEWAY_TOKEN="
if exist "%ROOT%gateway\.env" (
  for /f "usebackq tokens=1,* delims==" %%a in ("%ROOT%gateway\.env") do (
    if /i "%%a"=="COR3_UPSTREAM_KEY" set "COR3_GATEWAY_TOKEN=%%b"
  )
)
if "%COR3_GATEWAY_TOKEN%"=="" (
  echo [X] COR3_UPSTREAM_KEY missing in gateway\.env
  echo     The planner cannot call the aggregate router without it.
  echo     It is the same key that gateway\.env already uses for the hub.
  exit /b 1
)

rem ---- planner + scheduler: OFF by default. Change to on to enable. ----
set "COR3_PLANNER=on"
set "COR3_SCHEDULER=on"
rem Side workflows stay OFF: user asked to stop wasting time on side quests.
rem Turn on only when the mainline is explicitly blocked on money or gear.
set "COR3_SCHEDULER_INCLUDE_SIDE="
rem Mainline diagnostics ON: runs mainline-status every 30 minutes.
rem Read-only only. Advancement actions (hack / buy / equip) stay human-gated.
set "COR3_SCHEDULER_INCLUDE_MAINLINE=on"
rem Planner budget per day. Default is 48. Raised because the user asked for
rem faster story progress: each account gets one decision per round, six
rem accounts means six calls per round, and a round every 3 minutes.
set "COR3_PLANNER_DAILY_LIMIT=400"
set "COR3_PLANNER_INTERVAL_SECS=180"
rem Executive agent: turns task failures into next actions (auto-unblock UI-level failures).
set "COR3_AGENT=on"
set "COR3_AGENT_INTERVAL_SECS=60"
set "COR3_AGENT_WINDOW_SECS=900"

if /i "%~1"=="stop" goto :stop

if not exist "%SERVER_EXE%" goto :no_server
if not exist "%NODE_EXE%" goto :no_node
if not exist "%NODE_CFG%" goto :no_cfg

rem Do not start twice: two servers fighting for 27070 means one exits silently
rem and the symptom is "panel data stopped updating", which is hard to trace.
netstat -ano | findstr /r /c:":27070 .*LISTENING" >nul 2>&1
if not errorlevel 1 goto :already

echo ===========================================================
echo  COR3 Fleet - starting
echo ===========================================================
echo  server : %SERVER_EXE%
echo  node   : %NODE_EXE%  (node-a)
echo  state  : %COR3_STATE%
echo  panel  : http://127.0.0.1:27070/
echo  token  : %COR3_ADMIN_TOKEN%
echo ===========================================================

rem Start each process in its own console window.
rem
rem Why plain `start` and not something cleverer:
rem a double-clicked .cmd runs in an interactive console, and `start` gives each
rem child its own window that survives this script exiting. That is the intended
rem usage and it works.
rem
rem It does NOT work when this script is invoked from a shell that owns a job
rem object (an agent runtime, a build task, CI): the whole tree is killed when
rem the caller finishes, even though the self-check below already printed [OK].
rem If you need to run it unattended, run it detached from the job:
rem     powershell -c "Start-Process -FilePath '%~dp0target\release\cor3-server.exe'"
rem or register it as a service with install-service.ps1.
start "cor3-server" /D "%ROOT%" "%SERVER_EXE%"
echo  server started, waiting 8s...
ping -n 9 127.0.0.1 >nul

start "cor3-node-a" /D "%ROOT%" "%NODE_EXE%" "%NODE_CFG%"
echo  node started, waiting 12s...
ping -n 13 127.0.0.1 >nul

echo.
echo  self-check:
netstat -ano | findstr /r /c:":27070 .*LISTENING" >nul 2>&1
if errorlevel 1 goto :bad_listen
echo    [OK] 27070 is listening

echo.
echo  open panel : http://127.0.0.1:27070/
echo  token      : %COR3_ADMIN_TOKEN%
echo.
echo  stop all   : "%~nx0" stop
echo ===========================================================
goto :eof

:bad_listen
echo    [X] 27070 is NOT listening - server failed. See logs\server-*.log
goto :eof

:already
echo [!] 27070 already listening, server is already running.
echo     To stop it: "%~nx0" stop
echo     Panel:      http://127.0.0.1:27070/
goto :eof

:no_server
echo [X] missing %SERVER_EXE%
echo     build first: cargo build --release -p cor3-server -p cor3-node
exit /b 1

:no_node
echo [X] missing %NODE_EXE%
echo     build first: cargo build --release -p cor3-server -p cor3-node
exit /b 1

:no_cfg
echo [X] missing %NODE_CFG%
exit /b 1

:stop
echo stopping cor3-server / cor3-node ...
taskkill /f /im cor3-server.exe >nul 2>&1
taskkill /f /im cor3-node.exe   >nul 2>&1
ping -n 3 127.0.0.1 >nul
netstat -ano | findstr /r /c:":27070 .*LISTENING" >nul 2>&1
if errorlevel 1 goto :stop_ok
echo [!] 27070 still listening; something else may hold it.
goto :eof

:stop_ok
echo stopped.
goto :eof
