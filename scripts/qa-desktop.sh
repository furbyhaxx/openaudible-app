#!/usr/bin/env bash
set -euo pipefail
image=open-audible-desktop:trixie
case ${1:-} in
    build)
        cd "$(dirname "$0")"
        tar cf - qa-desktop.Dockerfile qa-desktop.sh | docker build -f qa-desktop.Dockerfile -t "$image" -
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
        name=${DESKTOP_NAME:-oa-desktop-$$}
        echo "Desktop container: $name" >&2
        exec docker run --rm --init --network none --cap-drop ALL --security-opt no-new-privileges \
            --tmpfs /session:uid=1000,gid=1000,mode=0700,size=512m --shm-size 256m \
            --mount "type=bind,src=$app,dst=/app,readonly" -e "SIZE=${SIZE:-1280x800}" \
            --name "$name" "${options[@]}" "$image" "${command[@]}" "$@" ;;
    inside)
        [[ $0 == /usr/local/bin/qa-desktop && $HOME == /session ]] || exit 2
        shift ;;
    *) echo 'Usage: qa-desktop.sh build | run EXECUTABLE [ARGS...]' >&2; exit 2 ;;
esac

umask 077
mkdir -p "$XDG_RUNTIME_DIR" .config/xdg-desktop-portal
printf '[preferred]\ndefault=gtk\n' > .config/xdg-desktop-portal/portals.conf
Xvfb "$DISPLAY" -screen 0 "${SIZE:-1280x800}x24" -nolisten tcp >xvfb.log 2>&1 &
for _ in {1..100}; do xdpyinfo >/dev/null 2>&1 && break; sleep .05; done
xdpyinfo >/dev/null
dbus-daemon --session --fork --address="$DBUS_SESSION_BUS_ADDRESS"
openbox >openbox.log 2>&1 &
pulseaudio --start --exit-idle-time=-1
pactl info | grep 'Default Sink:' >&2
head -c 32 /dev/urandom | base64 | tr -d '\n' | gnome-keyring-daemon --unlock --components=secrets >/dev/null
printf 'probe' | timeout 10 secret-tool store --label=probe qa service
[[ $(secret-tool lookup qa service) == probe ]]
secret-tool clear qa service
gdbus introspect --session --dest org.freedesktop.portal.Desktop --object-path /org/freedesktop/portal/desktop >portal.txt
grep -q org.freedesktop.portal.FileChooser portal.txt
gsettings set org.gnome.desktop.interface toolkit-accessibility true
gsettings set org.gnome.desktop.a11y.applications screen-reader-enabled true
gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.freedesktop.DBus.Properties.Set org.a11y.Status ScreenReaderEnabled '<true>' >/dev/null
orca --replace >orca.log 2>&1 &
reader=$!
for _ in {1..100}; do
    if pactl list sink-inputs | grep 'speech-dispatcher-espeak-ng' >/dev/null; then
        kill -0 "$reader"
        echo 'Desktop ready' >&2
        exec "$@"
    fi
    sleep .1
done
cat orca.log >&2
echo 'Orca speech output did not start' >&2
exit 1
