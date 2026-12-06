#!/bin/sh
# Offline yt-dlp substitute for server download worker tests.
root=${0%/*}
if [ "$1" = '-nostdin' ]; then
    for output do :; done
    case "$output" in
      *.mp3) cp "$root/fixture.mp3" "$output" ;;
      *.flac) cp "$root/fixture.flac" "$output" ;;
      *) exit 1 ;;
    esac
    exit $?
fi
lookup=false
previous=
ffmpeg=
format=best
for arg do
    if [ "$arg" = '--dump-single-json' ]; then lookup=true; fi
    if [ "$previous" = '--ffmpeg-location' ]; then ffmpeg=$arg; fi
    if [ "$previous" = '--audio-format' ]; then format=$arg; fi
    previous=$arg
done
if [ "$lookup" = true ]; then
    case "$arg" in
      'https://www.youtube.com/watch?v=abcdefghijk')
        printf '%s\n' '{"id":"abcdefghijk",
"title":"Video title","channel":"Artist","duration":1}' ;;
      'ytsearch5:Artist Video title')
        printf '%s\n' '{"entries":[
{"id":"01234567890","title":"Video title","channel":"Cover Band","duration":1},
{"id":"ABCDEFGHIJK","title":"Other recording","channel":"Artist","duration":1},
{"id":"abcdefghijk","title":"Video title","channel":"Artist","duration":1}]}' ;;
      ytsearch5:*)
        printf '%s\n' '{"entries":[{"id":"abcdefghijk",
"title":"Video title","channel":"Artist","duration":1}]}' ;;
      *) exit 1 ;;
    esac
    exit 0
fi
case "$ffmpeg" in
    /*) test -x "$ffmpeg" || exit 1 ;;
    *) exit 1 ;;
esac
case "$(cat "$root/mode")" in
    blocked)
        printf '%s\n' "Sign in to confirm you're not a bot. DO_NOT_LEAK" >&2
        exit 1 ;;
    fail) printf '%s\n' 'password=DO_NOT_LEAK' >&2; exit 1 ;;
    corrupt) printf 'not audio' > audio.wav ;;
    extra) cp "$root/source audio.wav" audio.wav; printf junk > extra ;;
    slow) printf part > audio.part
        sleep 30 &
        printf '%s\n' "$!" > "$root/child.pid"
        wait ;;
    *)
        case "$format" in
            best) cp "$root/source audio.wav" audio.wav ;;
            *) exit 1 ;;
        esac ;;
esac
