# R2 limits inventory (B0 core, generated)

schema: `golda.r2.limits-inventory.v1`  fingerprint: `dbeea261ede38515`  rows: mask 63 / table 376 / budget 89


Static scan of src/*.rs, runtime/**/*.gld and selfhost/**/*.gld. mask rows are fixed-width word sites (`1u128 << i`, `u64::MAX << i`, index shifts) recorded with the word width = the object domain and whether a bound was found within 3 lines; table rows are fixed-size arrays and usize consts = object capacity; budget rows are diagnostics whose text contains budget/limit + exceeded, recorded with every numeric guard on the site or the line above. Numbers are capacities and widths, not measurements of runtime cost. The runtime side is the contour harness selfhost/tools/r2_scale_contour.py (CI job r2-scale-contour), which turns these capacities into observed outcomes on the 127/1k/16k/64k ladder from selfhost/tools/r2_scale_gen.py; the gate of record for unproven fixed-width indices is selfhost/tools/r2_wrap_gates.py with selfhost/r2/wrap-gates.json.


## Headline

- fixed mask word domains: **8, 32, 64, 128** (objects/bytes addressable per word); widest object domain **128**
- by tree zone (`b0` = src/ + runtime/ + selfhost/, `tests` = tests/ fixtures): mask 59 b0 + 4 tests; table 169 b0 + 207 tests; budget 85 b0 + 4 tests
- mask sites 63, of which **38** have no bound within 3 lines (the ±6-line window used by `r2_wrap_gates.py` is the gate of record)
- fixed capacity histogram (capacity: sites): 16: 68, 4096: 32, 144: 32, 64: 28, 32: 27, 512: 16, 256: 16, 128: 13
- **68** fixed-size collections of 16 elements = 38 in b0 sources + 30 in tests/ fixtures (the R1-GROW row: `ArrayList.items: [int; 16]` and friends; only the b0 half is a claim about shipped limits)
- named budget diagnostics (24 shown of 89): SIMD origin-transfer budget exceeded; aggregate field fact budget exceeded; aggregate field snapshot budget exceeded; aggregate snapshot memory budget exceeded; allocation payload-state budget exceeded; borrow-state memory budget exceeded; combined borrow/byte-state memory budget exceeded; compile-time resource budget exceeded; dynamic interprocedural heap-state budget exceeded; effect summary work limit exceeded; fresh allocation object budget exceeded; graph construction budget exceeded


## Mask sites without a nearby bound (silent-wrap candidates)

| file | line | word width = object domain | site |
| --- | --- | --- | --- |
| `src/codegen_x86_64.rs` | 7836 | 64 | `self.emit(&[0x48,0xBA]); self.emit(&(1u64<<62).to_le_bytes());` |
| `src/comptime_mega.rs` | 550 | 64 | `bm[(b >> 6) as usize] |= 1u64 << (b & 63);` |
| `src/egraph.rs` | 735 | 64 | `scale: (1u64 << k) as u8,` |
| `src/fp_policy.rs` | 7 | 64 | `if x.is_nan(){return if y.is_nan(){a|(1u64<<51)}else{b};}` |
| `src/frontend.rs` | 1192 | 64 | `let mask = ((1u64 << n) - 1) as i64;` |
| `src/frontend.rs` | 1210 | 64 | `SirExpr::Int((1u64 << n) as i64),` |
| `src/frontend.rs` | 1224 | 64 | `let sign = SirExpr::Int((1u64 << (n - 1)) as i64);` |
| `src/frontend.rs` | 1240 | 64 | `let mask = (1u64 << n) - 1;` |
| `src/frontend_v10_intrinsics.rs` | 367 | 64 | `let mask = (1u64 << plan.table_bits) - 1;` |
| `src/hw_safety.rs` | 467 | 64 | `(1u64 << (64 - hi_u.leading_zeros())) - 1` |
| `src/lexer.rs` | 1190 | 64 | `if idx == bytes.len() && digits > 0 && (0..=15).contains(&frac_digits) && mant <= (1u64 <<` |
| `src/lir_x86_64.rs` | 317 | 8 | `let scale = 1u8 << (sib >> 6);` |
| `src/memory_oracle.rs` | 327 | 64 | `SliceSet {elem_size,is_f32}=>{let v=get(0)?;let Value::View(p,n)=v else{return Err(invalid` |
| `src/oracle_vm.rs` | 1071 | 64 | `let shift=(52-exp) as u32;let unit=1u64<<shift;let discarded=abs&(unit-1);let base=abs&!(u` |
| `src/pgo_branch.rs` | 28 | 64 | `mask |= 1u64 << (v as u32);` |
| `src/reference_eval.rs` | 183 | 64 | `let mask = if elem_size >= 8 { u64::MAX } else { (1u64 << (elem_size * 8)) - 1 };` |
| `src/sir_byte_masks.rs` | 64 | 128 | `for (object,range) in self.ranges.iter().enumerate(){if objects&(1u128<<object)!=0{if let ` |
| `src/sir_byte_masks.rs` | 68 | 128 | `for (object,range) in self.ranges.iter().enumerate(){if keep&(1u128<<object)==0{if let Som` |
| `src/sir_lifetime.rs` | 368 | 128 | `}}self.write(state,1u128<<cell,value,check)?;` |
| `src/sir_lifetime.rs` | 1227 | 128 | `for (index,a) in words.into_iter().enumerate(){self.write_field(state,1u128<<i,index,a,che` |
| `src/sir_lifetime.rs` | 1289 | 128 | `let writes=if memory_result.is_some(){loan_memory.as_ref().map_or(write_places,|m|m.dirty.` |
| `src/sir_loan_memory.rs` | 96 | 128 | `for cell in 0..2{for word in 0..2{assert_eq!(m.load(1u128<<(cell+1),Some(word as u64*8),So` |
| `src/sir_memory_contracts.rs` | 187 | 128 | `if let Some(memory)=&out.memory{loop{let mut more=reachable;for(i,c)in memory.cells.iter()` |
| `src/sir_memory_contracts.rs` | 206 | 128 | `if let Some(memory)=&mut out.memory{memory.stack.clear();for(i,c)in memory.cells.iter_mut(` |
| `src/sir_memory_contracts.rs` | 419 | 128 | `if let Some(memory)=&cycle.memory{if let Some(target)=&mut caller.memory{for(i,c)in memory` |
| `src/sir_memory_contracts.rs` | 460 | 128 | `if let Some(memory)=&memory{let mut projected=memory.clone();projected.stack.clear();for(i` |
| `src/sir_regions.rs` | 192 | 128 | `if mask&(1u128<<(2*i+1))!=0{result|=self.facts[a].value;}` |
| `src/sir_regions.rs` | 193 | 128 | `if mask&(1u128<<(2*i+2))!=0{result|=self.facts[a].memory;}` |
| `src/sir_regions.rs` | 271 | 128 | `for (i,(_,_,s)) in f.params.iter().enumerate(){let n=locals[*s];a.facts[n]=Fact {value:1u1` |
| `src/stdlib.rs` | 1394 | 64 | `((i(0)? as u64) | (1u64 << (i(1)? & 63))) as i64,` |
| `src/stdlib.rs` | 1397 | 64 | `((i(0)? as u64) & !(1u64 << (i(1)? & 63))) as i64,` |
| `src/stdlib.rs` | 1400 | 64 | `((i(0)? as u64) ^ (1u64 << (i(1)? & 63))) as i64,` |
| `src/trust.rs` | 1404 | 32 | `let m_full: u32 = ((1u32 << (8 + l)) + (1u32 << l)) / u32::from(d);` |
| `src/trust.rs` | 1456 | 64 | `mask |= 1u64 << (t as u32);` |
| `src/trust.rs` | 2943 | 64 | `let m_u64 = (1u64 << 63) + 1;` |
| `tests/interprocedural_byte_contract_tests.rs` | 284 | 64 | `let mut body=Vec::new();for index in 0..3{if initial&(1<<index)!=0{body.push(store(0,index` |
| `tests/interprocedural_byte_contract_tests.rs` | 286 | 64 | `let mut initialized=[false;3];for(index,bit)in initialized.iter_mut().enumerate(){*bit=ini` |
| `tests/magic_triple_verifier_tests.rs` | 45 | 64 | `assert!(!check_magic_triple_unsigned(d as u64, 1u64 << (64 - k), 0), "pow2 unsigned admitt` |

## Fixed capacities (tables)

| file | line | name | capacity |
| --- | --- | --- | --- |
| `runtime/host/bulk_copy_probe.gld` | 11 | `bytes` | 8192 |
| `runtime/host/clock_decode.gld` | 34 | `bytes` | 16 |
| `runtime/host/directory_probe.gld` | 10 | `bytes` | 4096 |
| `runtime/host/linux_clock.gld` | 7 | `bytes` | 16 |
| `runtime/host/linux_directory.gld` | 64 | `bytes` | 48 |
| `runtime/host/linux_directory.gld` | 81 | `bytes` | 24 |
| `runtime/host/linux_elf64_artifact.gld` | 17 | `storage` | 176 |
| `runtime/host/linux_metadata.gld` | 42 | `bytes` | 144 |
| `runtime/host/linux_metadata.gld` | 59 | `short` | 143 |
| `runtime/host/linux_random_io.gld` | 24 | `bytes` | 144 |
| `runtime/host/process_probe.gld` | 5 | `bytes` | 65536 |
| `runtime/host/source_read_probe.gld` | 6 | `bytes` | 262144 |
| `runtime/host/windows_directory.gld` | 60 | `bytes` | 32 |
| `runtime/host/windows_metadata.gld` | 40 | `bytes` | 64 |
| `runtime/host/windows_metadata.gld` | 69 | `bytes` | 144 |
| `runtime/host/windows_path.gld` | 40 | `bytes` | 72 |
| `runtime/host/windows_path.gld` | 99 | `bytes` | 144 |
| `runtime/std_os_linux.gld` | 778 | `record` | 144 |
| `runtime/std_os_linux.gld` | 1101 | `copy` | 4096 |
| `runtime/std_os_linux.gld` | 1193 | `stage` | 4096 |
| `runtime/std_os_linux.gld` | 1227 | `stage` | 390 |
| `runtime/std_os_linux.gld` | 1344 | `bytes` | 16 |
| `runtime/std_os_linux.gld` | 1384 | `bytes` | 512 |
| `runtime/std_os_linux.gld` | 1759 | `record` | 28 |
| `runtime/std_os_linux.gld` | 1966 | `record` | 16 |
| `runtime/std_os_linux.gld` | 2294 | `frame` | 514 |
| `runtime/std_os_linux.gld` | 2311 | `reply` | 4096 |
| `runtime/std_os_linux.gld` | 2352 | `packet` | 512 |
| `runtime/std_os_linux.gld` | 2367 | `reply` | 512 |
| `runtime/std_os_linux.gld` | 2383 | `alias` | 253 |
| `runtime/std_os_linux.gld` | 2384 | `current` | 253 |
| `runtime/std_os_linux.gld` | 2525 | `path` | 16 |
| `runtime/std_os_linux.gld` | 2528 | `buf` | 4097 |
| `runtime/std_os_linux.gld` | 2671 | `candidate` | 253 |
| `runtime/std_os_linux.gld` | 2816 | `buf` | 16385 |
| `runtime/std_os_linux.gld` | 2859 | `copy` | 255 |
| `runtime/std_os_linux.gld` | 2907 | `pcopy` | 4096 |
| `runtime/std_os_linux.gld` | 3429 | `bytes` | 144 |
| `runtime/std_os_linux.gld` | 3449 | `snapshot` | 65536 |
| `runtime/std_os_linux.gld` | 3606 | `bytes` | 32 |
| `runtime/std_os_linux.gld` | 4021 | `bytes` | 112 |
| `runtime/std_os_linux.gld` | 4310 | `bytes` | 56 |
| `runtime/std_os_linux.gld` | 4461 | `bytes` | 256 |
| `runtime/std_os_linux.gld` | 4545 | `bytes` | 120 |
| `runtime/std_os_linux.gld` | 4880 | `record` | 416 |
| `runtime/std_os_linux.gld` | 4963 | `info` | 128 |
| `runtime/std_os_linux.gld` | 5083 | `record` | 56 |
| `selfhost/core/interner.gld` | 523 | `input` | 300 |
| `selfhost/core/maps_sets.gld` | 1101 | `state` | 17 |
| `selfhost/core/maps_sets.gld` | 1144 | `storage` | 32 |
| `selfhost/core/maps_sets.gld` | 1145 | `state` | 37 |
| `selfhost/core/maps_sets.gld` | 1291 | `storage` | 16 |
| `selfhost/core/maps_sets.gld` | 1292 | `state` | 27 |
| `selfhost/core/maps_sets.gld` | 1403 | `storage` | 64 |
| `selfhost/core/maps_sets.gld` | 1489 | `state` | 52 |
| `selfhost/core/maps_sets.gld` | 1561 | `storage_a` | 16 |
| `selfhost/core/maps_sets.gld` | 1562 | `storage_b` | 16 |
| `selfhost/core/maps_sets.gld` | 1563 | `state_a` | 17 |
| `selfhost/core/maps_sets.gld` | 1564 | `state_b` | 17 |
| `selfhost/core/native_tests.gld` | 214 | `expected` | 257 |
| `selfhost/core/native_tests.gld` | 243 | `expected` | 65 |
| `selfhost/core/project_bits_tests.gld` | 259 | `colour` | 512 |
| `selfhost/core/project_bits_tests.gld` | 339 | `flags` | 200 |
| `selfhost/core/project_bits_tests.gld` | 418 | `model` | 64 |
| `selfhost/core/project_worklist_tests.gld` | 53 | `items` | 32 |
| `selfhost/core/project_worklist_tests.gld` | 55 | `model` | 16 |
| `selfhost/core/project_worklist_tests.gld` | 91 | `items` | 16 |
| `selfhost/core/project_worklist_tests.gld` | 120 | `fifo_items` | 16 |
| `selfhost/core/project_worklist_tests.gld` | 142 | `items` | 24 |
| `selfhost/core/project_worklist_tests.gld` | 309 | `nbrs` | 20 |
| `selfhost/core/project_worklist_tests.gld` | 314 | `visits` | 20 |
| `selfhost/core/project_worklist_tests.gld` | 385 | `items` | 8200 |
| `selfhost/core/project_worklist_tests.gld` | 419 | `visited` | 4096 |
| `selfhost/core/project_worklist_tests.gld` | 435 | `items` | 132 |
| `selfhost/core/project_worklist_tests.gld` | 546 | `shapes` | 80 |
| `selfhost/core/project_worklist_tests.gld` | 551 | `degrees` | 20 |
| `selfhost/driver/artifact_copy.gld` | 10 | `storage` | 8192 |
| `selfhost/driver/project_binding.gld` | 137 | `record` | 144 |
| `selfhost/driver/project_binding.gld` | 201 | `raw` | 96 |
| `selfhost/driver/project_binding.gld` | 215 | `table` | 16 |
| `selfhost/driver/project_binding.gld` | 265 | `raw` | 64 |
| `selfhost/driver/project_binding.gld` | 318 | `raw` | 16 |
| `selfhost/driver/project_bundle.gld` | 7 | `paths` | 65536 |
| `selfhost/driver/project_bundle.gld` | 8 | `sources` | 262144 |
| `selfhost/driver/project_bundle.gld` | 9 | `nodes` | 512 |
| `selfhost/driver/project_bundle.gld` | 11 | `stack` | 128 |
| `selfhost/driver/project_bundle.gld` | 12 | `order` | 64 |
| `selfhost/driver/project_bundle.gld` | 15 | `scratch` | 4096 |
| `selfhost/driver/project_bundle_diagnostic.gld` | 24 | `paths` | 65536 |
| `selfhost/driver/project_bundle_diagnostic.gld` | 25 | `sources` | 262144 |
| `selfhost/driver/project_bundle_diagnostic.gld` | 26 | `nodes` | 512 |
| `selfhost/driver/project_bundle_diagnostic.gld` | 28 | `stack` | 128 |
| `selfhost/driver/project_bundle_diagnostic.gld` | 29 | `order` | 64 |
| `selfhost/driver/project_bundle_diagnostic.gld` | 32 | `scratch` | 4096 |
| `selfhost/driver/project_diagnostic.gld` | 3 | `digits` | 20 |
| `selfhost/driver/project_driver.gld` | 59 | `arguments` | 65536 |
| `selfhost/driver/project_driver_run.gld` | 48 | `scratch` | 8192 |
| `selfhost/driver/project_loader.gld` | 25 | `metadata` | 144 |
| `selfhost/driver/project_loader.gld` | 329 | `nodes` | 80 |
| `selfhost/driver/project_loader.gld` | 406 | `paths` | 4096 |
| `selfhost/driver/project_loader.gld` | 407 | `sources` | 65536 |
| `selfhost/driver/project_loader.gld` | 408 | `nodes` | 64 |
| `selfhost/driver/project_loader.gld` | 410 | `items` | 128 |
| `selfhost/driver/project_loader.gld` | 414 | `scratch` | 256 |
| `selfhost/driver/project_map_artifact.gld` | 118 | `bytes` | 24 |
| `selfhost/driver/project_scan.gld` | 162 | `bytes` | 512 |
| `selfhost/driver/project_scan.gld` | 186 | `bytes` | 64 |
| `selfhost/driver/project_source_diagnostic.gld` | 13 | `digits` | 20 |
| `selfhost/driver/project_source_map.gld` | 174 | `nodes` | 16 |
| `selfhost/r1/windows/directory_probe.gld` | 22 | `bytes` | 2050 |
| `selfhost/r1/windows/metadata_probe.gld` | 27 | `raw` | 66 |
| `selfhost/r1/windows/process_probe.gld` | 5 | `bytes` | 65536 |
| `selfhost/r1/windows/windows_project_diagnostic.gld` | 19 | `digits` | 20 |
| `selfhost/r1/windows/windows_project_driver.gld` | 57 | `arguments` | 65536 |
| `selfhost/r1/windows/windows_project_driver_run.gld` | 51 | `scratch` | 8192 |
| `selfhost/r1/windows/windows_project_map_artifact.gld` | 117 | `bytes` | 24 |
| `selfhost/r1/windows/windows_project_scan.gld` | 165 | `bytes` | 32768 |
| `selfhost/r1/windows/windows_project_scan.gld` | 174 | `parent_bytes` | 32768 |
| `selfhost/r1/windows/windows_project_scan.gld` | 175 | `child_bytes` | 32768 |
| `selfhost/r1/windows/windows_project_source_diagnostic.gld` | 14 | `digits` | 20 |
| `selfhost/r1/windows/windows_project_source_map.gld` | 174 | `nodes` | 16 |
| `selfhost/tests/windows/parity_record.gld` | 82 | `powers` | 32 |
| `selfhost/tests/windows/parity_record.gld` | 302 | `buffer` | 4096 |
| `selfhost/tests/windows/parity_record.gld` | 350 | `bytes` | 256 |
| `selfhost/tests/windows/parity_record.gld` | 421 | `bytes` | 4096 |
| `selfhost/tests/windows/parity_record.gld` | 477 | `empty` | 256 |
| `src/async_scheduler_x86.rs` | 15 | `handle` | 256 |
| `src/codegen_x86_64.rs` | 97 | `PAR_TEMP_QWORDS` | 16 |
| `src/frontend.rs` | 728 | `K` | 64 |
| `src/frontend_v10_intrinsics.rs` | 53 | `bytes` | 512 |
| `src/futamura.rs` | 30 | `MAX_FUTAMURA_CFG_STATES` | 512 |
| `src/input_budgets.rs` | 24 | `INVOCATION_MAX_NESTING_DEPTH` | 512 |
| `src/input_budgets.rs` | 46 | `IMPORT_MAX_MODULES` | 1024 |
| `src/input_budgets.rs` | 47 | `IMPORT_MAX_DEPTH` | 64 |
| `src/input_budgets.rs` | 58 | `FUZZER_DEFAULT_PROGRAMS` | 64 |
| `src/lazy_syntax.rs` | 8 | `MAX_DEPTH` | 128 |
| `src/lexer.rs` | 1192 | `POW10` | 16 |
| `src/par_threads_x86.rs` | 33 | `PAR_MAX_WORKERS` | 64 |
| `src/par_threads_x86.rs` | 37 | `PAR_RECORD_STRIDE` | 16 |
| `src/pe64.rs` | 56 | `IMPORT_COUNT` | 34 |
| `src/process_budget.rs` | 18 | `READ_BUFFER_SIZE` | 8192 |
| `src/reference_eval.rs` | 857 | `POOL` | 22 |
| `src/sir_param_contracts.rs` | 7 | `MAX_OPS` | 512 |
| `src/std_catalog.rs` | 2120 | `items` | 16 |
| `src/std_catalog.rs` | 2124 | `keys` | 16 |
| `src/std_catalog.rs` | 2124 | `vals` | 16 |
| `src/std_catalog.rs` | 2220 | `states` | 16 |
| `src/std_catalog.rs` | 2224 | `hashes` | 16 |
| `src/std_catalog.rs` | 2422 | `buf` | 16 |
| `src/std_catalog.rs` | 2424 | `heap` | 16 |
| `src/std_catalog.rs` | 2426 | `next_idx` | 16 |
| `src/std_catalog.rs` | 2427 | `prev_idx` | 16 |
| `src/std_catalog.rs` | 2428 | `prios` | 16 |
| `src/std_catalog.rs` | 2428 | `left` | 16 |
| `src/std_catalog.rs` | 2428 | `right` | 16 |
| `src/std_catalog.rs` | 2555 | `values` | 16 |
| `src/std_catalog.rs` | 5335 | `buckets` | 16 |
| `src/std_catalog.rs` | 5686 | `parent` | 16 |
| `src/std_catalog.rs` | 5686 | `size` | 16 |
| `src/std_catalog.rs` | 5687 | `tree` | 16 |
| `src/stoke.rs` | 215 | `TEST_VECTORS` | 32 |
| `src/superopt.rs` | 3269 | `DENSE_MAX_VALUES` | 256 |
| `src/superopt.rs` | 3271 | `DENSE_MAX_SEGMENT` | 16 |
| `src/tiers.rs` | 26 | `FUNCTION_CACHE_ENTRY_CAP` | 2048 |
| `src/trust.rs` | 1537 | `arr` | 16 |
| `src/trust.rs` | 1538 | `brr` | 16 |
| `src/trust.rs` | 2648 | `EXPR_CAPSULE_CASES` | 32 |
| `src/trust.rs` | 2652 | `EXPR_CAPSULE_CORPUS` | 24 |
| `src/trust.rs` | 4056 | `LEA_NORM_CAP` | 64 |
| `tests/allocator_policy_tests.rs` | 165 | `state` | 31 |
| `tests/allocator_policy_tests.rs` | 230 | `s` | 19 |
| `tests/allocator_policy_tests.rs` | 230 | `data` | 32 |
| `tests/allocator_runtime_tests.rs` | 147 | `storage` | 40 |
| `tests/artifact_runtime_tests.rs` | 47 | `argv` | 4096 |
| `tests/artifact_runtime_tests.rs` | 102 | `scratch` | 512 |
| `tests/artifact_runtime_tests.rs` | 129 | `image` | 4096 |
| `tests/artifact_runtime_tests.rs` | 130 | `paths` | 4096 |
| `tests/artifact_runtime_tests.rs` | 131 | `sources` | 4096 |
| `tests/artifact_runtime_tests.rs` | 132 | `nodes` | 128 |
| `tests/artifact_runtime_tests.rs` | 133 | `order` | 16 |
| `tests/clock_runtime_tests.rs` | 13 | `bytes` | 16 |
| `tests/clock_runtime_tests.rs` | 70 | `storage` | 64 |
| `tests/clock_runtime_tests.rs` | 118 | `bytes` | 32 |
| `tests/compiler_tests.rs` | 1648 | `values` | 64 |
| `tests/compiler_tests.rs` | 1652 | `odd` | 17 |
| `tests/compiler_tests.rs` | 1759 | `a100` | 100 |
| `tests/compiler_tests.rs` | 1840 | `bytes` | 128 |
| `tests/compiler_tests.rs` | 1846 | `ids` | 64 |
| `tests/compiler_tests.rs` | 1852 | `vals` | 16 |
| `tests/compiler_tests.rs` | 3007 | `GCD_PROG` | 26 |
| `tests/compiler_tests.rs` | 3303 | `PROG_A` | 29 |
| `tests/compiler_tests.rs` | 4853 | `buf` | 32 |
| `tests/compiler_tests.rs` | 4941 | `buf` | 16 |
| `tests/compiler_tests.rs` | 7269 | `rbuf` | 64 |
| `tests/compiler_tests.rs` | 7273 | `sbuf` | 144 |
| `tests/compiler_tests.rs` | 7326 | `sbuf2` | 32 |
| `tests/compiler_tests.rs` | 7357 | `bbuf` | 16 |
| `tests/compiler_tests.rs` | 7373 | `dbuf0` | 256 |
| `tests/compiler_tests.rs` | 7377 | `dbuf` | 256 |
| `tests/compiler_tests.rs` | 7402 | `lbuf` | 32 |
| `tests/directory_runtime_tests.rs` | 13 | `bytes` | 24 |
| `tests/directory_runtime_tests.rs` | 91 | `bytes` | 128 |
| `tests/directory_runtime_tests.rs` | 104 | `oversized` | 65537 |
| `tests/directory_runtime_tests.rs` | 153 | `bytes` | 48 |
| `tests/dns_tests.rs` | 184 | `d` | 64 |
| `tests/dns_tests.rs` | 185 | `e` | 254 |
| `tests/full_array_reduction_tests.rs` | 429 | `a` | 128 |
| `tests/host_bulk_tests.rs` | 33 | `bytes` | 16 |
| `tests/host_bulk_tests.rs` | 154 | `bytes` | 262144 |
| `tests/ip_address_parse_tests.rs` | 36 | `out` | 40 |
| `tests/ip_address_parse_tests.rs` | 42 | `out2` | 40 |
| `tests/ip_address_parse_tests.rs` | 62 | `buffer` | 40 |
| `tests/ip_address_parse_tests.rs` | 73 | `values` | 32 |
| `tests/linux_alloc_time_stage10_tests.rs` | 390 | `data` | 4096 |
| `tests/linux_alloc_time_stage10_tests.rs` | 479 | `pat` | 256 |
| `tests/linux_alloc_time_stage10_tests.rs` | 494 | `got` | 256 |
| `tests/linux_alloc_time_stage10_tests.rs` | 537 | `got2` | 256 |
| `tests/linux_alloc_time_stage10_tests.rs` | 601 | `pat` | 16 |
| `tests/linux_alloc_time_stage10_tests.rs` | 620 | `got` | 16 |
| `tests/linux_alloc_time_stage10_tests.rs` | 1015 | `pat` | 100 |
| `tests/linux_cwd_uname_tests.rs` | 49 | `out` | 390 |
| `tests/linux_cwd_uname_tests.rs` | 258 | `gbuf` | 4096 |
| `tests/linux_cwd_uname_tests.rs` | 295 | `huge` | 4097 |
| `tests/linux_cwd_uname_tests.rs` | 310 | `full` | 4096 |
| `tests/linux_cwd_uname_tests.rs` | 333 | `ubuf` | 390 |
| `tests/linux_cwd_uname_tests.rs` | 370 | `tiny` | 389 |
| `tests/linux_cwd_uname_tests.rs` | 376 | `big` | 500 |
| `tests/linux_cwd_uname_tests.rs` | 402 | `tiny` | 64 |
| `tests/linux_cwd_uname_tests.rs` | 407 | `slot` | 65 |
| `tests/linux_cwd_uname_tests.rs` | 411 | `half` | 130 |
| `tests/linux_cwd_uname_tests.rs` | 485 | `small` | 389 |
| `tests/linux_epoll_timerfd_tests.rs` | 24 | `none` | 32 |
| `tests/linux_epoll_timerfd_tests.rs` | 27 | `out` | 64 |
| `tests/linux_epoll_timerfd_tests.rs` | 57 | `b` | 64 |
| `tests/linux_epoll_timerfd_tests.rs` | 73 | `b32` | 32 |
| `tests/linux_epoll_timerfd_tests.rs` | 74 | `short` | 31 |
| `tests/linux_epoll_timerfd_tests.rs` | 218 | `b` | 32 |
| `tests/linux_epoll_timerfd_tests.rs` | 229 | `neg` | 16 |
| `tests/linux_epoll_timerfd_tests.rs` | 233 | `short` | 20 |
| `tests/linux_epoll_timerfd_tests.rs` | 381 | `cmd` | 160 |
| `tests/linux_epoll_timerfd_tests.rs` | 392 | `argv` | 128 |
| `tests/linux_epoll_timerfd_tests.rs` | 453 | `g` | 32 |
| `tests/linux_file_stage4_tests.rs` | 14 | `out` | 144 |
| `tests/linux_file_stage4_tests.rs` | 39 | `long` | 4096 |
| `tests/linux_file_stage4_tests.rs` | 40 | `failed` | 144 |
| `tests/linux_file_stage4_tests.rs` | 46 | `short` | 143 |
| `tests/linux_file_stage4_tests.rs` | 74 | `record` | 144 |
| `tests/linux_file_stage4_tests.rs` | 117 | `stat` | 144 |
| `tests/linux_file_stage4_tests.rs` | 183 | `words` | 144 |
| `tests/linux_getrandom_tests.rs` | 202 | `out` | 32 |
| `tests/linux_getrandom_tests.rs` | 212 | `b` | 32 |
| `tests/linux_getrandom_tests.rs` | 220 | `c` | 32 |
| `tests/linux_getrandom_tests.rs` | 243 | `a` | 32 |
| `tests/linux_identity_tests.rs` | 71 | `wrong` | 16 |
| `tests/linux_identity_tests.rs` | 211 | `out` | 262144 |
| `tests/linux_identity_tests.rs` | 246 | `raw` | 16 |
| `tests/linux_identity_tests.rs` | 270 | `raw` | 144 |
| `tests/linux_identity_tests.rs` | 273 | `short` | 16 |
| `tests/linux_identity_tests.rs` | 276 | `exact` | 144 |
| `tests/linux_identity_tests.rs` | 295 | `abuf` | 512 |
| `tests/linux_identity_tests.rs` | 717 | `b16` | 16 |
| `tests/linux_identity_tests.rs` | 720 | `b144` | 144 |
| `tests/linux_identity_tests.rs` | 729 | `b40` | 40 |
| `tests/linux_identity_tests.rs` | 734 | `b16b` | 16 |
| `tests/linux_identity_tests.rs` | 737 | `b40b` | 40 |
| `tests/linux_inotify_stage8_tests.rs` | 28 | `data` | 512 |
| `tests/linux_inotify_stage8_tests.rs` | 54 | `b` | 48 |
| `tests/linux_inotify_stage8_tests.rs` | 78 | `b` | 272 |
| `tests/linux_inotify_stage8_tests.rs` | 102 | `allowed` | 4095 |
| `tests/linux_inotify_stage8_tests.rs` | 104 | `long` | 4096 |
| `tests/linux_inotify_stage8_tests.rs` | 106 | `short` | 271 |
| `tests/linux_inotify_stage8_tests.rs` | 142 | `data` | 1024 |
| `tests/linux_inotify_stage8_tests.rs` | 179 | `data` | 272 |
| `tests/linux_inotify_stage8_tests.rs` | 281 | `bytes` | 66 |
| `tests/linux_links_tests.rs` | 258 | `out` | 64 |
| `tests/linux_links_tests.rs` | 279 | `long` | 4096 |
| `tests/linux_links_tests.rs` | 330 | `r1` | 144 |
| `tests/linux_links_tests.rs` | 331 | `r2` | 144 |
| `tests/linux_links_tests.rs` | 347 | `r3` | 144 |
| `tests/linux_links_tests.rs` | 496 | `longb` | 32 |
| `tests/linux_links_tests.rs` | 562 | `r` | 144 |
| `tests/linux_paths_meta_tests.rs` | 233 | `long` | 4096 |
| `tests/linux_process_stage5_tests.rs` | 23 | `argv` | 32 |
| `tests/linux_process_stage5_tests.rs` | 56 | `many` | 4097 |
| `tests/linux_process_stage5_tests.rs` | 59 | `large` | 65537 |
| `tests/linux_process_time_stage14_tests.rs` | 369 | `rec` | 144 |
| `tests/linux_process_time_stage14_tests.rs` | 725 | `big` | 4096 |
| `tests/linux_signal_wait_sched_tests.rs` | 290 | `buf` | 128 |
| `tests/linux_socket_address_tests.rs` | 29 | `b` | 28 |
| `tests/linux_specialized_stage8_tests.rs` | 68 | `long` | 250 |
| `tests/linux_specialized_stage8_tests.rs` | 165 | `max` | 249 |
| `tests/linux_sysinfo_sched_tests.rs` | 806 | `b` | 32 |
| `tests/linux_sysinfo_sched_tests.rs` | 1047 | `b` | 112 |
| `tests/linux_time_stage6_tests.rs` | 83 | `output` | 16 |
| `tests/linux_time_stage6_tests.rs` | 110 | `fds` | 65 |
| `tests/linux_time_stage6_tests.rs` | 111 | `interests` | 65 |
| `tests/linux_time_stage6_tests.rs` | 112 | `out` | 65 |
| `tests/linux_udp_addressed_tests.rs` | 82 | `addr` | 28 |
| `tests/linux_vector_io_stage13_tests.rs` | 388 | `pat` | 16 |
| `tests/linux_vector_io_stage13_tests.rs` | 448 | `whole` | 32 |
| `tests/linux_vector_io_stage13_tests.rs` | 584 | `got` | 16 |
| `tests/linux_vector_io_stage13_tests.rs` | 636 | `one` | 16 |
| `tests/linux_vector_io_stage13_tests.rs` | 668 | `two` | 16 |
| `tests/linux_xattr_msg_tests.rs` | 119 | `listed` | 256 |
| `tests/linux_xattr_msg_tests.rs` | 132 | `longname` | 300 |
| `tests/linux_xattr_msg_tests.rs` | 177 | `rb2` | 16 |
| `tests/linux_xattr_stage8_tests.rs` | 54 | `listed` | 256 |
| `tests/linux_xattr_stage8_tests.rs` | 157 | `out` | 16 |
| `tests/linux_xattr_stage8_tests.rs` | 198 | `long` | 256 |
| `tests/metadata_runtime_tests.rs` | 11 | `bytes` | 144 |
| `tests/metadata_runtime_tests.rs` | 60 | `bytes` | 160 |
| `tests/metadata_runtime_tests.rs` | 75 | `other` | 144 |
| `tests/p6_oracle_coverage_tests.rs` | 227 | `specials` | 16 |
| `tests/p6_prepared_reuse_tests.rs` | 13 | `a` | 64 |
| `tests/p7_integration_tests.rs` | 1791 | `values` | 64 |
| `tests/process_runtime_tests.rs` | 119 | `bytes` | 8192 |
| `tests/process_runtime_tests.rs` | 133 | `bytes` | 65537 |
| `tests/process_runtime_tests.rs` | 139 | `maximum` | 65536 |
| `tests/project_diagnostic_runtime_tests.rs` | 44 | `paths` | 4096 |
| `tests/project_diagnostic_runtime_tests.rs` | 45 | `sources` | 4096 |
| `tests/project_diagnostic_runtime_tests.rs` | 46 | `nodes` | 128 |
| `tests/project_diagnostic_runtime_tests.rs` | 48 | `stack` | 32 |
| `tests/project_diagnostic_runtime_tests.rs` | 49 | `order` | 16 |
| `tests/project_diagnostic_runtime_tests.rs` | 52 | `scratch` | 4096 |
| `tests/project_driver_runtime_tests.rs` | 32 | `data` | 1024 |
| `tests/project_driver_runtime_tests.rs` | 113 | `record` | 144 |
| `tests/project_driver_runtime_tests.rs` | 123 | `raw` | 4096 |
| `tests/project_driver_runtime_tests.rs` | 140 | `raw` | 512 |
| `tests/project_driver_runtime_tests.rs` | 157 | `sraw` | 256 |
| `tests/project_driver_runtime_tests.rs` | 159 | `table` | 16 |
| `tests/project_driver_runtime_tests.rs` | 423 | `CODES` | 21 |
| `tests/project_loader_runtime_tests.rs` | 110 | `paths` | 4096 |
| `tests/project_loader_runtime_tests.rs` | 111 | `sources` | 4096 |
| `tests/project_loader_runtime_tests.rs` | 112 | `nodes` | 64 |
| `tests/project_loader_runtime_tests.rs` | 114 | `stack` | 16 |
| `tests/project_loader_runtime_tests.rs` | 118 | `scratch` | 1024 |
| `tests/project_source_map_tests.rs` | 24 | `paths` | 4096 |
| `tests/project_source_map_tests.rs` | 25 | `sources` | 4096 |
| `tests/project_source_map_tests.rs` | 26 | `nodes` | 128 |
| `tests/project_source_map_tests.rs` | 28 | `stack` | 32 |
| `tests/project_source_map_tests.rs` | 29 | `order` | 16 |
| `tests/project_source_map_tests.rs` | 32 | `scratch` | 4096 |
| `tests/project_source_map_tests.rs` | 84 | `nodes` | 16 |
| `tests/r2_arith_u64_tests.rs` | 23 | `GRID` | 16 |
| `tests/r2_p8_real_driver_tests.rs` | 352 | `state` | 17 |
| `tests/random_io_runtime_tests.rs` | 13 | `bytes` | 144 |
| `tests/random_io_runtime_tests.rs` | 161 | `bytes` | 160 |
| `tests/random_io_runtime_tests.rs` | 174 | `other` | 144 |
| `tests/region_ticket_provenance_tests.rs` | 42 | `backing` | 30 |
| `tests/region_ticket_provenance_tests.rs` | 55 | `backing` | 330 |
| `tests/slice_call_alias_tests.rs` | 72 | `clock` | 16 |
| `tests/source_io_runtime_tests.rs` | 49 | `bytes` | 256 |
| `tests/std_os_linux_tests.rs` | 285 | `out` | 144 |
| `tests/std_os_linux_tests.rs` | 289 | `dirbuf` | 512 |
| `tests/std_os_linux_tests.rs` | 433 | `stat` | 144 |
| `tests/std_os_linux_tests.rs` | 846 | `received` | 16 |
| `tests/windows_directory_tests.rs` | 17 | `data` | 1026 |
| `tests/windows_directory_tests.rs` | 44 | `data` | 1024 |
| `tests/windows_directory_tests.rs` | 140 | `bytes` | 72 |
| `tests/windows_file_tests.rs` | 35 | `fds` | 253 |
| `tests/windows_file_tests.rs` | 44 | `data` | 1024 |
| `tests/windows_file_tests.rs` | 50 | `out` | 1024 |
| `tests/windows_file_tests.rs` | 75 | `data` | 65537 |
| `tests/windows_metadata_tests.rs` | 18 | `data` | 66 |
| `tests/windows_metadata_tests.rs` | 40 | `raw` | 64 |
| `tests/windows_metadata_tests.rs` | 50 | `data` | 64 |
| `tests/windows_metadata_tests.rs` | 88 | `bytes` | 144 |
| `tests/windows_path_tests.rs` | 18 | `data` | 74 |
| `tests/windows_path_tests.rs` | 44 | `raw` | 74 |
| `tests/windows_path_tests.rs` | 117 | `bytes` | 72 |
| `tests/windows_path_tests.rs` | 118 | `bytes` | 144 |
| `tests/windows_process_tests.rs` | 25 | `argv` | 64 |
| `tests/windows_process_tests.rs` | 43 | `argv` | 65537 |
| `tests/windows_process_tests.rs` | 45 | `argv` | 8192 |
| `tests/windows_process_tests.rs` | 50 | `argv` | 70000 |
| `tests/zz_stage14_debug.rs` | 128 | `rec` | 144 |

## Budget diagnostics (measured ceilings)

| file | line | diagnostic | guard values |
| --- | --- | --- | --- |
| `src/input_budgets.rs` | 153 | compile-time resource budget exceeded | - |
| `src/sir_byte_masks.rs` | 21 | initialized-byte fact budget exceeded | - |
| `src/sir_effects.rs` | 58 | summary edge-work budget exceeded | - |
| `src/sir_effects.rs` | 75 | summary traversal budget exceeded | - |
| `src/sir_effects.rs` | 96 | summary traversal budget exceeded | - |
| `src/sir_effects.rs` | 297 | purity analysis work/depth limit exceeded | 256 |
| `src/sir_effects.rs` | 447 | effect summary work limit exceeded | - |
| `src/sir_layout.rs` | 108 | type metadata work limit exceeded | - |
| `src/sir_layout.rs` | 136 | type metadata nesting limit exceeded | - |
| `src/sir_layout.rs` | 183 | named type nesting limit exceeded | - |
| `src/sir_layout.rs` | 198 | type metadata pending-work limit exceeded | - |
| `src/sir_lifetime.rs` | 1214 | dynamic interprocedural heap-state budget exceeded | - |
| `src/sir_lifetime.rs` | 1382 | owner-fact budget exceeded | 128 |
| `src/sir_lifetime.rs` | 1388 | memory-place budget exceeded | 128 |
| `src/sir_lifetime.rs` | 1421 | aggregate field fact budget exceeded | 262 |
| `src/sir_lifetime.rs` | 1428 | borrow-state memory budget exceeded | 64, 67108864 |
| `src/sir_lifetime.rs` | 1432 | combined borrow/byte-state memory budget exceeded | 64, 67108864 |
| `src/sir_memory_contracts.rs` | 96 | graph construction budget exceeded | - |
| `src/sir_memory_contracts.rs` | 229 | replay work budget exceeded | - |
| `src/sir_memory_contracts.rs` | 234 | aggregate field snapshot budget exceeded | 4096 |
| `src/sir_memory_contracts.rs` | 237 | aggregate snapshot memory budget exceeded | 32, 4096, 33554432 |
| `src/sir_memory_contracts.rs` | 407 | recursive payload relation budget exceeded | 32, 256, 33554432 |
| `src/sir_memory_contracts.rs` | 429 | replay state memory budget exceeded | 32, 33554432 |
| `src/sir_memory_contracts.rs` | 513 | aggregate field snapshot budget exceeded | 4096 |
| `src/sir_memory_contracts.rs` | 585 | nominal local storage field budget exceeded | 4096 |
| `src/sir_memory_contracts.rs` | 592 | nominal stack identity budget exceeded | 4096 |
| `src/sir_memory_contracts.rs` | 594 | nominal stack identity memory budget exceeded | 32, 4096, 33554432 |
| `src/sir_memory_contracts.rs` | 599 | nominal local payload-state budget exceeded | 32, 33554432 |
| `src/sir_memory_contracts.rs` | 611 | resize allocation object budget exceeded | - |
| `src/sir_memory_contracts.rs` | 629 | fresh allocation object budget exceeded | - |
| `src/sir_memory_contracts.rs` | 636 | allocation payload-state budget exceeded | 32, 33554432 |
| `src/sir_param_contracts.rs` | 12 | parameter-contract work budget exceeded | - |
| `src/sir_ranges.rs` | 41 | range graph work budget exceeded | - |
| `src/sir_ranges.rs` | 61 | range widening mask budget exceeded | - |
| `src/sir_ranges.rs` | 130 | range work budget exceeded | - |
| `src/sir_ranges.rs` | 134 | range scratch memory budget exceeded | 16, 16777216 |
| `src/sir_ranges.rs` | 340 | range state memory budget exceeded | 64, 67108864 |
| `src/sir_regions.rs` | 143 | SIMD origin-transfer budget exceeded | 262 |
| `src/sir_regions.rs` | 170 | origin solver work limit exceeded | - |
| `src/sir_regions.rs` | 219 | origin storage-fact budget exceeded | 262 |
| `src/sir_regions.rs` | 260 | origin parameter budget exceeded | 63 |
| `src/sir_scope_confinement.rs` | 46 | scoped optimizer scan work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 119 | scoped worker work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 134 | scoped worker work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 143 | scoped worker work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 146 | scoped worker work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 149 | scoped worker depth limit exceeded | - |
| `src/sir_scope_confinement.rs` | 174 | scoped worker depth limit exceeded | - |
| `src/sir_scope_confinement.rs` | 244 | scoped operand work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 248 | scoped operand work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 302 | scoped status slice work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 381 | scoped worker symbol work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 388 | scoped run work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 408 | scoped metadata work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 409 | scoped metadata depth limit exceeded | - |
| `src/sir_scope_confinement.rs` | 505 | scoped-futex preflight work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 506 | scoped-futex preflight work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 512 | scoped call directory work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 513 | scoped call directory work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 518 | scoped metadata work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 531 | scoped-futex preflight work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 536 | scoped worker name work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 560 | scoped-futex preflight work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 575 | scoped call name work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 580 | scoped call graph work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 648 | scoped-futex preflight work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 653 | scoped-futex preflight work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 670 | scoped call graph work limit exceeded | - |
| `src/sir_scope_confinement.rs` | 673 | scoped call graph work limit exceeded | - |
| `src/sir_verify.rs` | 217 | verification function-count limit exceeded | - |
| `src/sir_verify.rs` | 243 | verification local-count limit exceeded | - |
| `src/sir_verify.rs` | 259 | verification work limit exceeded | - |
| `src/sir_verify.rs` | 264 | verification pending-work limit exceeded | - |
| `src/sir_verify.rs` | 272 | verification depth/work limit exceeded | - |
| `src/sir_verify.rs` | 283 | verification depth/work limit exceeded | - |
| `src/sir_verify.rs` | 292 | verification child-count limit exceeded | - |
| `src/sir_verify.rs` | 453 | verification depth/work limit exceeded | - |
| `src/sir_verify.rs` | 474 | verification branch-count limit exceeded | - |
| `src/sir_verify.rs` | 479 | verification body-count limit exceeded | - |
| `src/sir_verify.rs` | 486 | verification body-count limit exceeded | - |
| `src/sir_verify.rs` | 495 | verification switch-count limit exceeded | - |
| `src/sir_verify.rs` | 514 | verification CFG-count limit exceeded | - |
| `src/sir_verify.rs` | 517 | verification CFG body-count limit exceeded | - |
| `src/sir_verify.rs` | 520 | verification CFG body-count limit exceeded | - |
| `src/sir_verify.rs` | 528 | verification CFG work/depth limit exceeded | - |
| `tests/r2_regions_param_width_tests.rs` | 10 | origin parameter budget exceeded | 64 |
| `tests/r2_regions_param_width_tests.rs` | 51 | origin parameter budget exceeded | - |
| `tests/r2_scale_gates_tests.rs` | 146 | memory-place budget exceeded | - |
| `tests/r2_scale_gates_tests.rs` | 148 | memory-place budget exceeded | - |
