#!/usr/bin/env bash
set -euo pipefail

# Run on an API 37 debug emulator with a real track playing in OpenAudible. Only the test
# emulator is touched: the script reads dumpsys, sleeps the screen, sends media-session
# commands and one broadcast to this app, and never unlocks, installs or clears anything.
#
#   --track-end  start a short book (under 15 seconds) with an empty queue. The book
#                ends asleep: expect a final stop, then replay.
#   --advance    implies --track-end. Start a book of two short tracks (chapters of under
#                15 seconds each, with different titles) at the start of the first one. The
#                title must change while playing asleep before the final stop.
#   --skip       start a book of at least three chapters with different titles, inside the
#                middle one: next and previous move one chapter each and keep playing.
#   --seek       start a book of at least 2 minutes, at least 1 minute from both ends:
#                fast-forward and rewind move the position the right way.
#   --focus      this app holds audio focus while playing, and a manual pause stays paused.
#
# Not covered here (run by hand, never on a phone with this script): a second app taking and
# returning audio focus, a locked keyguard, and wired or Bluetooth disconnects on the
# hardware. The noisy broadcast below needs an emulator with `su`.
case ${ANDROID_SERIAL:-} in
    emulator-*) ;;
    *) echo 'Set ANDROID_SERIAL to the test emulator.' >&2; exit 1 ;;
esac

advance=0 track_end=0 skip=0 seek=0 focus=0
for flag; do
    case $flag in
        --advance) advance=1 track_end=1 ;;
        --track-end) track_end=1 ;;
        --skip) skip=1 ;;
        --seek) seek=1 ;;
        --focus) focus=1 ;;
        *) echo "Unknown option: $flag (see the header of $0)." >&2; exit 2 ;;
    esac
done

package=dev.rune.app_open_audible
device() { adb -s "$ANDROID_SERIAL" shell "$@"; }
pid=$(device pidof "$package") || { echo "$package is not running on $ANDROID_SERIAL." >&2; exit 1; }
poll=0.1

# Our media session's lines, up to the next session's header.
session_block() {
    awk -v header="HobelMediaSession $package/" '
        index($0, header) { found = 1; print; next }
        found && /\(userId=/ { exit }
        found { print }'
}

# The book or chapter title, artist and album the session shows.
session_title() {
    device dumpsys media_session | session_block | sed -n 's/^ *metadata:.*description=//p' | head -n1
}

# The playback position in milliseconds.
session_position() {
    device dumpsys media_session | session_block | grep -o 'position=[0-9]*' | head -n1 | cut -d= -f2
}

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
            session_block <<<"$session" | grep -Fq "state=PlaybackState {state=$expected"; then
            echo "Media session and audio output: $expected"
            return
        fi
        sleep "$poll"
    done
    echo "Expected $expected, audio output was $playing" >&2
    exit 1
}

# Waits until the session title differs from $1 (or equals $1 with `same`).
expect_title() {
    local previous=$1 mode=$2 attempts=${3:-30} title=
    for ((i=0; i<attempts; i++)); do
        title=$(session_title)
        if [[ -n $title ]]; then
            if [[ $mode == same && $title == "$previous" ]] || [[ $mode == other && $title != "$previous" ]]; then
                echo "Session title: $title"
                return
            fi
        fi
        sleep "$poll"
    done
    echo "Session title stayed '$title' (from '$previous', wanted $mode)." >&2
    exit 1
}

# Waits until the position is a second or more above ($2 = up) or below ($2 = down) $1.
expect_position() {
    local from=$1 direction=$2 position=
    for ((i=0; i<30; i++)); do
        position=$(session_position)
        if [[ -n $position ]]; then
            if [[ $direction == up ]] && ((position >= from + 1000)); then
                echo "Position moved up: $from ms -> $position ms"
                return
            fi
            if [[ $direction == down ]] && ((position + 1000 <= from)); then
                echo "Position moved down: $from ms -> $position ms"
                return
            fi
        fi
        sleep "$poll"
    done
    echo "Position did not move $direction from $from ms (now ${position:-unknown})." >&2
    exit 1
}

expect_asleep() { device dumpsys power | grep 'mWakefulness=Asleep'; }

expect_playback PLAYING
device dumpsys media_session | grep -F "Media button session is $package/"
first_title=$(session_title)
device input keyevent SLEEP
for _ in {1..20}; do
    if device dumpsys power | grep 'mWakefulness=Asleep' >/dev/null; then
        break
    fi
    sleep "$poll"
done
expect_asleep
if ((advance)); then
    [[ -n $first_title ]] || { echo 'The session shows no title.' >&2; exit 1; }
    expect_title "$first_title" other 150
    expect_playback PLAYING
    expect_asleep
fi
if ((track_end)); then
    expect_playback PAUSED 150
    expect_asleep
    device cmd media_session dispatch play
    expect_playback PLAYING
fi
if ((skip)); then
    middle=$(session_title)
    device cmd media_session dispatch next
    expect_title "$middle" other
    expect_playback PLAYING
    after_next=$(session_title)
    device cmd media_session dispatch previous
    expect_title "$after_next" other
    expect_title "$middle" same
    expect_playback PLAYING
    expect_asleep
fi
if ((focus)); then
    if ! device dumpsys audio | grep -F -A30 'Audio Focus stack entries' | grep -Fq "$package"; then
        echo "$package does not hold audio focus while playing." >&2
        exit 1
    fi
    echo "Audio focus held by $package"
fi
if ((seek)); then
    device cmd media_session dispatch pause
    expect_playback PAUSED
    start=$(session_position)
    [[ -n $start ]] || { echo 'The session shows no position.' >&2; exit 1; }
    device cmd media_session dispatch fast-forward
    expect_position "$start" up
    forward=$(session_position)
    device cmd media_session dispatch rewind
    expect_position "$forward" down
    expect_playback PAUSED
    device cmd media_session dispatch play
    expect_playback PLAYING
fi
device cmd media_session dispatch pause
expect_playback PAUSED
if ((focus)); then
    sleep 3
    expect_playback PAUSED 1
fi
device cmd media_session dispatch play
expect_playback PLAYING
# Android sends this protected broadcast before rerouting headphones to the speaker.
device su 1000 am broadcast --receiver-registered-only -a android.media.AUDIO_BECOMING_NOISY -p "$package"
expect_playback PAUSED
expect_asleep
