#!/usr/bin/env bash
set -euo pipefail

# Run on an API 37 debug emulator with a real track playing in OpenAudible. Only the test
# emulator is touched: the script reads dumpsys, sleeps the screen, sends media-session
# commands and one broadcast to this app, and never unlocks, installs or clears anything.
#
#   --track-end         start a short book (under 15 seconds) with an empty queue. The book
#                       ends asleep: expect a final stop, then replay.
#   --advance           implies --track-end. Start a book of two short tracks (chapters of under
#                       15 seconds each, with different titles) at the start of the first one.
#                       The title and position must advance asleep before the final stop.
#   --skip              start a book of at least three chapters with different titles, inside
#                       the middle one: next and previous move one chapter each and keep playing.
#   --seek              start a book of at least 2 minutes, at least 1 minute from both ends:
#                       fast-forward and rewind move by the expected skip intervals (paused and
#                       playing).
#   --focus             verify audio focus held while playing, manual pause stays paused,
#                       becoming-noisy pauses and stays paused, and re-play regains focus.
#   --timer             start with a short sleep timer (<= 1 min) active: verify playback stops
#                       asleep when it expires and stays paused.
#   --timer-secs N      max seconds to wait for --timer expiry (default: 70).
#   --skip-back N       expected backward skip in seconds for --seek (default: 15).
#   --skip-forward N    expected forward skip in seconds for --seek (default: 30).
#   --title TEXT        require session metadata description to contain TEXT (book title check).
#   --artwork           require active media notification to carry a large-icon cover bitmap.
#
# Not covered here (run by hand, never on a phone with this script): a second app taking and
# returning audio focus (including denied focus), ducking across track switches, a locked
# keyguard, and wired or Bluetooth disconnects on hardware. The noisy broadcast needs `su`.
case ${ANDROID_SERIAL:-} in
    emulator-*) ;;
    *) echo 'Set ANDROID_SERIAL to the test emulator.' >&2; exit 1 ;;
esac

advance=0 track_end=0 skip=0 seek=0 focus=0 timer=0 artwork=0
timer_secs=70 skip_back=15 skip_forward=30 expected_title=
while (($# > 0)); do
    case $1 in
        --advance) advance=1 track_end=1 ;;
        --track-end) track_end=1 ;;
        --skip) skip=1 ;;
        --seek) seek=1 ;;
        --focus) focus=1 ;;
        --timer) timer=1 ;;
        --artwork) artwork=1 ;;
        --timer-secs)
            shift
            [[ ${1:-} =~ ^[0-9]+$ ]] || { echo '--timer-secs requires an integer.' >&2; exit 2; }
            timer_secs=$1
            ;;
        --skip-back)
            shift
            [[ ${1:-} =~ ^[0-9]+$ ]] || { echo '--skip-back requires an integer.' >&2; exit 2; }
            skip_back=$1
            ;;
        --skip-forward)
            shift
            [[ ${1:-} =~ ^[0-9]+$ ]] || { echo '--skip-forward requires an integer.' >&2; exit 2; }
            skip_forward=$1
            ;;
        --title)
            shift
            expected_title=${1:-}
            [[ -n $expected_title ]] || { echo '--title requires a non-empty string.' >&2; exit 2; }
            ;;
        *) echo "Unknown option: $1 (see the header of $0)." >&2; exit 2 ;;
    esac
    shift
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

# Waits until the position is within [target - tol, target + tol] ms for a relative seek.
expect_relative_seek() {
    local from=$1 delta_ms=$2 tol_ms=${3:-5000} position= min_pos max_pos
    min_pos=$((from + delta_ms - tol_ms))
    max_pos=$((from + delta_ms + tol_ms))
    ((min_pos < 0)) && min_pos=0
    for ((i=0; i<30; i++)); do
        position=$(session_position)
        if [[ -n $position ]] && ((position >= min_pos && position <= max_pos)); then
            echo "Relative seek ok: $from ms -> $position ms (expected delta ${delta_ms} ms)"
            return
        fi
        sleep "$poll"
    done
    echo "Position ${position:-unknown} ms outside [${min_pos}..${max_pos}] from $from ms (delta $delta_ms ms)." >&2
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

expect_focus_held() {
    if ! device dumpsys audio | grep -F -A30 'Audio Focus stack entries' | grep -Fq "$package"; then
        echo "$package does not hold audio focus while playing." >&2
        exit 1
    fi
    echo "Audio focus held by $package"
}

expect_asleep() { device dumpsys power | grep 'mWakefulness=Asleep'; }

expect_playback PLAYING
device dumpsys media_session | grep -F "Media button session is $package/"
first_title=$(session_title)
[[ -n $first_title ]] || { echo 'The session shows no metadata description.' >&2; exit 1; }
if [[ -n $expected_title ]] && [[ $first_title != *"$expected_title"* ]]; then
    echo "Session metadata '$first_title' does not identify '$expected_title'." >&2
    exit 1
fi
if ((artwork)); then
    if ! device dumpsys notification --noredact | grep -F -A40 "pkg=$package" | grep -qE 'android\.largeIcon=Icon|largeIcon=Icon'; then
        echo "Active media notification for $package is missing cover artwork." >&2
        exit 1
    fi
    echo "Media notification carries artwork"
fi
start_pos=$(session_position)
device input keyevent SLEEP
for _ in {1..20}; do
    if device dumpsys power | grep 'mWakefulness=Asleep' >/dev/null; then
        break
    fi
    sleep "$poll"
done
expect_asleep
if ((advance)); then
    expect_title "$first_title" other 150
    if [[ -n $expected_title ]]; then
        second_title=$(session_title)
        [[ $second_title == *"$expected_title"* ]] || {
            echo "Advanced metadata '$second_title' lost book title '$expected_title'." >&2
            exit 1
        }
    fi
    if [[ -n $start_pos ]]; then
        expect_position "$start_pos" up
    fi
    expect_playback PLAYING
    expect_asleep
fi
if ((track_end)); then
    expect_playback PAUSED 150
    expect_asleep
    end_pos=$(session_position)
    device cmd media_session dispatch play
    expect_playback PLAYING
    if [[ -n $end_pos ]] && ((end_pos > 2000)); then
        restarted=0
        for _ in {1..30}; do
            pos=$(session_position)
            if [[ -n $pos ]] && ((pos < end_pos)); then
                echo "Replay restarted from beginning: $end_pos ms -> $pos ms"
                restarted=1
                break
            fi
            sleep "$poll"
        done
        ((restarted)) || { echo "Replay did not restart below $end_pos ms." >&2; exit 1; }
    fi
fi
if ((skip)); then
    middle=$(session_title)
    before_skip=$(session_position)
    device cmd media_session dispatch next
    expect_title "$middle" other
    expect_playback PLAYING
    if [[ -n $before_skip ]]; then
        expect_position "$before_skip" up
    fi
    after_next=$(session_title)
    after_pos=$(session_position)
    device cmd media_session dispatch previous
    expect_title "$after_next" other
    expect_title "$middle" same
    if [[ -n $after_pos ]]; then
        expect_position "$after_pos" down
    fi
    expect_playback PLAYING
    expect_asleep
fi
if ((focus)); then
    expect_focus_held
fi
if ((seek)); then
    fwd_ms=$((skip_forward * 1000))
    back_ms=$((skip_back * 1000))
    device cmd media_session dispatch pause
    expect_playback PAUSED
    start=$(session_position)
    [[ -n $start ]] || { echo 'The session shows no position.' >&2; exit 1; }
    device cmd media_session dispatch fast-forward
    expect_relative_seek "$start" "$fwd_ms"
    forward=$(session_position)
    device cmd media_session dispatch rewind
    expect_relative_seek "$forward" "-$back_ms"
    expect_playback PAUSED
    device cmd media_session dispatch play
    expect_playback PLAYING
    playing_start=$(session_position)
    [[ -n $playing_start ]] || { echo 'The session shows no position while playing.' >&2; exit 1; }
    device cmd media_session dispatch fast-forward
    expect_relative_seek "$playing_start" "$fwd_ms" 7000
    expect_playback PLAYING
    playing_fwd=$(session_position)
    device cmd media_session dispatch rewind
    expect_relative_seek "$playing_fwd" "-$back_ms" 7000
    expect_playback PLAYING
fi
if ((timer)); then
    timer_attempts=$((timer_secs * 10))
    expect_playback PAUSED "$timer_attempts"
    expect_asleep
    sleep 2
    expect_playback PAUSED 1
    device cmd media_session dispatch play
    expect_playback PLAYING
fi
device cmd media_session dispatch pause
expect_playback PAUSED
if ((focus)); then
    sleep 3
    expect_playback PAUSED 1
    # Unplugging while manually paused must keep playback paused.
    device su 1000 am broadcast --receiver-registered-only -a android.media.AUDIO_BECOMING_NOISY -p "$package"
    sleep 2
    expect_playback PAUSED 1
fi
device cmd media_session dispatch play
expect_playback PLAYING
if ((focus)); then
    expect_focus_held
fi
# Android sends this protected broadcast before rerouting headphones to the speaker.
device su 1000 am broadcast --receiver-registered-only -a android.media.AUDIO_BECOMING_NOISY -p "$package"
expect_playback PAUSED
if ((focus)); then
    sleep 2
    expect_playback PAUSED 1
fi
expect_asleep
