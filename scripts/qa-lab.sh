#!/usr/bin/env bash
# Isolated QA lab for OpenAudible: a disposable Audiobookshelf (ABS) with generated fixtures,
# a same-origin web front end, and a private update server. Run `qa-lab.sh help` for usage.
# Each run owns one directory, one container, up to three leased loopback ports and its own
# proxy/update processes; `down` removes exactly those and nothing else.
set -Eeuo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
QA_ROOT=${OA_QA_ROOT:-/mnt/cache/user/${USER:-$(id -un)}/open-audible-qa}
# Tested image; override with OA_QA_ABS_IMAGE (must be a digest reference).
ABS_IMAGE=${OA_QA_ABS_IMAGE:-ghcr.io/advplyr/audiobookshelf@sha256:60064c23f32fd9099fd39e82c5132c51701d1221135bbca04cd099b589e1edc3}
PORT_LOW=${OA_QA_PORT_LOW:-21000}
PORT_HIGH=${OA_QA_PORT_HIGH:-29999}
FIXTURE_VERSION=1
RUN_RE='^oa-qa-[0-9]{6}-[0-9a-f]{6}$'
PROTECTED_PORT=13378

die() { echo "qa-lab: $*" >&2; exit 1; }
info() { echo "qa-lab: $*" >&2; }

usage() {
    cat <<'EOF'
Usage: bash scripts/qa-lab.sh <command> [args]

Lifecycle
  up                      create a run: leased ports, fixtures, ABS container, seeded accounts
  down [RUN]              remove that run's container, processes, data and port leases
  list                    list runs under the lab root
  status [RUN]            show endpoints (no secrets), container and process state
  env [--android]         print `export` lines, secrets included, for: eval "$(qa-lab.sh env)"
  env-file                print the path of the private env file (source it instead of eval)

Front ends
  web <bundle-dir>        serve a release bundle and proxy ABS on the run's leased web port
                          (run again to restart it on the same port)
  web-stop                stop the web front end only
  updates <fixture-dir>   serve private release listings and packages (generates default
                          scenarios in an empty <fixture-dir>); run again to restart
  updates-stop            stop the update server only

Server control (for offline, restart and revocation cases)
  server stop|start|restart   control the run's ABS container
  user revoke|restore <name>  deactivate or reactivate a seeded account (qa-a, qa-b, qa-ro, qa-revoked)
  swap-libraries              swap the order of the two book libraries
  verify                      recheck accounts, libraries, item counts and media against the manifest

Artifacts
  scan-artifact <file>...     fail if a distribution artifact contains a lab endpoint

Select a run with --run RUN, OA_QA_RUN=RUN, or the most recent `up` (the lab-root `current` file).
Root: $OA_QA_ROOT (default /mnt/cache/user/$USER/open-audible-qa).
EOF
}

# ---------------------------------------------------------------------------------------------
# run selection and leases
# ---------------------------------------------------------------------------------------------

RUN_ID=''
RUN_DIR=''
done_ok=0

select_run() {
    local id=${1:-${OA_QA_RUN:-}}
    if [[ -z $id && -f $QA_ROOT/current ]]; then id=$(<"$QA_ROOT/current"); fi
    [[ -n $id ]] || die 'no run selected; pass --run RUN or run `up` first'
    [[ $id =~ $RUN_RE ]] || die "invalid run id: $id"
    RUN_ID=$id
    RUN_DIR=$QA_ROOT/$id
    [[ -f $RUN_DIR/.oa-qa-run ]] || die "unknown run $id (no $RUN_DIR)"
}

load_env() {
    [[ -f $RUN_DIR/run.env ]] || die "run $RUN_ID has no run.env (up did not finish; run down)"
    set -a
    # shellcheck disable=SC1091
    source "$RUN_DIR/run.env"
    set +a
}

lease_port() {
    # Pick a free loopback port, record it for this run, print it. Serialised by flock.
    local run=$1 port tries=0
    mkdir -p "$QA_ROOT/leases"
    exec 9>"$QA_ROOT/.lock"
    flock 9
    prune_stale_leases
    while ((tries++ < 400)); do
        port=$((PORT_LOW + (RANDOM * 32768 + RANDOM) % (PORT_HIGH - PORT_LOW + 1)))
        ((port != PROTECTED_PORT)) || continue
        [[ -e $QA_ROOT/leases/$port ]] && continue
        if ss -Htln "sport = :$port" 2>/dev/null | grep -q .; then continue; fi
        echo "$run" >"$QA_ROOT/leases/$port"
        flock -u 9
        exec 9>&-
        echo "$port"
        return 0
    done
    flock -u 9
    exec 9>&-
    return 1
}

prune_stale_leases() {
    local f owner
    for f in "$QA_ROOT"/leases/*; do
        [[ -e $f ]] || continue
        owner=$(<"$f")
        [[ -f $QA_ROOT/$owner/.oa-qa-run ]] || rm -f "$f"
    done
}

release_leases() {
    local run=$1 f
    for f in "$QA_ROOT"/leases/*; do
        [[ -e $f ]] || continue
        if [[ $(<"$f") == "$run" ]]; then rm -f "$f"; fi
    done
}

# ---------------------------------------------------------------------------------------------
# processes
# ---------------------------------------------------------------------------------------------

pid_matches() {
    # True when PID is alive and its command line carries this run's id (guards against pid reuse).
    local pid=$1 run=$2
    [[ -r /proc/$pid/cmdline ]] && tr '\0' ' ' <"/proc/$pid/cmdline" | grep -q -- "$run"
}

stop_proc() {
    local name=$1 file=$RUN_DIR/pids/$1.pid pid i
    [[ -f $file ]] || return 0
    pid=$(<"$file")
    if [[ -n $pid ]] && pid_matches "$pid" "$RUN_ID"; then
        kill -- "-$pid" 2>/dev/null || kill "$pid" 2>/dev/null || true
        for i in $(seq 1 50); do
            pid_matches "$pid" "$RUN_ID" || break
            sleep 0.1
        done
        if pid_matches "$pid" "$RUN_ID"; then kill -KILL -- "-$pid" 2>/dev/null || kill -KILL "$pid" 2>/dev/null || true; fi
    fi
    rm -f "$file"
}

start_proc() {
    # start_proc NAME LISTEN_PORT cmd...  -- runs detached, waits until the port accepts.
    local name=$1 port=$2 i
    shift 2
    mkdir -p "$RUN_DIR/pids" "$RUN_DIR/logs"
    stop_proc "$name"
    # Started from a subshell so the caller's shell keeps no job handle on the daemon.
    (setsid "$@" >>"$RUN_DIR/logs/$name.log" 2>&1 </dev/null & echo $! >"$RUN_DIR/pids/$name.pid")
    for i in $(seq 1 400); do
        local pid
        pid=$(<"$RUN_DIR/pids/$name.pid")
        if ! kill -0 "$pid" 2>/dev/null; then
            tail -5 "$RUN_DIR/logs/$name.log" >&2 || true
            die "$name exited during startup (log: $RUN_DIR/logs/$name.log)"
        fi
        if pid_matches "$pid" "$RUN_ID" && ss -Htln "sport = :$port" 2>/dev/null | grep -q .; then return 0; fi
        sleep 0.1
    done
    die "$name did not listen on 127.0.0.1:$port"
}

# ---------------------------------------------------------------------------------------------
# up / down
# ---------------------------------------------------------------------------------------------

random_hex() { od -An -N"$1" -tx1 /dev/urandom | tr -d ' \n'; }

wait_abs() {
    local i
    for i in $(seq 1 120); do
        if curl -fsS -m 2 "http://127.0.0.1:$OA_QA_ABS_PORT/status" >/dev/null 2>&1; then return 0; fi
        sleep 1
    done
    docker logs --tail 20 "$OA_QA_CONTAINER" >&2 || true
    die "ABS did not answer /status on 127.0.0.1:$OA_QA_ABS_PORT"
}

fixture_cache() {
    local cache=$QA_ROOT/fixture-cache/v$FIXTURE_VERSION
    if [[ ! -f $cache/manifest.json ]]; then
        local tmp
        mkdir -p "$QA_ROOT/fixture-cache"
        tmp=$(mktemp -d "$QA_ROOT/fixture-cache/.tmp.XXXXXX")
        info 'generating audio fixtures with FFmpeg'
        python3 "$SCRIPT_DIR/qa-lab-fixtures.py" "$tmp/out" >&2 || { rm -rf "$tmp"; die 'fixture generation failed'; }
        rm -rf "$cache"
        mv "$tmp/out" "$cache"
        rm -rf "$tmp"
    fi
    echo "$cache"
}

cmd_up() {
    for tool in docker ffmpeg ffprobe python3 curl ss flock; do
        command -v "$tool" >/dev/null || die "$tool is required"
    done
    mkdir -p "$QA_ROOT"
    chmod 700 "$QA_ROOT"
    local run="oa-qa-$(date +%H%M%S)-$(random_hex 3)"
    RUN_ID=$run
    RUN_DIR=$QA_ROOT/$run
    mkdir -m 700 "$RUN_DIR"
    : >"$RUN_DIR/.oa-qa-run"
    done_ok=0
    # shellcheck disable=SC2064
    trap 'rc=$?; if ((rc != 0)) && ((! done_ok)); then if [[ ${OA_QA_KEEP_ON_FAILURE:-0} == 1 ]]; then info "up failed; kept $RUN_DIR (run down)"; else info "up failed; cleaning run $RUN_ID"; cmd_down_run >/dev/null 2>&1 || true; fi; fi' EXIT

    local abs_port web_port updates_port
    abs_port=$(lease_port "$run") || die 'no free loopback port'
    web_port=$(lease_port "$run") || die 'no free loopback port'
    updates_port=$(lease_port "$run") || die 'no free loopback port'

    local cache
    cache=$(fixture_cache)
    mkdir -p "$RUN_DIR"/{library,config,metadata,logs,pids}
    cp -a --reflink=auto "$cache/server/." "$RUN_DIR/library/"
    cp -a --reflink=auto "$cache/local" "$RUN_DIR/local-library"
    cp -a "$cache/manifest.json" "$RUN_DIR/manifest.json"

    local container=$run
    local root_user=qa-root root_pass pass_a pass_b pass_ro pass_rev
    root_pass=$(random_hex 12) pass_a=$(random_hex 12) pass_b=$(random_hex 12)
    pass_ro=$(random_hex 12) pass_rev=$(random_hex 12)

    cat >"$RUN_DIR/run.env" <<EOF
OA_QA_RUN=$run
OA_QA_RUN_ID=$run
OA_QA_RUN_DIR=$RUN_DIR
OA_QA_CONTAINER=$container
OA_QA_ABS_IMAGE=$ABS_IMAGE
OA_QA_ABS_PORT=$abs_port
OA_QA_WEB_PORT=$web_port
OA_QA_UPDATES_PORT=$updates_port
OPENAUDIBLE_TEST_SERVER=http://127.0.0.1:$abs_port
OPENAUDIBLE_TEST_SERVER_ANDROID=http://10.0.2.2:$abs_port
OPENAUDIBLE_TEST_WEB_ORIGIN=http://127.0.0.1:$web_port
OPENAUDIBLE_TEST_WEB_ORIGIN_ANDROID=http://10.0.2.2:$web_port
OPENAUDIBLE_TEST_USERNAME=qa-a
OPENAUDIBLE_TEST_LIBRARY=$RUN_DIR/local-library
OPENAUDIBLE_TEST_SERVER_LIBRARY='QA Audiobooks'
OPENAUDIBLE_UPDATE_API_URL_BASE=http://127.0.0.1:$updates_port
OPENAUDIBLE_UPDATE_API_URL_BASE_ANDROID=http://10.0.2.2:$updates_port
EOF
    (
        umask 077
        cat >"$RUN_DIR/secrets.env" <<EOF
OA_QA_ROOT_USERNAME=$root_user
OA_QA_ROOT_PASSWORD=$root_pass
OPENAUDIBLE_TEST_PASSWORD=$pass_a
OA_QA_B_USERNAME=qa-b
OA_QA_B_PASSWORD=$pass_b
OA_QA_READONLY_USERNAME=qa-ro
OA_QA_READONLY_PASSWORD=$pass_ro
OA_QA_REVOKED_USERNAME=qa-revoked
OA_QA_REVOKED_PASSWORD=$pass_rev
EOF
    )
    chmod 600 "$RUN_DIR/secrets.env"
    load_env

    docker image inspect "$ABS_IMAGE" >/dev/null 2>&1 || { info "pulling $ABS_IMAGE"; docker pull -q "$ABS_IMAGE" >/dev/null; }
    local feed_gateway
    feed_gateway=$(docker network inspect bridge --format '{{(index .IPAM.Config 0).Gateway}}')
    docker run -d --name "$container" \
        --label "openaudible.qa.run=$run" --label "openaudible.qa.root=$QA_ROOT" \
        --user "$(id -u):$(id -g)" --memory 1g --cpus 2 --init \
        -p "127.0.0.1:$abs_port:80" \
        -e TZ=UTC \
        -e "SSRF_REQUEST_FILTER_WHITELIST=$feed_gateway" \
        -e ROUTER_BASE_PATH= \
        -v "$RUN_DIR/library:/audiobooks" \
        -v "$RUN_DIR/config:/config" \
        -v "$RUN_DIR/metadata:/metadata" \
        "$ABS_IMAGE" >/dev/null
    wait_abs
    python3 "$SCRIPT_DIR/qa-lab-seed.py" --run-dir "$RUN_DIR" seed >&2
    (umask 077; cmd_env >"$RUN_DIR/session.env")
    echo "$run" >"$QA_ROOT/current"
    done_ok=1
    trap - EXIT
    print_status
    cat >&2 <<EOF

Use it:   source "$RUN_DIR/session.env"   # or: eval "\$(bash scripts/qa-lab.sh env)"
Stop it:  bash scripts/qa-lab.sh down $run
EOF
}

cmd_down_run() {
    # Remove one run (RUN_ID/RUN_DIR set). Safe to call on partial runs and repeatedly.
    [[ $RUN_ID =~ $RUN_RE ]] || die "invalid run id: $RUN_ID"
    [[ $RUN_DIR == "$QA_ROOT/$RUN_ID" ]] || die 'run directory mismatch'
    if [[ -d $RUN_DIR ]]; then
        local p
        for p in "$RUN_DIR"/pids/*.pid; do
            [[ -e $p ]] || continue
            stop_proc "$(basename "$p" .pid)"
        done
    fi
    local label
    label=$(docker inspect -f '{{index .Config.Labels "openaudible.qa.run"}}' "$RUN_ID" 2>/dev/null || true)
    if [[ $label == "$RUN_ID" ]]; then docker rm -f -v "$RUN_ID" >/dev/null; fi
    release_leases "$RUN_ID"
    if [[ -f $RUN_DIR/.oa-qa-run ]]; then rm -rf --one-file-system "$RUN_DIR"; fi
    if [[ -f $QA_ROOT/current && $(<"$QA_ROOT/current") == "$RUN_ID" ]]; then rm -f "$QA_ROOT/current"; fi
    info "removed run $RUN_ID"
}

cmd_down() {
    select_run "${1:-}"
    cmd_down_run
}

# ---------------------------------------------------------------------------------------------
# reporting
# ---------------------------------------------------------------------------------------------

proc_state() {
    local f=$RUN_DIR/pids/$1.pid
    if [[ -f $f ]] && pid_matches "$(<"$f")" "$RUN_ID"; then echo "running (pid $(<"$f"))"; else echo stopped; fi
}

print_status() {
    load_env
    local cstate
    cstate=$(docker inspect -f '{{.State.Status}}' "$OA_QA_CONTAINER" 2>/dev/null || echo missing)
    cat <<EOF
run:            $RUN_ID
directory:      $RUN_DIR
abs image:      $OA_QA_ABS_IMAGE
abs container:  $OA_QA_CONTAINER ($cstate)
abs server:     $OPENAUDIBLE_TEST_SERVER   (emulator: $OPENAUDIBLE_TEST_SERVER_ANDROID)
web origin:     $OPENAUDIBLE_TEST_WEB_ORIGIN   (emulator: $OPENAUDIBLE_TEST_WEB_ORIGIN_ANDROID)   $(proc_state web)
update server:  $OPENAUDIBLE_UPDATE_API_URL_BASE   (emulator: $OPENAUDIBLE_UPDATE_API_URL_BASE_ANDROID)   $(proc_state updates)
local library: $OPENAUDIBLE_TEST_LIBRARY
manifest:       $RUN_DIR/manifest.json
credentials:    $RUN_DIR/session.env (mode 600; not printed)
EOF
}

cmd_status() {
    select_run "${1:-}"
    print_status
}

cmd_list() {
    local d id
    for d in "$QA_ROOT"/oa-qa-*; do
        [[ -f $d/.oa-qa-run ]] || continue
        id=$(basename "$d")
        echo "$id$([[ -f $QA_ROOT/current && $(<"$QA_ROOT/current") == "$id" ]] && echo ' (current)')"
    done
}

cmd_env() {
    [[ -n $RUN_ID ]] || select_run
    load_env
    local android=0 k v file
    [[ ${1:-} == --android ]] && android=1
    for file in run.env secrets.env; do
        while IFS='=' read -r k v; do
            [[ -n $k ]] || continue
            if ((android)); then
                case $k in
                    OPENAUDIBLE_TEST_SERVER | OPENAUDIBLE_TEST_WEB_ORIGIN) continue ;;
                    OPENAUDIBLE_TEST_SERVER_ANDROID) k=OPENAUDIBLE_TEST_SERVER ;;
                    OPENAUDIBLE_TEST_WEB_ORIGIN_ANDROID) k=OPENAUDIBLE_TEST_WEB_ORIGIN ;;
                esac
            fi
            if [[ $k == OPENAUDIBLE_TEST_SERVER_LIBRARY ]]; then v=$OPENAUDIBLE_TEST_SERVER_LIBRARY; fi
            printf 'export %s=%q\n' "$k" "$v"
        done <"$RUN_DIR/$file"
    done
}

cmd_env_file() {
    select_run
    echo "$RUN_DIR/session.env"
}

# ---------------------------------------------------------------------------------------------
# front ends
# ---------------------------------------------------------------------------------------------

cmd_web() {
    local bundle=${1:-}
    [[ -n $bundle ]] || die 'usage: web <bundle-dir>'
    bundle=$(realpath -- "$bundle")
    [[ -f $bundle/index.html ]] || die "$bundle has no index.html (build the release bundle first)"
    select_run
    load_env
    docker inspect -f '{{.State.Running}}' "$OA_QA_CONTAINER" 2>/dev/null | grep -q true || die 'ABS container is not running (server start)'
    start_proc web "$OA_QA_WEB_PORT" python3 "$SCRIPT_DIR/qa-lab-web.py" \
        --run-id "$RUN_ID" --bundle "$bundle" --listen-port "$OA_QA_WEB_PORT" \
        --upstream "http://127.0.0.1:$OA_QA_ABS_PORT" ${OA_QA_WEB_COI:+--cross-origin-isolated}
    python3 "$SCRIPT_DIR/qa-lab-seed.py" --run-dir "$RUN_DIR" web-check
    echo "web origin: $OPENAUDIBLE_TEST_WEB_ORIGIN (emulator: $OPENAUDIBLE_TEST_WEB_ORIGIN_ANDROID); bundle: $bundle"
}

cmd_web_stop() {
    select_run
    stop_proc web
}

cmd_updates() {
    local fixtures=${1:-}
    [[ -n $fixtures ]] || die 'usage: updates <fixture-dir>'
    select_run
    load_env
    mkdir -p "$fixtures"
    fixtures=$(realpath -- "$fixtures")
    start_proc updates "$OA_QA_UPDATES_PORT" python3 "$SCRIPT_DIR/qa-lab-updates.py" \
        --run-id "$RUN_ID" --fixtures "$fixtures" --listen-port "$OA_QA_UPDATES_PORT"
    python3 "$SCRIPT_DIR/qa-lab-updates.py" --run-id "$RUN_ID" --fixtures "$fixtures" \
        --listen-port "$OA_QA_UPDATES_PORT" --self-check
    cat <<EOF
update server: $OPENAUDIBLE_UPDATE_API_URL_BASE (emulator: $OPENAUDIBLE_UPDATE_API_URL_BASE_ANDROID)
Per scenario set OPENAUDIBLE_UPDATE_API_URL=$OPENAUDIBLE_UPDATE_API_URL_BASE/<scenario>/latest
  scenarios: $(find "$fixtures/scenarios" -mindepth 1 -maxdepth 1 -type d -printf '%f ' | tr ' ' '\n' | sort | tr '\n' ' ')
Requests seen: curl $OPENAUDIBLE_UPDATE_API_URL_BASE/__qa/requests
EOF
}

cmd_updates_stop() {
    select_run
    stop_proc updates
}

cmd_server() {
    select_run
    load_env
    case ${1:-} in
        stop) docker stop "$OA_QA_CONTAINER" >/dev/null ;;
        start) docker start "$OA_QA_CONTAINER" >/dev/null; wait_abs ;;
        restart) docker restart "$OA_QA_CONTAINER" >/dev/null; wait_abs ;;
        *) die 'usage: server stop|start|restart' ;;
    esac
    info "server ${1}: ok"
}

cmd_seedctl() {
    select_run
    load_env
    python3 "$SCRIPT_DIR/qa-lab-seed.py" --run-dir "$RUN_DIR" "$@"
}

cmd_scan_artifact() {
    [[ $# -gt 0 ]] || die 'usage: scan-artifact <file>...'
    python3 "$SCRIPT_DIR/qa-artifact-scan.py" "$@"
}

main() {
    if [[ ${1:-} == --run ]]; then
        export OA_QA_RUN=${2:?--run needs a run id}
        shift 2
    fi
    local cmd=${1:-help}
    shift || true
    if [[ ${1:-} == --run ]]; then
        export OA_QA_RUN=${2:?--run needs a run id}
        shift 2
    fi
    case $cmd in
        up) cmd_up "$@" ;;
        down) cmd_down "$@" ;;
        list) cmd_list ;;
        status) cmd_status "$@" ;;
        env) cmd_env "$@" ;;
        env-file) cmd_env_file ;;
        web) cmd_web "$@" ;;
        web-stop) cmd_web_stop ;;
        updates) cmd_updates "$@" ;;
        updates-stop) cmd_updates_stop ;;
        server) cmd_server "$@" ;;
        user) cmd_seedctl user "$@" ;;
        swap-libraries) cmd_seedctl swap-libraries ;;
        verify) cmd_seedctl verify ;;
        scan-artifact) cmd_scan_artifact "$@" ;;
        help | -h | --help) usage ;;
        *) usage >&2; die "unknown command: $cmd" ;;
    esac
}

main "$@"
