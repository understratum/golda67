| Fixture | B0 p50 ns | B1 p50 ns | Paired p50 delta | Paired p95 delta |
|---|---:|---:|---:|---:|
| scalar | 961 | 1076 | +11.3% | -12.3% |
| owner | 9928 | 10016 | -1.6% | +21.8% |
| borrow | 12273 | 12213 | -1.5% | +7.6% |
| indirect | 20795 | 19747 | -6.2% | -5.4% |
| simd64 | 47146 | 43995 | -3.8% | +4.6% |
| readonly_call | 51447 | 49252 | -2.5% | -1.6% |
| parameter_store | 53654 | 52257 | -3.0% | +1.1% |
| composed_snapshot | 104888 | 107364 | -0.6% | -3.8% |
| calls128 | 854375 | 828105 | +0.2% | -8.1% |

Delta = median of within-pair B1/B0 - 1, not a ratio of independently selected best runs.
Process p50/p95 are quantiles of repeated sample timings, not individual-call latency.
Pair min/max ranges are in summary.csv; they are not confidence intervals.
This microbenchmark does not establish roadmap whole-pipeline/RSS performance gates.
