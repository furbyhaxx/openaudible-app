#!/usr/bin/env bash
set -euo pipefail
image=${DESKTOP_IMAGE:-open-audible-desktop:trixie}

validate_session_name() {
    [[ $1 =~ ^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$ ]] || {
        echo "qa-desktop: invalid session name: $1" >&2
        exit 2
    }
}

start_qa_lab_bridge() {
    local qa_req=$1 qa_root qa_run run_dir qa_container='' qa_port='' qa_server='' k v
    qa_root=${OA_QA_ROOT:-/mnt/cache/user/${USER:-$(id -un)}/open-audible-qa}
    if [[ $qa_req == current ]]; then
        [[ -f $qa_root/current ]] || { echo "qa-desktop: no current qa-lab run in $qa_root" >&2; exit 2; }
        qa_run=$(<"$qa_root/current")
    else
        qa_run=$qa_req
    fi
    [[ $qa_run =~ ^oa-qa-[0-9]{6}-[0-9a-f]{6}$ ]] || {
        echo "qa-desktop: invalid qa-lab run id: $qa_run" >&2
        exit 2
    }
    run_dir=$qa_root/$qa_run
    [[ -f $run_dir/.oa-qa-run && -f $run_dir/run.env ]] || {
        echo "qa-desktop: unknown qa-lab run $qa_run (no $run_dir)" >&2
        exit 2
    }
    while IFS='=' read -r k v; do
        case $k in
            OA_QA_CONTAINER) qa_container=$v ;;
            OA_QA_ABS_PORT) qa_port=$v ;;
            OPENAUDIBLE_TEST_SERVER) qa_server=$v ;;
        esac
    done <"$run_dir/run.env"
    [[ $qa_port =~ ^[0-9]+$ ]] && (( qa_port >= 1024 && qa_port <= 65535 && qa_port != 13378 )) || {
        echo "qa-desktop: invalid qa-lab ABS port: $qa_port" >&2
        exit 2
    }
    [[ -f $qa_root/leases/$qa_port && $(<"$qa_root/leases/$qa_port") == "$qa_run" ]] || {
        echo "qa-desktop: port $qa_port is not leased by $qa_run" >&2
        exit 2
    }
    [[ $qa_server == "http://127.0.0.1:$qa_port" ]] || {
        echo "qa-desktop: unexpected qa-lab server URL: $qa_server" >&2
        exit 2
    }
    [[ -n $qa_container ]] && [[ $(docker inspect -f '{{index .Config.Labels "openaudible.qa.run"}} {{.State.Running}}' "$qa_container" 2>/dev/null || true) == "$qa_run true" ]] || {
        echo "qa-desktop: qa-lab ABS container $qa_container is not running" >&2
        exit 2
    }
    curl -fsS -m 2 "http://127.0.0.1:$qa_port/status" >/dev/null || {
        echo "qa-desktop: qa-lab ABS did not answer /status on 127.0.0.1:$qa_port" >&2
        exit 2
    }
    bridge_dir=$(mktemp -d "$run_dir/desktop-bridge.XXXXXX")
    chmod 700 "$bridge_dir"
    python3 - "$bridge_dir/abs.sock" "$qa_port" <<'PY' &
import os, signal, socket, sys, threading

sock_path = sys.argv[1]
port = int(sys.argv[2])
assert 1024 <= port <= 65535 and port != 13378

signal.signal(signal.SIGTERM, lambda *_: os._exit(0))
signal.signal(signal.SIGINT, lambda *_: os._exit(0))

srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(sock_path)
os.chmod(sock_path, 0o666)
srv.listen(64)

def pump(src, dst):
    try:
        while True:
            data = src.recv(65536)
            if not data:
                try:
                    dst.shutdown(socket.SHUT_WR)
                except OSError:
                    pass
                break
            dst.sendall(data)
    except OSError:
        pass

def handle(client):
    upstream = None
    try:
        upstream = socket.create_connection(("127.0.0.1", port), timeout=10)
        upstream.settimeout(None)
        upstream.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        t1 = threading.Thread(target=pump, args=(client, upstream), daemon=True)
        t2 = threading.Thread(target=pump, args=(upstream, client), daemon=True)
        t1.start()
        t2.start()
        t1.join()
        t2.join()
    except OSError:
        pass
    finally:
        for s in (client, upstream):
            if s is not None:
                try:
                    s.close()
                except OSError:
                    pass

while True:
    c, _ = srv.accept()
    threading.Thread(target=handle, args=(c,), daemon=True).start()
PY
    bridge_pid=$!
    for _ in $(seq 1 50); do
        [[ -S $bridge_dir/abs.sock ]] && break
        kill -0 "$bridge_pid" 2>/dev/null || {
            echo "qa-desktop: failed to start qa-lab bridge" >&2
            exit 1
        }
        sleep 0.1
    done
    [[ -S $bridge_dir/abs.sock ]] || {
        echo "qa-desktop: timed out waiting for qa-lab bridge socket" >&2
        exit 1
    }
    qa_abs_port=$qa_port
}

case ${1:-} in
    build)
        cd "$(dirname "$0")"
        tar cf - qa-desktop.Dockerfile qa-desktop.sh | docker build -f qa-desktop.Dockerfile -t "$image" -
        exit ;;
    session-rm)
        shift
        validate_session_name "${1:?pass a session name}"
        docker volume rm -f "oa-desktop-session-$1" >/dev/null
        exit ;;
    run)
        shift
        app=$(realpath -e "${1:?pass a Linux executable}")
        shift
        options=()
        command=(/app)
        if [[ ${HOST_GLIBC:-0} == 1 ]]; then
            for lib in ld-linux-x86-64.so.2 libc.so.6 libm.so.6 libpthread.so.0 libdl.so.2 librt.so.1 libresolv.so.2 libmvec.so.1; do
                options+=(--mount "type=bind,src=$(realpath -e "/usr/lib/$lib"),dst=/runtime/$lib,readonly")
            done
            command=(/runtime/ld-linux-x86-64.so.2 --library-path /runtime /app)
        fi
        if [[ -n ${DESKTOP_SESSION:-} ]]; then
            validate_session_name "$DESKTOP_SESSION"
            options+=(--mount "type=volume,src=oa-desktop-session-$DESKTOP_SESSION,dst=/session")
        else
            options+=(--tmpfs /session:uid=1000,gid=1000,mode=0700,size=512m)
        fi
        if [[ ${ORCA_DEBUG:-0} == 1 ]]; then
            options+=(-e ORCA_DEBUG=1)
        fi
        bridge_dir=''
        bridge_pid=''
        qa_abs_port=''
        cleanup_bridge() {
            if [[ -n $bridge_pid ]]; then
                kill "$bridge_pid" 2>/dev/null || true
                wait "$bridge_pid" 2>/dev/null || true
            fi
            if [[ -n $bridge_dir && -d $bridge_dir ]]; then
                rm -rf --one-file-system "$bridge_dir"
            fi
        }
        qa_lab_req=${QA_LAB_RUN:-}
        if [[ -z $qa_lab_req && ${QA_LAB:-0} == 1 ]]; then
            qa_lab_req=${OA_QA_RUN:-current}
        fi
        if [[ -n $qa_lab_req ]]; then
            trap cleanup_bridge EXIT INT TERM
            start_qa_lab_bridge "$qa_lab_req"
            options+=(
                --mount "type=bind,src=$bridge_dir/abs.sock,dst=/run/qa-abs.sock"
                -e "QA_ABS_PORT=$qa_abs_port"
                -e "OPENAUDIBLE_TEST_SERVER=http://127.0.0.1:$qa_abs_port"
            )
        fi
        name=${DESKTOP_NAME:-oa-desktop-$$}
        echo "Desktop container: $name" >&2
        if [[ -n $bridge_dir ]]; then
            rc=0
            docker run --rm --init --network none --cap-drop ALL --security-opt no-new-privileges \
                --shm-size 256m \
                --mount "type=bind,src=$app,dst=/app,readonly" -e "SIZE=${SIZE:-1280x800}" \
                --name "$name" "${options[@]}" "$image" "${command[@]}" "$@" || rc=$?
            exit "$rc"
        fi
        exec docker run --rm --init --network none --cap-drop ALL --security-opt no-new-privileges \
            --shm-size 256m \
            --mount "type=bind,src=$app,dst=/app,readonly" -e "SIZE=${SIZE:-1280x800}" \
            --name "$name" "${options[@]}" "$image" "${command[@]}" "$@" ;;
    inside)
        [[ $0 == /usr/local/bin/qa-desktop && $HOME == /session ]] || exit 2
        shift ;;
    *) echo 'Usage: qa-desktop.sh build | run EXECUTABLE [ARGS...] | session-rm NAME' >&2; exit 2 ;;
esac

umask 077
rm -rf "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_RUNTIME_DIR" .config/xdg-desktop-portal
printf '[preferred]\ndefault=gtk\n' > .config/xdg-desktop-portal/portals.conf

socat_pid=''
if [[ -S /run/qa-abs.sock ]]; then
    [[ ${QA_ABS_PORT:-} =~ ^[0-9]+$ ]] && (( QA_ABS_PORT >= 1024 && QA_ABS_PORT <= 65535 && QA_ABS_PORT != 13378 )) || {
        echo "qa-desktop: invalid QA_ABS_PORT inside container" >&2
        exit 2
    }
    export GIO_USE_NETWORK_MONITOR=base
    socat "TCP-LISTEN:${QA_ABS_PORT},bind=127.0.0.1,reuseaddr,fork,nodelay" UNIX-CONNECT:/run/qa-abs.sock >qa-abs-socat.log 2>&1 &
    socat_pid=$!
    python3 - "$QA_ABS_PORT" <<'PY'
import sys, time, urllib.request
port = int(sys.argv[1])
url = f"http://127.0.0.1:{port}/status"
for _ in range(50):
    try:
        with urllib.request.urlopen(url, timeout=1) as r:
            if r.status == 200:
                sys.exit(0)
    except Exception:
        time.sleep(0.1)
sys.stderr.write(f"qa-desktop: private qa-lab ABS did not answer {url}\n")
sys.exit(1)
PY
fi

Xvfb "$DISPLAY" -screen 0 "${SIZE:-1280x800}x24" -nolisten tcp >xvfb.log 2>&1 &
for _ in {1..100}; do xdpyinfo >/dev/null 2>&1 && break; sleep .05; done
xdpyinfo >/dev/null
dbus-daemon --session --fork --address="$DBUS_SESSION_BUS_ADDRESS"
openbox >openbox.log 2>&1 &
pulseaudio --start --exit-idle-time=-1
pactl info | grep 'Default Sink:' >&2
if [[ ! -f .keyring-pass ]]; then
    head -c 32 /dev/urandom | base64 | tr -d '\n' > .keyring-pass
    chmod 600 .keyring-pass
fi
gnome-keyring-daemon --unlock --components=secrets < .keyring-pass >/dev/null
printf 'probe' | timeout 10 secret-tool store --label=probe qa service
[[ $(secret-tool lookup qa service) == probe ]]
secret-tool clear qa service
gdbus introspect --session --dest org.freedesktop.portal.Desktop --object-path /org/freedesktop/portal/desktop >portal.txt
grep -q org.freedesktop.portal.FileChooser portal.txt
gsettings set org.gnome.desktop.interface toolkit-accessibility true
gsettings set org.gnome.desktop.a11y.applications screen-reader-enabled true
gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.freedesktop.DBus.Properties.Set org.a11y.Status ScreenReaderEnabled '<true>' >/dev/null
if [[ ${ORCA_DEBUG:-0} == 1 ]]; then
    orca --replace --debug-file=/session/orca-debug.log >orca.log 2>&1 &
else
    orca --replace >orca.log 2>&1 &
fi
reader=$!
for _ in {1..100}; do
    if pactl list sink-inputs | grep 'speech-dispatcher-espeak-ng' >/dev/null; then
        kill -0 "$reader"
        echo 'Desktop ready' >&2
        if [[ -n $socat_pid || ${ORCA_DEBUG:-0} == 1 ]]; then
            rc=0
            "$@" || rc=$?
            if [[ ${ORCA_DEBUG:-0} == 1 ]]; then
                kill -TERM "$reader" 2>/dev/null || true
                wait "$reader" 2>/dev/null || true
            fi
            if [[ -n $socat_pid ]]; then
                kill -TERM "$socat_pid" 2>/dev/null || true
                wait "$socat_pid" 2>/dev/null || true
            fi
            exit "$rc"
        fi
        exec "$@"
    fi
    sleep .1
done
cat orca.log >&2
echo 'Orca speech output did not start' >&2
exit 1
