# Single-thread evaluator measurements

Baseline `be1ccb0`, Linux x86-64, i5-12600KF, Rust 1.99.0. Use the release bench with `--no-default-features --locked --offline` for both binaries. This keeps plugin timing instrumentation off. These historical measurements used the interpreter at that commit.

| Workload and scope | Largest exclusive native CPU sample shares | Callgrind observation |
| --- | --- | --- |
| Wide, stable settle | Cached evaluator 48.4%, resolution update 14.9%, bit resolution 14.1% | 2,057 evaluator calls, 24,842 self instructions/call |
| Deep, stable settle | Output materialization 22.2%, resolution update 21.3%, batch commit 9.9% | 651,264 incremental output writes plus 1,590 full materialization writes |
| Single-cycle, stable settle | interpreter dispatch 70.5%, resolution update 3.4%, cached evaluator 2.9% | 18,882 instance evaluator calls within the fixed four-trace process |
| Single-cycle, event advance | interpreter dispatch 85.3%, fuel consumption 1.3% | 131 whole-project advances, including initialization and reset |

Current clocked benchmarks load [single-cycle.lrs](../../../examples/course/single-cycle.lrs) and [register-file.lrs](../../../examples/cli/register-file.lrs). The four-state digests below remain the reference for these native projects.

The wide fixture changes one of 64 independent inputs per iteration. Its evaluator validates every boundary drive, including unchanged drives. The stable adapter searches the committed drive tree by port on each read. Test binding those ports to the existing instance-local resolution slots when preparing the plan. Keep the public evaluator's port-based API, validation, consumer queue and materialization order.

The native figures come from 1 kHz gperftools CPU samples with the named project operation on the stack. Sample counts in scope were 730, 4,236, 4,380 and 1,748 respectively. Inlined work is charged to the containing symbol. Callgrind counts come from separate runs collecting only inside `ProjectSimulator::settle_compiled` or `ProjectSimulator::advance`. The stable workload uses three warmup traces and one measured trace under Callgrind; the event workload uses the CPU event-reference test. These counts include the initial settle and reset boundaries in scope. Timed comparisons use native, uninstrumented runs.

To reproduce the stable counts, build the bench as above and run, for example:

```sh
valgrind --tool=callgrind --collect-atstart=no \
  '--toggle-collect=*ProjectSimulator*::settle_compiled' \
  --callgrind-out-file=/tmp/slew-wide.cg target/release/slew-bench wide --runs 1
callgrind_annotate --auto=no --inclusive=yes --tree=calling /tmp/slew-wide.cg
```

## Paired release results

The candidate binds stable boundary ports to committed driver slots once per topology. Baseline and candidate ran on Linux CPU 15, an E-core with no SMT sibling, under the powersave governor. Each pair used fresh processes on the same core, alternating baseline-first and candidate-first. Both binaries ran three warmup traces and 20 measured traces per process. Each table entry shows the median of the corresponding process statistics. Throughput includes the input change or tick and all settles for that iteration.

| Workload | Pairs | Iterations/s before → after | Change | Settle p50 before → after (ms) | Settle p95 before → after (ms) | Four-state digest |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Wide | 4 | 233,582 → 277,984 | +19.0% | 0.003898 → 0.003212 | 0.004238 → 0.003515 | `a817e833dd81da75` |
| Deep | 4 | 11,671 → 12,678 | +8.6% | 0.085669 → 0.078397 | 0.089159 → 0.081852 | `17090361c775bb25` |
| Single-cycle | 10 | 2,386 → 2,317 | −2.9% | 0.136896 → 0.140286 | 0.865119 → 0.880248 | `73171884c0465aad` |
| Plugin | 10 | 3,161 → 3,119 | −1.3% | 0.110570 → 0.111661 | 0.316362 → 0.320967 | `a2689cffb70ff825` |

The clocked workloads had four initial pairs and six follow-up pairs. The plugin's first four pairs showed a 5.6% increase in total cold time. A dedicated cold check used 32 further alternating pairs with one first-settle observation per fresh process. It gave 8.935 → 9.137 ms for total cold time and 0.663 → 0.690 ms for first settle, increases of 2.3% and 4.1%. OS file pages were warm. The plugin's complete hot iteration p50 varied across processes. The medians across the ten processes moved from 0.250 to 0.265 ms, with a median within-pair change of +3.1% and three pairs slower by over 5%.

| Workload | Total cold before → after (ms) | Plan preparation before → after (ms) | First settle before → after (ms) |
| --- | ---: | ---: | ---: |
| Wide | 6.342 → 6.142 | 4.280 → 4.231 | 0.274 → 0.261 |
| Deep | 2.115 → 2.085 | 0.963 → 0.928 | 0.171 → 0.150 |
| Single-cycle | 25.628 → 25.755 | 5.268 → 5.322 | 1.923 → 1.910 |
| Plugin (32 dedicated cold pairs) | 8.935 → 9.137 | 0.856 → 0.871 | 0.663 → 0.690 |

All four wide pairs cleared the 10% throughput gate (+14.1% to +25.8%). The scoped wide Callgrind run recorded 88,356,731 → 70,939,602 instructions. Each build executed the same logical work, with matching step counts, ticks, diagnostics and digests. The CPU and plugin workloads showed small throughput losses. Stage 0 used an earlier build and a different process order. The decision uses the paired Stage 4 baseline.

Keep the indexed boundary reads. End this round of single-thread optimization here. More changes to scheduling, queues or allocation would need a representative target with a measured bottleneck and a separate comparison.

## Stable evaluator with ABI 5

This separate comparison uses `4257acc` → `74bc61e` on Linux, i5-12600KF logical CPU 8, Rust 1.100.0. At 32,768 Hz, native desktop samples attributed 15.18% of Pipeline Fit simulation cycles to `Simulator::schedule_storage` and 11.58% of Greeter cycles to `BitRead::get` at 120 Hz. The changes streamline storage sampling and gathered reads, drain a topological bitset directly into dense resolution, and reuse plugin input buffers.

Each workload used four fresh release process pairs, alternating which binary ran first, with `--no-default-features --locked` and three warmup runs. The rates are medians across processes. All pairs matched the four-state digests above, ticks, steps, pass counts, instruction counts and plugin calls.

| Workload | Runs per process | Iterations/s before → after | Change | Settle p95 before → after (µs) |
| --- | ---: | ---: | ---: | ---: |
| Wide | 160 | 2,209,657 → 2,686,519 | +21.6% | 0.327 → 0.308 |
| Deep | 32 | 76,439 → 105,089 | +37.5% | 13.806 → 9.928 |
| Single-cycle | 180 | 106,460 → 121,539 | +14.2% | 20.709 → 17.632 |
| Plugin | 100 | 253,196 → 279,505 | +10.4% | 4.589 → 4.268 |

The range divided by the median reached 15.2% on baseline Deep and 5.7% on candidate Wide. Every candidate process still exceeded its paired baseline. Independent full-speed runs of 32,768 ticks improved from 39,620 to 48,930 ticks/s on Pipeline and 39,346 to 47,711 ticks/s on LumenOS Greeter.

## Packed reads and small operations

Step 3 (`67a0a52` → `bf63cd1`) packed contiguous pulled reads and reduced Lumen plugin copying. Step 4 (`bf63cd1` → `9ba8b44`) bypassed the scratch port array for unary and binary gates and two-way muxes, cached direct-net widths and grouped adjacent hierarchy updates. A packed driver mirror slowed Pipeline by 11.0% in a separate trial and was dropped.

Both comparisons used four alternating AB/BA release pairs on the i5-12600KF, CPU 8, Rust 1.100.0. Rates are median ticks/s or iterations/s. Changes are medians of within-pair percentages. Each comparison measured `bf63cd1` independently.

| Workload | Step 3 before → after | Paired change | Step 4 before → after | Paired change |
|---|---:|---:|---:|---:|
| `pipeline-interrupt.lrs` | 46,718 → 46,994 | +0.55% | 48,446 → 49,659 | +2.56% |
| `lumen_soc.lrs` Greeter | 47,024 → 59,653 | +27.09% | 61,673 → 61,837 | +1.62% |
| LumenOS `bringup.hex` | 40,861 → 52,346 | +28.11% | 54,705 → 55,173 | +1.01% |
| Wide | 2,649,434 → 2,625,007 | −0.75% | 2,839,109 → 2,742,102 | −3.52% |
| Deep | 103,266 → 105,110 | +1.32% | 110,006 → 123,227 | +11.84% |
| Single-cycle | 113,101 → 116,541 | +2.70% | 122,530 → 124,706 | +1.76% |
| Plugin | 262,157 → 258,427 | −1.40% | 282,438 → 280,426 | −0.91% |

Pipeline and Greeter ran 65,536 ticks in Step 3 and 32,768 in Step 4. Bring-up ran 13,777 ticks in each. The four `slew-bench` cases used `--no-default-features --locked`, three warmups and 500, 160, 500 and 512 measured runs respectively. Wide slowed in all four Step 4 pairs and Plugin slowed in three. All seven Step 4 cases matched raw four-state signals throughout the hierarchy, tick and step counts, pass counts, instruction counts and plugin calls.
