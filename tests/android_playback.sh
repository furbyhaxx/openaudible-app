#!/usr/bin/env bash
set -euo pipefail

# Run on an API 37 debug emulator with a real track playing in OpenAudible.
# For --track-end, start a short book (under 15 seconds) with an empty queue.
case ${ANDROID_SERIAL:-} in
    emulator-*) ;;
    *) echo 'Set ANDROID_SERIAL to the test emulator.' >&2; exit 1 ;;
esac

package=dev.rune.app_open_audible
device() { adb -s "$ANDROID_SERIAL" shell "$@"; }
pid=$(device pidof "$package")

expect_playback() {
    local expected=$1 session audio playing
    local attempts=${2:-20}
    for ((i=0; i<attempts; i++)); do
        session=$(device dumpsys media_session)
        audio=$(device dumpsys audio)
        playing=PAUSED
        if grep -qE "AudioPlaybackConfiguration .*u/pid:[0-9]+/$pid state:started" <<<"$audio"; then
            playing=PLAYING
        fi
        if [[ $playing == "$expected" ]] &&
            grep -F -A12 "HobelMediaSession $package/" <<<"$session" | grep -Fq "state=PlaybackState {state=$expected"; then
            echo "Media session and audio output: $expected"
            return
        fi
        sleep 0.1
    done
    echo "Expected $expected, audio output was $playing" >&2
    exit 1
}

expect_playback PLAYING
device dumpsys media_session | grep -F "Media button session is $package/"
device input keyevent SLEEP
for _ in {1..20}; do
    if device dumpsys power | grep 'mWakefulness=Asleep' >/dev/null; then
        break
    fi
    sleep 0.1
done
device dumpsys power | grep 'mWakefulness=Asleep'
if [[ ${1:-} == --track-end ]]; then
    expect_playback PAUSED 150
    device dumpsys power | grep 'mWakefulness=Asleep'
    device cmd media_session dispatch play
    expect_playback PLAYING
fi
device cmd media_session dispatch pause
expect_playback PAUSED
device cmd media_session dispatch play
expect_playback PLAYING
# Android sends this protected broadcast before rerouting headphones to the speaker.
device su 1000 am broadcast --receiver-registered-only -a android.media.AUDIO_BECOMING_NOISY -p "$package"
expect_playback PAUSED
device dumpsys power | grep 'mWakefulness=Asleep'
