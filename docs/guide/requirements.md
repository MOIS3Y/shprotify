# System requirements

For the [Docker quick start](./quick-start.md), use a Linux machine
with an x86-64 (AMD64) processor and Docker Compose. Run `uname -m`
to check the architecture. The published image targets `x86_64`.
If the output is `aarch64`, there is no prebuilt image for that platform.

Listeners need a modern browser with WebAssembly support. The device
decodes the audio, so check [format support](../reference/formats.md)
on the devices you plan to use.

## CPU and memory

For a small home library, try two virtual cores and 1 GiB of RAM for
the server in addition to what the operating system needs. Treat this
as a starting estimate. Measure your own workload before setting a hard
limit, especially when analyzing long recordings or importing music.

We tested the full Nix build with the Web client on Linux x86-64 with a
Ryzen 7 9700X. The library contained 1,000 synthetic 30-second mono FLAC
files at 44.1 kHz without artwork. We ran each task separately.

| Server activity | Process memory (RSS) |
| --- | ---: |
| After sign-in, before scanning | 33 MiB |
| Indexing a folder | Up to 39 MiB |
| 8 concurrent audio stream transfers | Up to 44 MiB |
| Analyzing all recordings with Bliss | Up to 297 MiB |

In a separate run, we restricted the server to two logical CPUs and
analyzed 20 three-minute tracks in the same format with Bliss. Peak RSS
reached 403 MiB. If you have long recordings, try a few before analyzing
the entire library.

These figures cover only the server process. They exclude the
browser, OS file cache, external utilities and neural models. The process
may retain memory after analysis. To reduce load, [limit analysis
duration](./analysis.md) and [schedule jobs](./automation.md) at different times.

## Disk space

Connected folders stay in place. Music uploaded through the app needs
space in [managed storage](./library.md). Allow extra space for SQLite,
temporary files and backups.

The same test library had 100 albums with 10 tracks each. Here is how
the database grew as we added data.

| Catalog state | SQLite size |
| --- | ---: |
| Empty catalog with one account | 1.0 MiB |
| 1,000 tagged tracks | 2.1 MiB |
| After Bliss analysis | 2.4 MiB |
| After adding 100 PNG covers of about 100 KiB each | 12.3 MiB |

The figures count database pages and exclude the write-ahead log and
other SQLite side files. Listening history, lyrics and artwork affect the
result. For example, 1,000 stored covers at 500 KiB each take about
488 MiB for the images alone.

Scan a few representative albums and compare the size of your data folder
before and after. From the [quick-start directory](./quick-start.md),
check disk usage and container load.

```sh
du -sh data/
docker compose stats --no-stream shprotify
```

The first command includes imported music. The second shows a snapshot of
the entire container. Leave room for a [backup](./operations.md) before upgrading.
