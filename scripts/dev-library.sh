#!/usr/bin/env bash
# Real test data for OpenAudible development on devsrv01:
# - starts the Audiobookshelf dev server (container abs-openaudible-dev, port 13378) over the
#   kids library on stor01, creating it with account dev / openaudible-dev if it is missing;
# - with ANDROID_SERIAL set, copies a few small books from the same library to
#   /sdcard/Audiobooks on that emulator, for a local folder source.
# Then in the app: Local Audiobook Folder > Browse Folder > Audiobooks, and
# Audiobookshelf Server with http://10.0.2.2:13378, dev, openaudible-dev.
set -euo pipefail

library=/mnt/stor01/pool0/reinet/media/audio/kids/audiobooks
data=/mnt/cache/user/$USER/abs-test
container=abs-openaudible-dev
server=http://127.0.0.1:13378
user=dev
password=openaudible-dev
# Single .m4b books with and without cover.jpg, and two series folders.
books=(
    "Der Ostermann"
    "Prinzessin Popelkopf"
    "Das Klugscheisserchen"
    "Das NEINhorn und die SchLANGEWEILE"
    "Benjamin Blümchen Minis"
    "Jan Tenner Classics"
)

if [[ ${1:-} == -h || ${1:-} == --help ]]; then
    sed -n '2,8p' "$0" | cut -c3-
    exit 0
fi

wait_for_server() {
    for _ in $(seq 60); do
        curl -fsS -m 2 "$server/status" >/dev/null 2>&1 && return
        sleep 1
    done
    echo "Audiobookshelf did not answer on $server" >&2
    exit 1
}

token() {
    curl -fsS -X POST "$server/login" -H 'Content-Type: application/json' \
        -d "{\"username\":\"$user\",\"password\":\"$password\"}" | jq -r .user.token
}

if docker container inspect "$container" >/dev/null 2>&1; then
    docker start "$container" >/dev/null
    wait_for_server
else
    mkdir -p "$data/config" "$data/metadata"
    docker run -d --name "$container" -p 13378:80 \
        -v "$library:/audiobooks:ro" -v "$data/config:/config" -v "$data/metadata:/metadata" \
        ghcr.io/advplyr/audiobookshelf:latest >/dev/null
    wait_for_server
    curl -fsS -X POST "$server/init" -H 'Content-Type: application/json' \
        -d "{\"newRoot\":{\"username\":\"$user\",\"password\":\"$password\"}}" >/dev/null
    curl -fsS -X POST "$server/api/libraries" -H "Authorization: Bearer $(token)" \
        -H 'Content-Type: application/json' \
        -d '{"name":"Kids Audiobooks","mediaType":"book","folders":[{"fullPath":"/audiobooks"}]}' >/dev/null
fi

auth="Authorization: Bearer $(token)"
library_id=$(curl -fsS "$server/api/libraries" -H "$auth" | jq -r '.libraries[0].id')
total=$(curl -fsS "$server/api/libraries/$library_id/items?limit=1" -H "$auth" | jq .total)
if [[ $total == 0 ]]; then
    curl -fsS -X POST "$server/api/libraries/$library_id/scan?force=1" -H "$auth" >/dev/null
    echo "Scanning the library; books appear within a minute."
fi
echo "Audiobookshelf: $server ($user / $password), $total books"

if [[ -n ${ANDROID_SERIAL:-} ]]; then
    adb -s "$ANDROID_SERIAL" shell mkdir -p /sdcard/Audiobooks
    for book in "${books[@]}"; do
        adb -s "$ANDROID_SERIAL" push "$library/$book" /sdcard/Audiobooks/ | tail -1
    done
    echo "Local books in /sdcard/Audiobooks on $ANDROID_SERIAL"
fi
