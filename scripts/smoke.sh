#!/usr/bin/env bash
# 冒烟测试：启动服务器，注册一个节点，登记一个账号，下发一个任务，验证 restore 被拒。
set -euo pipefail
PORT=${PORT:-8499}
BIN=${BIN:-./target/debug/cor3-server}
rm -f smoke-state.json
COR3_LISTEN=127.0.0.1:$PORT COR3_STATE=./smoke-state.json \
COR3_ADMIN_TOKEN=test-admin-token COR3_REGISTER_CODE=reg123 COR3_PLANNER=off \
  "$BIN" > smoke-server.log 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null || true' EXIT
sleep 2

echo -n "health: "; curl -s --noproxy '*' http://127.0.0.1:$PORT/healthz; echo

TOKEN=$(curl -s --noproxy '*' -X POST http://127.0.0.1:$PORT/api/node/register \
  -H 'Content-Type: application/json' \
  -d '{"nodeId":"node-a","version":"0.1.0","envIds":["env1"],"registerCode":"reg123"}' \
  | python -c 'import sys,json;print(json.load(sys.stdin)["token"])')
echo "node token length: ${#TOKEN}"

curl -s --noproxy '*' -X POST http://127.0.0.1:$PORT/api/admin/accounts \
  -H 'Authorization: Bearer test-admin-token' -H 'Content-Type: application/json' \
  -d '{"alias":"seq1","nodeId":"node-a","envId":"env1","mode":"automation"}'; echo

curl -s --noproxy '*' -X POST http://127.0.0.1:$PORT/api/admin/tasks \
  -H 'Authorization: Bearer test-admin-token' -H 'Content-Type: application/json' \
  -d '{"id":"t1","requestKey":"seq1/manual/1","account":"seq1","kind":"observe","actions":[{"do":"observe_status"}]}'; echo

echo -n "restore must be rejected: "
curl -s --noproxy '*' -X POST http://127.0.0.1:$PORT/api/admin/tasks \
  -H 'Authorization: Bearer test-admin-token' -H 'Content-Type: application/json' \
  -d '{"id":"t2","requestKey":"seq1/manual/2","account":"seq1","kind":"observe","actions":[{"do":"terminal_cmd","cmd":"restore"}]}'; echo

echo -n "unauthorized must be 401: "
curl -s -o /dev/null -w '%{http_code}\n' --noproxy '*' http://127.0.0.1:$PORT/api/admin/overview
