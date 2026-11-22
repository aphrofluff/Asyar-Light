# Windows runtime benchmarks

Measures what a launcher build costs while it runs: memory, CPU and disk I/O of its whole
process tree (the app and any helper processes it starts).

```powershell
# One build
./measure.ps1 -Build @{ light = '..\..\asyar-launcher\target\release\asyar.exe' }

# Compare two builds, five runs each
./measure.ps1 -Build @{ before = 'C:\builds\old\asyar.exe'; after = 'C:\builds\new\asyar.exe' } -Runs 5
```

What it does:

1. Points every build at a throwaway profile (`ASYAR_LIGHT_PROFILE=bench`) and deletes it first,
   so your real settings, usage and login entry are never touched.
2. Runs each build once for 30 seconds as a discarded warm-up.
3. Launches each build `-Runs` times for `-Seconds` (default 90), rotating which goes first,
   and samples the process tree every 0.5 s with `sample-process-tree.ps1`.
4. Prints medians and writes per-run samples plus `summary.json` to `results/`.

| Column          | Meaning                                                                     |
| --------------- | --------------------------------------------------------------------------- |
| Startup CPU (s) | CPU time of the whole tree in the first 30 s (first third of a shorter run) |
| Idle CPU (%)    | Average CPU over the last third of the run, as % of one core                |
| Private MB      | Memory committed by the processes for themselves at the end                 |
| Working set MB  | Physical memory in use at the end                                           |
| Disk read MB    | Bytes read from disk over the run                                           |
| Processes       | Size of the process tree at the end                                         |

Close other heavy apps first and keep the machine on mains power; results are only
comparable within one session.
