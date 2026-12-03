#!/bin/sh
# Offline yt-dlp substitute for API tests.
root=${0%/*}
for argument do
    if [ "$argument" = '--dump-single-json' ]; then
        printf '%s\n' '{"entries":[{"id":"abcdefghijk",
"title":"Local fixture","channel":"Offline artist","duration":1}]}'
        exit 0
    fi
done
if [ "$(cat "$root/provider-mode")" = fail ]; then
    printf '%s\n' 'fixture-secret-must-not-leak' >&2
    exit 1
fi
cp "$root/download.wav" audio.wav
