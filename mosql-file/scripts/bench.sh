#!/usr/bin/env bash
# Market benchmark: `mosql-file serve` against servers people actually ship.
#
#   static : nginx, caddy, serve (npm), python http.server, mosql-file serve
#   dynamic: fastify (stateless scan of the same NDJSON per request — the same
#            contract our /query has) vs mosql-file serve /query
#
# Loopback, hey (-z8s), fixed assets. Numbers are indicative: GitHub-hosted
# runners are shared machines. Competitors run at their shipped defaults
# (nginx sendfile on, serve ETag on, python stdlib = HTTP/1.0, no keep-alive).
# Our server is the production `cargo build --release` binary: sequential
# accept, no sendfile, no app-level cache (the OS page cache is the cache).
#
# Usage: bench.sh [path-to-mosql-file-binary]
set -euo pipefail
trap 'echo "::error title=bench failed::line $LINENO: $BASH_COMMAND"' ERR

BIN="${1:-mosql-file/target/release/mosql-file}"
BIN="$(cd "$(dirname "$BIN")" && pwd)/$(basename "$BIN")"
[ -x "$BIN" ] || { echo "binary not found: $BIN"; exit 1; }

N_HTTP=8181    # nginx
N_CADDY=8182   # caddy
N_SERVE=8183   # serve (npm)
N_PY=8184      # python http.server
N_OURS=8185    # mosql-file serve
N_FF=8186      # fastify

# /tmp: world-traversable (nginx's www-data must read it without depending on
# $HOME permissions).
WORK="/tmp/mosql-bench"
DIR="$WORK/www"
rm -rf "$WORK"
mkdir -p "$DIR" "$WORK/ff"

# --- assets -----------------------------------------------------------------
# index.html: a realistic SPA shell (~1.4 KB).
cat > "$DIR/index.html" <<'HTML'
<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>offline demo</title>
<style>
:root{--fg:#14181f;--bg:#fbfcfe;--ac:#2f6feb}
*{box-sizing:border-box}
body{margin:0;font:15px/1.55 system-ui,-apple-system,"Segoe UI",sans-serif;color:var(--fg);background:var(--bg)}
header{padding:14px 22px;border-bottom:1px solid #e4e8ee;display:flex;gap:14px;align-items:center}
main{max-width:920px;margin:26px auto;padding:0 20px}
.card{background:#fff;border:1px solid #e4e8ee;border-radius:10px;padding:18px 20px;margin:14px 0}
button{background:var(--ac);color:#fff;border:0;border-radius:8px;padding:9px 16px;font-size:14px;cursor:pointer}
button:hover{filter:brightness(1.08)}
table{border-collapse:collapse;width:100%;margin-top:10px}
th,td{border-bottom:1px solid #edf0f4;text-align:left;padding:7px 9px;font-size:14px}
th{color:#5b6572;font-weight:600}
code{background:#eef1f5;border-radius:5px;padding:1px 6px;font-size:13px}
</style>
</head>
<body>
<header><strong>offline</strong> <span>single-binary dashboard</span></header>
<main>
<h1>Query playground</h1>
<div class="card">
<p>Posts run against <code>POST /query</code> served by the same process as this page.</p>
<button id="go">Run count</button>
<pre id="out">…</pre>
</div>
<div class="card">
<table id="t"><thead><tr><th>region</th><th>rows</th></tr></thead><tbody></tbody></table>
</div>
</main>
<script src="/app.js"></script>
</body>
</html>
HTML

# app.js: ~64 KB of ordinary code.
python3 - <<'PY' > "$DIR/app.js"
for i in range(1400):
    print(f"function handler{i}(x) {{ return x * {i} + {i % 97}; }}")
PY

# tiny.txt: byte-identical to our /health body (fair tiny-payload scenario).
printf '%s' '{"ok":true,"service":"mosql-file"}' > "$DIR/tiny.txt"

# serve@14 redirects /index.html -> /index (cleanUrls); every server must
# answer the same URL with a plain 200 or the numbers aren't comparable.
printf '%s' '{"cleanUrls": false}' > "$DIR/serve.json"

# data.ndjson: 20,000 docs (~1.8 MB), deterministic ages.
python3 - <<'PY' > "$DIR/data.ndjson"
import json
for i in range(20000):
    print(json.dumps({
        "_id": f"u{i:06d}",
        "age": (i * 7) % 89 + 1,
        "name": f"user{i}",
        "region": ("north", "south", "east", "west")[i % 4],
    }))
PY
chmod -R a+rX "$WORK"

# Same request for both dynamic servers. Single-quoted so $gte survives.
printf '{"id":1,"file":"%s","op":"count","query":{"age":{"$gte":30}}}' \
  "$DIR/data.ndjson" > "$WORK/query.json"

# --- deps -------------------------------------------------------------------
export PATH="$PATH:$(go env GOPATH)/bin"
command -v hey >/dev/null || go install github.com/rakyll/hey@latest
if ! command -v nginx >/dev/null; then
  sudo DEBIAN_FRONTEND=noninteractive apt-get update -qq
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq nginx
fi
command -v caddy >/dev/null || go install github.com/caddyserver/caddy/v2/cmd/caddy@latest
command -v hey >/dev/null || { echo "::error title=bench::hey not on PATH after go install"; exit 1; }
command -v caddy >/dev/null || { echo "::error title=bench::caddy not on PATH after go install"; exit 1; }

cat > "$WORK/ff/fastify.mjs" <<'JS'
import Fastify from 'fastify';
import { readFileSync } from 'node:fs';
const [, , file, port] = process.argv;
const app = Fastify({ logger: false });
app.post('/count', async (req) => {
  const min = req.body?.query?.age?.$gte ?? -Infinity;
  // Stateless scan per request: the same contract mosql-file /query honours.
  const text = readFileSync(file, 'utf8');
  let n = 0;
  for (const line of text.split('\n')) {
    if (line === '') continue;
    if (JSON.parse(line).age >= min) n += 1;
  }
  return { count: n };
});
app.listen({ port: Number(port), host: '127.0.0.1' });
JS
(cd "$WORK/ff" && npm init -y >/dev/null && npm i --silent fastify@5)

cat > "$WORK/Caddyfile" <<EOF
:$N_CADDY {
	root * $DIR
	file_server
}
EOF

# --- servers ----------------------------------------------------------------
PIDS=()
cleanup() {
  for pid in "${PIDS[@]:-}"; do kill "$pid" 2>/dev/null || true; done
  pkill -f 'serve@14' 2>/dev/null || true
  sudo nginx -s quit 2>/dev/null || true
}
trap cleanup EXIT

# Ubuntu's nginx.conf includes sites-enabled/* (sometimes *.conf-suffixed —
# name it to match both). Start via the sysv script: GitHub runners have no
# systemd to auto-start services after apt install.
sudo tee /etc/nginx/sites-available/mosql-bench.conf >/dev/null <<EOF
server {
    listen 127.0.0.1:$N_HTTP;
    root $DIR;
    access_log off;
    sendfile on;
    tcp_nopush on;
    keepalive_timeout 65;
}
EOF
sudo ln -sf /etc/nginx/sites-available/mosql-bench.conf /etc/nginx/sites-enabled/mosql-bench.conf
sudo nginx -t
sudo service nginx start 2>/dev/null || sudo nginx
sudo nginx -s reload 2>/dev/null || true

# Logs, not /dev/null: a background death must be readable in the failure
# annotation (job logs live on a CDN this sandbox cannot fetch).
caddy run --config "$WORK/Caddyfile" >"$WORK/caddy.log" 2>&1 &
PIDS+=($!)
npx --yes serve@14 -l "$N_SERVE" -n -u -L -c "$DIR/serve.json" "$DIR" >"$WORK/serve.log" 2>&1 &
PIDS+=($!)
python3 -m http.server "$N_PY" --bind 127.0.0.1 --directory "$DIR" >"$WORK/python.log" 2>&1 &
PIDS+=($!)
"$BIN" serve --addr "127.0.0.1:$N_OURS" --static "$DIR" >"$WORK/ours.log" 2>&1 &
PIDS+=($!)
node "$WORK/ff/fastify.mjs" "$DIR/data.ndjson" "$N_FF" >"$WORK/fastify.log" 2>&1 &
PIDS+=($!)

wait_up() {
  local url="$1" method="${2:-GET}" code=000
  for _ in $(seq 1 45); do
    if [ "$method" = GET ]; then
      code=$(curl -s -o /dev/null -w '%{http_code}' "$url" || true)
    else
      code=$(curl -s -o /dev/null -w '%{http_code}' -X POST \
        -H 'content-type: application/json' \
        --data @"$WORK/query.json" "$url" || true)
    fi
    if [ "$code" = 200 ]; then return 0; fi
    sleep 1
  done
  echo "::error title=bench::never200: $url (last http_code=$code; 000 = not listening)" >&2
  echo "::notice title=bench diag::listening: $(ss -ltn | grep -E ':(8181|8182|8183|8184|8185|8186) ' | awk '{print $4}' | tr '\n' ' ')" >&2
  for f in caddy serve python ours fastify; do
    if [ -f "$WORK/$f.log" ]; then
      echo "::notice title=bench $f.log::$(tail -c 400 "$WORK/$f.log" | tr '\n' ' ')" >&2
    fi
  done
  return 1
}
wait_up "http://127.0.0.1:$N_HTTP/index.html"
wait_up "http://127.0.0.1:$N_CADDY/index.html"
wait_up "http://127.0.0.1:$N_SERVE/index.html"
wait_up "http://127.0.0.1:$N_PY/index.html"
wait_up "http://127.0.0.1:$N_OURS/health"
wait_up "http://127.0.0.1:$N_FF/count" POST


# --- sanity: same bytes, same answer ----------------------------------------
test "$(curl -sf "http://127.0.0.1:$N_OURS/health")" = "$(cat "$DIR/tiny.txt")"
ours_count=$(curl -sf -X POST -H 'content-type: application/json' \
  --data @"$WORK/query.json" "http://127.0.0.1:$N_OURS/query" \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"])')
ff_count=$(curl -sf -X POST -H 'content-type: application/json' \
  --data @"$WORK/query.json" "http://127.0.0.1:$N_FF/count" \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["count"])')
if [ "$ours_count" != "$ff_count" ]; then
  echo "::error title=bench::count mismatch: mosql-file=$ours_count fastify=$ff_count" >&2
  exit 1
fi
if [ "$ours_count" -le0 ] 2>/dev/null; then
  echo "::error title=bench::count is $ours_count — data.ndjson is empty or broken ($(wc -c <"$DIR/data.ndjson") bytes)" >&2
  exit 1
fi
echo "::notice title=bench sanity::data.ndjson=$(wc -c <"$DIR/data.ndjson") bytes; count=$ours_count (mosql-file == fastify); /health bytes == tiny.txt"
echo "sanity ok: health bytes match, both engines count=$ours_count"

# --- measurement -------------------------------------------------------------
RESULTS="$WORK/results.tsv"
: > "$RESULTS"

run_bench() { # scenario server url [extra hey args...]
  local scenario="$1" server="$2" url="$3"
  shift 3
  curl -sf -o /dev/null -X "${METHOD:-GET}" ${BODY:+--data @"$BODY"} \
    -H "${CTYPE:-content-type: text/plain}" "$url" || true
  local out rps p99
  out=$(hey -z "8s" -c "${CONC:-32}" "$@" "$url" 2>&1) || {
    echo "hey failed for $server / $scenario:" >&2
    echo "$out" >&2
    exit 1
  }
  rps=$(awk '/Requests\/sec:/{print $2}' <<<"$out")
  # p99: tolerate "99% in0.0021 secs" and "99% in 0.0021 secs" — take the first
  # numeric token after the percent sign, in seconds -> ms.
  p99=$(awk '/99%/{for(i=1;i<=NF;i++){ if($i ~ /%/) continue; t=$i; gsub(/[^0-9.]/,"",t); if(t!=""){printf "%.2f", t*1000; exit}}}' <<<"$out")
  [ -n "$rps" ] || { echo "no rps parsed for $server / $scenario" >&2; exit 1; }
  # Which statuses came back? A404 storm looks like great throughput.
  # hey prints "  [200]<TAB>182404 responses" and errors as
  # "  [32]<TAB>Get ...: context deadline exceeded".
  codes=$(awk '/Status code distribution:/{f=1;next} /Error distribution:/{f=0} f && /\[/ {
    if (match($0, /\[[0-9]+\]/)) { cd=substr($0,RSTART+1,RLENGTH-2); rest=substr($0,RSTART+RLENGTH);
      if (match(rest, /[0-9]+/)) printf "%s:%s ", cd, substr(rest,RSTART,RLENGTH) } }' <<<"$out")
  errs=$(awk '/Error distribution:/{f=1;next} f && match($0, /\[[0-9]+\]/) {
    c[substr($0,RSTART+1,RLENGTH-2)]++ } END { for(k in c) printf "%s:%s ", k, c[k] }' <<<"$out")
  if [ -z "$p99" ] || [ -z "$codes" ]; then
    # Capture hey's raw output once so the final annotation can carry a sample.
    [ -f "$WORK/hey-sample.txt" ] || printf '%s' "$out" > "$WORK/hey-sample.txt"
  fi
  # Save every run's full hey output — the final annotation carries the raw
  # status/error sections so formats and any404 storm stay verifiable from CI.
  printf '%s' "$out" > "$WORK/out-${scenario// /_}-${server// /_}.txt"
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$scenario" "$server" "$rps" "${p99:-na}" "${codes:-none}" "${errs:-none}" >> "$RESULTS"
  echo "$scenario | $server | $rps req/s | p99 ${p99:-na}ms | codes ${codes:-none} | errs ${errs:-none}"
}

STATIC=( -H 'accept: */*' )
# Two passes, cells pick the max: shared runners swing wildly (round7 serve
# ran 21 rps once and 12k the next), so best-of-two dents the noise floor.
for pass in 1 2; do
echo "== pass $pass: tiny payload (ours: /health, no disk; others:36-byte file) =="
for pair in \
  "mosql-file serve|http://127.0.0.1:$N_OURS/health" \
  "nginx|http://127.0.0.1:$N_HTTP/tiny.txt" \
  "caddy|http://127.0.0.1:$N_CADDY/tiny.txt" \
  "serve (npm)|http://127.0.0.1:$N_SERVE/tiny.txt" \
  "python http.server|http://127.0.0.1:$N_PY/tiny.txt"
do
  server="${pair%%|*}"; url="${pair#*|}"
  run_bench "tiny" "$server" "$url" "${STATIC[@]}"
done

echo "== index.html (~1.4 KB) =="
for pair in \
  "mosql-file serve|http://127.0.0.1:$N_OURS/index.html" \
  "nginx|http://127.0.0.1:$N_HTTP/index.html" \
  "caddy|http://127.0.0.1:$N_CADDY/index.html" \
  "serve (npm)|http://127.0.0.1:$N_SERVE/index.html" \
  "python http.server|http://127.0.0.1:$N_PY/index.html"
do
  server="${pair%%|*}"; url="${pair#*|}"
  run_bench "html" "$server" "$url" "${STATIC[@]}"
done

echo "== app.js (~64 KB) =="
for pair in \
  "mosql-file serve|http://127.0.0.1:$N_OURS/app.js" \
  "nginx|http://127.0.0.1:$N_HTTP/app.js" \
  "caddy|http://127.0.0.1:$N_CADDY/app.js" \
  "serve (npm)|http://127.0.0.1:$N_SERVE/app.js" \
  "python http.server|http://127.0.0.1:$N_PY/app.js"
do
  server="${pair%%|*}"; url="${pair#*|}"
  run_bench "js" "$server" "$url" "${STATIC[@]}"
done

echo "== POST /query: count(age>=30) over20k NDJSON rows, stateless scan =="
# hey's method flag defaults to GET and -d does NOT switch it (checked in
# hey.go) — every dynamic run must say -m POST out loud. The env prefixes
# feed the warmup curl and hey's -c.
METHOD=POST CONC=16 BODY="$WORK/query.json" CTYPE='content-type: application/json' \
  run_bench "query" "mosql-file serve" "http://127.0.0.1:$N_OURS/query" \
  -m POST -H 'content-type: application/json' -d "$(cat "$WORK/query.json")"
METHOD=POST CONC=16 BODY="$WORK/query.json" CTYPE='content-type: application/json' \
  run_bench "query" "fastify (node)" "http://127.0.0.1:$N_FF/count" \
  -m POST -H 'content-type: application/json' -d "$(cat "$WORK/query.json")"
done # pass

# --- report ------------------------------------------------------------------
cell() { # scenario server  (max rps across passes)
  awk -F'\t' -v s="$1" -v n="$2" '$1==s && $2==n {if($3+0>b){b=$3+0;p=$4;c=$5;e=$6}}
    END{if(b)printf "%.0f rps (p99 %s ms, [%s]%s)", b, p, c, (e!="" && e!="none" ? " ERR:" e : "")}' "$RESULTS"
}
{
  echo "### Market benchmark — mosql-file serve vs the field"
  echo
  echo "ubuntu-latest, loopback, hey (8 s windows; static -c32, query -c16). Shared runners ⇒ indicative."
  echo "Our binary: production \`cargo build --release\` (opt-level=z), sequential accept, no sendfile."
  echo "Competitors: shipped defaults (nginx sendfile on; serve ETag on; python stdlib = HTTP/1.0, no keep-alive)."
  echo "Query row: same stateless contract — full NDJSON scan + filter per request, counts verified equal (\`$ours_count\`)."
  echo
  echo "| server | tiny payload | index.html ~1.4 KB | app.js ~64 KB | POST /count (20k rows) |"
  echo "|---|---|---|---|---|"
  for server in "mosql-file serve" "nginx" "caddy" "serve (npm)" "python http.server" "fastify (node)"; do
    printf '| %s | %s | %s | %s | %s |\n' "$server" \
      "$(cell tiny "$server")" "$(cell html "$server")" \
      "$(cell js "$server")" "$(cell query "$server")"
  done
  echo
  echo "Notes: our /health does no disk read; others serve a byte-identical36-byte file."
  echo "nginx/caddy/serve send ETag/Last-Modified (browsers get304s on revisit — hey never asks,"
  echo "so that advantage is invisible here; our server has no validators yet)."
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"

# ONE annotation for the whole table (GitHub caps annotations at 10 per step,
# so per-run notices were dropped). Cells = best pass; raw status/error
# sections from every run follow so codes stay verifiable even if the parse
# misses hey's exact format.
FULLTABLE=$(for s in tiny html js query; do
  printf '%s: ' "$s"
  awk -F'\t' -v s="$s" '
    $1==s { k=$2; if(!(k in b) || $3+0>b[k]) { b[k]=$3+0; p[k]=$4; c[k]=$5; e[k]=$6 }
            if(!(k in seen)) { seen[k]=1; ord[++n]=k } }
    END { for(i=1;i<=n;i++){ k=ord[i];
          printf "%s=%s rps p99=%sms [%s]%s; ", k, b[k], p[k], c[k], (e[k]!="" && e[k]!="none" ? " ERR:" e[k] : "") } }' "$RESULTS"
  printf '\n'
done | tr '\n' ' ')
RAW=$(grep -h -A3 -E "Status code distribution|Error distribution" "$WORK"/out-*.txt 2>/dev/null | head -c 1800 | tr '\n' '~')
echo "::notice title=market-bench::${FULLTABLE} RAW: ${RAW}"
