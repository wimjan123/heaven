# Idle work and startup measurements

Headless Vulkan on an RTX 3080 with driver 615.78.08, Ryzen 7 5700X3D, Slang 2026.24.2.
Changes 1 to 4 are cumulative, starting at `9a97d4a`. The app uses
`Settle::Own(Quality::Quality)` at 1920 × 1080 with 659 objects and 138 lights.
The machine was shared. CPU load varied enough to affect the timing comparisons.

The warm runs drew 500 frames with a moving camera and waited after each draw.
The idle measurement timed 1,000 more calls to `Gpu::idle` after the last wait.
Empty runs used new directories for SPIR-V, modules, driver disk cache and
`pipelines.bin`, then drew 25 frames. Startup includes initialization, asset loading,
eight warmup frames and a clear. Paced runs used 20 ms intervals and warm caches.
The app reported draw and wait times separately. Frame times exclude pacing and readback.

## Three runs per configuration

Medians across processes. Draw p99 is the median of the three per-run percentiles.
RSS is peak resident memory sampled every 100 ms. The CPU column measures process
CPU time over the full run, including readback. The first run to populate the warm
cache is excluded. Empty runs with 25 frames are for startup measurements only.

| Change | Startup ms | RSS MiB | Draw p50 ms | Draw p99 ms | Idle µs/call | CPU s | Frame p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Base | 413.8 | 1651.2 | 0.502 | 1.287 | 33.427 | 2.7 | 7.192 |
| 1. Paired builds | 553.2 | 1648.3 | 0.446 | 1.046 | 38.805 | 3.01 | 8.202 |
| 2. Memory returns | 406.3 | 1627.1 | 0.452 | 1.14 | 24.051 | 2.73 | 8.134 |
| 3. Lazy Slang | 498.9 | 635.4 | 0.629 | 2.77 | 30.768 | 1.39 | 7.949 |
| 4. Selected passes | 621.4 | 638.0 | 0.443 | 1.003 | 29.47 | 1.71 | 6.867 |
| 2. Empty | 21385.9 | 2389.0 |  |  |  | 29.53 |  |
| 3. Empty | 23376.0 | 2386.4 |  |  |  | 32.59 |  |
| 4. Empty | 15129.9 | 2630.3 |  |  |  | 28.94 |  |
| 4. Paced | 501.1 | 627.0 | 0.582 | 6.386 | 25.201 | 2.69 | 59.049 |
| 4. Paced repeat | 418.9 | 598.6 | 0.56 | 1.189 | 24.524 | 2.17 | 26.347 |

The idle path still waits for Vulkan. The queue test verifies zero messages with
no outstanding frees and a fence while the driver is still freeing memory.
On a warm cache, the compiler pool stays closed. On an empty cache, the selected
passes produced 32 binaries instead of 34. The driver built the split pair
concurrently, trading higher peak RSS during compilation for shorter startup.

## Conditions and individual runs

Values within each column follow run order. Load is the mean of the one-minute
load average sampled every 100 ms. Busy is the share of CPU time outside idle
and I/O wait over each run. Each GPU check shows utilization percent before/after
under an exclusive lock. Free memory is the lowest of the six readings in MiB.

| Change | Startup ms | RSS MiB | Load | Busy % | GPU % | Free MiB |
| --- | --- | --- | --- | --- | --- | ---: |
| Base | 559.8, 413.8, 405.2 | 1598.1, 1670.6, 1651.2 | 7.32, 6.96, 6.58 | 59.3, 7.7, 12.2 | 0/0, 0/0, 0/0 | 8837 |
| 1. Paired builds | 682.3, 553.2, 418.4 | 1658.4, 1638.6, 1648.3 | 5.79, 5.44, 5.39 | 7.0, 83.1, 17.5 | 0/0, 0/0, 0/2 | 8277 |
| 2. Memory returns | 576.2, 378.9, 406.3 | 1647.9, 1627.1, 1625.8 | 5.37, 4.29, 4.33 | 17.7, 19.2, 26.0 | 0/2, 0/1, 0/1 | 8271 |
| 3. Lazy Slang | 750.9, 498.9, 448.3 | 643.8, 568.4, 635.4 | 6.62, 7.52, 6.71 | 79.3, 88.1, 12.9 | 0/0, 0/2, 0/0 | 8279 |
| 4. Selected passes | 621.4, 404.3, 744.7 | 648.8, 624.9, 638.0 | 6.86, 6.6, 7.75 | 33.0, 30.7, 44.2 | 0/0, 0/0, 4/0 | 8838 |
| 2. Empty | 20816.6, 21385.9, 34085.4 | 2361.5, 2389.0, 2463.1 | 4.82, 3.92, 6.17 | 15.0, 19.7, 72.8 | 2/0, 1/0, 1/0 | 8271 |
| 3. Empty | 23376.0, 20793.1, 25003.5 | 2386.4, 2400.9, 2377.4 | 6.82, 5.23, 4.9 | 37.4, 12.4, 47.6 | 0/0, 0/0, 4/0 | 8279 |
| 4. Empty | 15129.9, 14600.3, 17848.9 | 2683.6, 2550.0, 2630.3 | 8.67, 7.99, 9.76 | 62.4, 61.3, 72.9 | 0/0, 0/0, 0/0 | 8826 |
| 4. Paced | 501.1, 398.1, 907.4 | 661.2, 600.7, 627.0 | 9.39, 8.32, 10.09 | 25.0, 71.9, 42.9 | 4/0, 3/0, 2/0 | 8385 |
| 4. Paced repeat | 480.5, 418.9, 407.1 | 591.7, 598.6, 600.9 | 16.5, 14.82, 13.16 | 55.7, 45.1, 28.6 | 0/0, 0/0, 1/0 | 8818 |

## Live editing

With a warm disk cache, a process that never needs Slang skips all compiler
sessions. The **first uncached edit is slower by default**. An editor can call
`heaven_gpu::Shaders::prepare_reload()` once on entering editing mode. This starts
the workers asynchronously and keeps them for the process lifetime. Calling it
immediately before a save can still leave the first edit waiting.

Three new processes per case loaded a cached compute shader, waited one second,
then changed its source five times through a temporary overlay. Each edit had
a new cache key. The table shows wall time in `Shaders::refresh`. Load is the
mean sampled during each run. Each pair of GPU readings brackets one run.

| Case | First edit ms | Median of next four ms per run | Mean load | GPU % | Minimum free MiB |
| --- | --- | --- | --- | --- | ---: |
| Eager | 62.2, 77.2, 64.7 | 60.5, 63.7, 65.7 | 6.26, 5.61, 6.85 | 0/0, 0/0, 0/0 | 8830 |
| Lazy | 244.3, 257.9, 238.3 | 60.4, 64.3, 60.5 | 4.37, 7.44, 6.31 | 0/0, 0/4, 0/0 | 8830 |
| Prepared | 257.3, 69.6, 62.8 | 100.3, 61.2, 60.7 | 5.70, 6.68, 5.99 | 0/0, 0/0, 0/0 | 8836 |

The compiler change on its own had mixed cold timings under different CPU
loads. Its median rose from 21.39 s to 23.38 s. The combined changes reduced
cold startup despite the initial compiler cost.

## Picture checks

A floor, five coloured boxes and a sphere light were traced at 256 × 144.
The comparison covers frames 1, 4 and 12 in each of three successive modes,
`Own(Quality::Quality)`, `Patience(2)` and `Own(Quality::Quality)` again. All nine RGBA buffers
matched the base byte for byte. The 1080p app varied across runs even on the
base, so long camera moves do not establish bit identity.
Three 1080p runs on each build produced the same two frame-25 PNG hashes
with the same frequencies, in different order. The comparison used the same
driver and shader sources. No frame-500 hashes matched across baseline runs.

## Remaining cost at 50 Hz

Across three 500-frame runs, 0, 20 and 122 frames exceeded 20 ms. Frame p99
was 15.26, 59.05 and 66.51 ms. Free GPU memory changed by more than 400 MiB
during each of the latter two runs. The endpoint checks cannot rule out other
GPU activity during those runs.

A second series sampled compute processes every 200 ms. Only the renderer and
the same pre-existing process appeared. The 500-frame runs had 8, 7 and 0
frames above 20 ms, with frame p99 of 26.35, 26.43 and 15.73 ms. All 15 late
frames fell in two short stretches where the unchanged `calm` pass peaked at
17.46 and 17.66 ms. The 14 ms p99 target and zero missed deadlines remain unmet.
