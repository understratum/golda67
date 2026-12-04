from pathlib import Path
import hashlib,json
import argparse,sys
parser=argparse.ArgumentParser(description='Temporary B0 inventory generator; retire to Golda at R10/R11')
parser.add_argument('--check',action='store_true')
args=parser.parse_args()
root=Path(__file__).resolve().parents[2]
import os
os.chdir(root)
# Every original module is explicitly assigned; unknown modules fail the plan check.
groups=[
('R1','driver',{'cpu':'cpu','lib':'pipeline','main':'main'}),
('R2','core',{'checked_arena':'checked_arena'}),
('R3','ir',{'ast':'program','lir_x86_64':'lir_x86_64','verified':'verified_revision'}),
('R4','syntax',{'span':'span','diag':'diagnostics','lexer':'lexer','ll1':'grammar'}),
('R5','semantic',{'adt_generics':'adt_generics','traits':'traits','dependent':'dependent_kernel'}),
('R5','comptime',{'comptime_binary':'binary_codec','comptime_mega':'intrinsics','frontend_dependent':'dependent_declarations','frontend_v10':'user_comptime','frontend_v10_intrinsics':'intrinsic_lowering'}),
('R5','stdlib',{'std_catalog':'catalog','stdlib':'intrinsic_semantics','intrinsic_contracts':'intrinsic_contracts'}),
('R6','verify', {n:n.removeprefix('sir_') for n in ['sir_byte_masks','sir_descriptors','sir_effects','sir_init','sir_layout','sir_lifetime','sir_loan_memory','sir_memory_contracts','sir_param_contracts','sir_physical_abi','sir_ranges','sir_regions','sir_simd','sir_types','sir_verify','hw_safety']}),
('R7','backend/x86_64',{'codegen_x86_64':'emit','soft_fma_x86':'soft_fma_image'}),
('R7','format',{'elf64':'elf64','pe64':'pe64'}),
('R7','runtime',{'fp_policy':'fp_policy'}),
('R8','opt',{n:n for n in ['cost_model','egraph','futamura','loop_nest','multiversion','pgo_branch','regalloc','scev','sroa_escape','ssa_opt','stoke','supercompile','superopt','tiers','vectorizer','whole_prog']}),
('R9','backend',{'codegen_aarch64':'aarch64/emit','codegen_riscv64':'riscv64/emit'}),
('R10','oracles',{'reference_eval':'scalar_tree','oracle_vm':'scalar_vm','oracle_capsule':'capsule','memory_oracle':'concrete_memory','trust':'translation_and_properties'}),
]
explicit={}
for phase,folder,names in groups:
 for stem,dest in names.items():
  assert stem not in explicit
  base='' if folder in ['stdlib','runtime','oracles'] else 'compiler/'
  explicit[stem]=(phase,[f'{base}{folder}/{dest}.gld'])
explicit['windows_directory_x86']=('R1–R7',['runtime/host/windows_directory.gld','compiler/backend/x86_64/windows_directory.gld'])
explicit['windows_path_x86']=('R1–R7',['runtime/host/windows_path.gld','compiler/backend/x86_64/windows_path.gld'])
explicit['windows_metadata_x86']=('R1–R7',['runtime/host/windows_metadata.gld','compiler/backend/x86_64/windows_metadata.gld'])
explicit['windows_context_x86']=('R1–R7',['runtime/host/windows_context.gld','compiler/backend/x86_64/windows_context.gld'])
explicit['windows_file_x86']=('R1–R7',['runtime/host/windows_file.gld','compiler/backend/x86_64/windows_file.gld'])
explicit['windows_memory_x86']=('R1–R7',['runtime/host/windows_native.gld','compiler/backend/x86_64/windows_memory.gld'])
explicit['host_runtime_x86']=('R1–R7',['runtime/host/linux_native.gld','compiler/backend/x86_64/host_primitives.gld'])
explicit['main']=('R1',['compiler/main.gld','compiler/driver/cli.gld'])
explicit['lib']=('R1',['compiler/driver/pipeline.gld','compiler/driver/api_protocol.gld'])
explicit['frontend']=('R4–R6',['compiler/syntax/declarations.gld','compiler/syntax/expressions.gld','compiler/syntax/statements.gld','compiler/semantic/scopes.gld','compiler/semantic/check.gld','compiler/semantic/lowering.gld'])
explicit['std_catalog']=('R5',['stdlib/catalog.gld','stdlib/modules/*.gld','schemas/stdlib_catalog.gld'])
explicit['intrinsic_contracts']=('R5–R6',['schemas/intrinsics.gld','compiler/verify/intrinsics.gld','compiler/comptime/intrinsic_catalog.gld'])
explicit['ast']=('R3',['compiler/ir/types.gld','compiler/ir/nodes.gld','compiler/ir/statements.gld','compiler/ir/program.gld','schemas/ir_nodes.gld'])
explicit['soft_fma_x86']=('R7',['runtime/soft_fma.gld','compiler/backend/x86_64/soft_fma_image.gld','selfhost/tools/generate_runtime.gld'])
srcs=sorted(Path('src').glob('*.rs'))
assert set(explicit)=={p.stem for p in srcs},(set(explicit)-{p.stem for p in srcs},{p.stem for p in srcs}-set(explicit))
items=[]
def add(p,phase,targets,kind,acceptance,disposition='replace_with_golda'):
 p=Path(p);data=p.read_bytes()
 items.append(dict(source=p.as_posix(),kind=kind,phase=phase,targets=targets,status='PLANNED',disposition=disposition,source_sha256=hashlib.sha256(data).hexdigest(),source_lines=len(data.splitlines()),acceptance=acceptance))
for p in srcs:
 phase,targets=explicit[p.stem]
 acceptance={
 'R1–R7':'Port native argv/environment/metadata/random-access byte-I/O, checked monotonic/boottime clocks, exclusive create/no-replace publication, process exec/wait/chmod, directory/path operations and transactional fallible OwnedBuf allocation/resize and mmap/munmap encodings and status/target/ABI contracts; retain negative and independent OS-boundary tests; no permanent Rust runtime helper',
 'R1':'CLI/host/API parity; executable capability tests; host errors and deterministic pipeline',
 'R2':'Independent collection/overflow/generation properties; invalidation and large-input tests',
 'R3':'IR codec and malformed-IR tests; exhaustive visitors; owner/revision/target seal corruption tests',
 'R4':'Valid/invalid syntax and diagnostics corpus; token/span comparison; LL(1) gate',
 'R4–R6':'All frontend syntax/semantic/lowering paths; evaluation-order and compile-fail corpus; macro source maps',
 'R5':'Language/comptime/catalog parity; positive and negative Golda native tests; deterministic generation',
 'R5–R6':'Every intrinsic signature/effect classified; malformed arity/type/effect tests; independent oracle expectations',
 'R6':'Independent rule invariants + positive/negative/CFG/recursive tests; mandatory phase and dependency gates',
 'R7':'Native Linux/Windows host/ABI tests; independent layout/image/FP checks; full G1/G2 build',
 'R8':'Per-pass pre/post verifier; independent semantics; old optimization-family tests; fuzz and cost reports',
 'R9':'Target capability parity; independent encoding/ABI checks; native/emulated execution where claimed',
 'R10':'Different reference algorithm/representation from compiler; no error/error agreement; adversarial corpus',
 }[phase]
 add(p,phase,targets,'compiler_source',acceptance)
for p in sorted(Path('tests').glob('*.rs')):
 name=p.stem
 if name in ['host_runtime_tests','host_bulk_tests','allocator_runtime_tests','process_runtime_tests','directory_runtime_tests','environment_runtime_tests','metadata_runtime_tests','random_io_runtime_tests','declaration_runtime_tests','source_io_runtime_tests','project_loader_runtime_tests','project_heap_runtime_tests','clock_runtime_tests','publication_runtime_tests','recoverable_allocator_tests','project_source_map_tests','project_diagnostic_runtime_tests','artifact_runtime_tests','project_driver_runtime_tests','windows_memory_tests','windows_file_tests','windows_context_tests','windows_metadata_tests','windows_path_tests','windows_directory_tests']:phase='R1–R10'
 elif name in ['compiler_tests','dependent_type_tests']:phase='R4–R10'
 elif name in ['oracle_vm_tests','memory_oracle_tests','fp_oracle_tests']:phase='R2–R10'
 else:phase='R3–R10'
 add(p,phase,[f'selfhost/tests/{name}.gld','selfhost/tools/test_driver.gld'],'test_suite','Port every test/case generator/helper; preserve expected failures, native tier matrix, independent expectations and compile-fail fixtures')
for p in sorted(Path('examples').glob('*.rs')):
 add(p,'R10',[f'selfhost/benchmarks/{p.stem}.gld'],'benchmark','Equivalent workloads/counters/output; Golda timing/reporting; no Rust runner')
extras={
 'runtime/host/windows_directory_x86.s':('R1–R7',['compiler/backend/x86_64/windows_directory.gld'],'Temporary B0 handle-based directory iteration encoding, separate state fd namespace, bounded FILE_FULL_DIR_INFO parsing, pending/EOF/error state, strict Unicode, GWD1 and close cleanup; retire template/generator/generated Rust'),
 'tests/support/windows_directory_emulate.py':('R1–R10',['selfhost/tests/windows_directory_abi.gld'],'Independent CPU/WinAPI directory packer, multi-chunk Unicode and fault oracle; resource/ABI checks, no native acceptance; retire Python'),
 'runtime/host/windows_path_x86.s':('R1–R7',['compiler/backend/x86_64/windows_path.gld'],'Temporary B0 counted UTF-8 no-follow path GWP1 metadata, mkdir/remove/no-replace rename WinAPI template; preserve tag policy, cleanup, errors and ABI; retire assembler/generator/generated Rust'),
 'tests/support/windows_path_emulate.py':('R1–R10',['selfhost/tests/windows_path_abi.gld'],'Independent CPU/WinAPI path/reparse/publication model and fail schedules; no native acceptance; retire Python'),
 'runtime/host/windows_metadata_x86.s':('R1–R7',['compiler/backend/x86_64/windows_metadata.gld'],'Temporary B0 descriptor metadata and random-access encoding template; preserve private disk-fd policy, versioned Windows record, 64-bit identity/offsets, cursor-preserving EOF and Win64 errors/ABI; retire assembler/generator/generated Rust, no production dependencies'),
 'tests/support/windows_metadata_emulate.py':('R1–R10',['selfhost/tests/windows_metadata_abi.gld'],'Independent CPU/Win64-shim file/identity/cursor model, nonzero EOF extension, binary record oracle, partial-output failures and 64-bit values; never substitute for actual Windows; retire Python'),
 'runtime/host/windows_context_x86.s':('R1–R7',['compiler/backend/x86_64/windows_context.gld'],'Temporary B0 UTF-16 context snapshot template: preserve command parsing, strict conversion, bounded immutable lifetime, cached failures and Win64 ABI; no assembler in Cargo/runtime; retire template/generator/generated Rust'),
 'tests/support/windows_context_emulate.py':('R1–R10',['selfhost/tests/windows_context_abi.gld'],'Independent CPU/API-shim, CPython quoting encoder vectors, malformed UTF-16/size/fault/resource tests; never substitute for actual Windows; retire Python at cutover'),
 'runtime/host/windows_file_x86.s':('R1–R7',['compiler/backend/x86_64/windows_file.gld'],'Temporary B0 encoding template only; retire together with generator/generated Rust; no assembler in Cargo or emitted executables; retain UTF-8/UTF-16, ABI, relocation and resource-failure contracts'),
 'tests/support/windows_pe.rs':('R1–R10',['selfhost/tests/windows_pe.gld'],'Independent PE parsing/relocation checks and test-only instruction fault instrumentation; no production use'),
 'tests/support/windows_file_emulate.py':('R1–R10',['selfhost/tests/windows_file_abi.gld'],'Independent CPU/Win64-shim Unicode/ABI/fault/resource tests, NOT native Windows evidence; retire Python without weakening native gate'),
 'tests/support/windows_memory_emulate.py':('R1–R10',['selfhost/tests/windows_memory_abi.gld','selfhost/tools/test_driver.gld'],'Temporary independent x86 CPU/Win64 API-shim instrumentation only; never count emulation as native Windows acceptance; preserve PE parsing, volatile-register poisoning, faults and resource accounting'),
 '.github/workflows/windows-memory.yml':('R10',['selfhost/tools/windows_native_gate.gld'],'Preserve actual Windows x86-64 execution, complete/fresh receipt validation and negative gates; replace temporary Python/Cargo orchestration at cutover'),
 'tests/support/linux_syscall_fault.py':('R1–R10',['selfhost/tests/allocator_faults.gld','selfhost/tools/test_driver.gld'],'Replace temporary ptrace errno injection with Golda OS-boundary instrumentation; preserve mmap/munmap fault schedule, RLIMIT_AS, syscall counts and resource checks; no runtime dependency'),
 'runtime/soft_fma.c':('R7',['runtime/soft_fma.gld'],'Independent IEEE edge/random comparisons; integer-only bootstrap-safe implementation'),
 'runtime/check_soft_fma.c':('R7–R10',['selfhost/tests/soft_fma_reference.gld'],'Independent rounding/reference algorithm; retain special-value corpus; optional external IEEE audit'),
 'runtime/generate_soft_fma.py':('R7',['selfhost/tools/generate_runtime.gld'],'Deterministic runtime generation without GCC/objcopy/Python; relocation-free checks'),
 'benchmarks/c_baseline.c':('R10',['selfhost/benchmarks/baseline_kernels.gld'],'Preserve workload definitions in Golda; C compiler comparisons optional external executable inputs, not a bundled C dependency'),
 'benchmarks/safety_pipeline_report.py':('R10',['selfhost/tools/safety_pipeline_report.gld'],'Same measured metrics, deterministic report format and failure classification'),
 'benchmarks/test_verifier_ab.py':('R10',['selfhost/tests/verifier_ab_tests.gld'],'Port harness tests incl. invalid input/timeout/nonzero exit/missing metrics'),
 'benchmarks/verifier_ab.py':('R10',['selfhost/tools/verifier_ab.gld'],'Paired baseline/candidate measurements; no weakening mandatory release checks'),
 'benchmarks/run_benchmarks.sh':('R10',['selfhost/tools/bench_driver.gld'],'Golda process/timing/corpus runner; no shell implementation of pipeline'),
 'benchmarks/run_v07_futamura_vs_c_cpp_rust.sh':('R10',['selfhost/tools/futamura_bench.gld'],'Port workloads and orchestration; remove embedded host-language source; optional comparisons accept external binaries'),
 'benchmarks/run_v07_windows.ps1':('R10',['selfhost/tools/futamura_bench.gld','runtime/host/windows.gld'],'Same benchmark protocol on Windows without PowerShell logic'),
 'Cargo.toml':('R11',['selfhost/project.json','selfhost/tools/build.gld'],'All build/profile/entrypoint intent represented; delete Cargo requirement'),
 'Cargo.lock':('R11',['selfhost/project.json','bootstrap/seed_manifest.json'],'Dependency/seed provenance recorded; delete Cargo lock after no-Rust bootstrap'),
 '.cargo/config.toml':('R11',['selfhost/tools/test_driver.gld','selfhost/project.json'],'Port stack/resource policy explicitly; test compiler recursion bounds; delete Cargo config'),
}
for p in sorted(Path('benchmarks').glob('asm_*.s')):
 extras[p.as_posix()]=('R10',[f'selfhost/benchmarks/{p.stem}.gld'],'Golda workload + independent expected result; historical assembly comparison optional external artifact, no bundled assembler dependency')
for p,(phase,targets,acceptance) in extras.items():
 add(p,phase,targets,'support_or_build',acceptance)
for p in sorted(Path('selfhost').rglob('*.py')):
 if '__pycache__' not in p.parts:
  add(p,'R10–R11',['selfhost/tools/'+p.stem+'.gld'],'support_or_build','Temporary B0 orchestration only; port runner/inventory/receipt validation to Golda, preserve negative harness tests and remove Python from final build/test/release')
# No hidden host-language executable source is outside the ledger (ignored build/scratch dirs excluded).
extensions={'.rs','.py','.sh','.ps1','.c','.s'}
actual={p.as_posix() for d in ['src','tests','runtime','benchmarks','examples','selfhost'] for p in Path(d).rglob('*') if p.is_file() and p.suffix in extensions and '__pycache__' not in p.parts and 'bin' not in p.parts}
assert actual <= {i['source'] for i in items},actual-{i['source'] for i in items}
manifest=dict(version=1,date='2026-11-28',status='R1_IN_PROGRESS',goal='Golda-only implementation/build/test/release; no permanent Rust or host-language oracle',counts=dict(compiler_rust_files=len(srcs),compiler_rust_lines=sum(len(p.read_bytes().splitlines()) for p in srcs),rust_test_files=len(list(Path('tests').glob('*.rs'))),rust_test_lines=sum(len(p.read_bytes().splitlines()) for p in Path('tests').glob('*.rs')),manifest_rows=len(items)),rules=['New/changed source requires manifest refresh; hashes describe planning baseline, not a correctness receipt.','PLANNED -> CONTRACT -> IMPLEMENTED -> DIFFERENTIAL -> INTEGRATED -> SELFHOSTED -> RETIRED_LEGACY','Tests migrate with their modules; phase ranges denote continuous work, not delayed testing.','Final cutover requires no Rust/Python/C/shell/PowerShell implementation in the default build/test/release path.'],items=items)
manifest['golda_r1_assets']=[dict(source=p,sha256=hashlib.sha256(Path(p).read_bytes()).hexdigest(),status='IMPLEMENTED_INCREMENT',disposition='retain_golda',acceptance='Native all-tier increment tests; not full R1 completion') for p in ['runtime/host/linux_io.gld','runtime/host/copy_probe.gld','runtime/host/linux_bulk_io.gld','runtime/host/bulk_copy_probe.gld','runtime/host/owned_buffer.gld','runtime/host/try_owned_buffer.gld','runtime/host/linux_process.gld','runtime/host/process_probe.gld','runtime/host/linux_directory.gld','runtime/host/directory_probe.gld','runtime/host/linux_environment.gld','runtime/host/environment_probe.gld','runtime/host/linux_metadata.gld','runtime/host/metadata_probe.gld','runtime/host/linux_publication.gld','runtime/host/linux_artifact.gld','runtime/host/linux_elf64_artifact.gld','runtime/host/binary_wire.gld','selfhost/driver/artifact_copy.gld','selfhost/driver/project_driver_snapshot.gld','selfhost/driver/project_driver_run.gld','selfhost/driver/project_driver.gld','selfhost/driver/project_map_artifact.gld','runtime/host/clock_decode.gld','runtime/host/linux_clock.gld','runtime/host/linux_random_io.gld','runtime/host/random_file_probe.gld','runtime/host/linux_source_io.gld','runtime/host/source_read_probe.gld','runtime/host/utf8.gld','selfhost/driver/project_scan.gld','selfhost/driver/project_source_map.gld','selfhost/driver/project_source_diagnostic.gld','selfhost/driver/project_bundle_diagnostic.gld','selfhost/driver/project_loader.gld','selfhost/driver/project_bundle.gld','selfhost/driver/project_diagnostic.gld','selfhost/driver/project_heap.gld','selfhost/driver/project_bundle_heap.gld','selfhost/driver/project_bundle_timed.gld','selfhost/driver/project_publication.gld','selfhost/driver/project_bundle_new.gld','selfhost/r1/declarations/interface.gld','selfhost/r1/declarations/even.gld','selfhost/r1/declarations/odd.gld','selfhost/r1/declarations/probe.gld','selfhost/r1/host_probe.gld']]
manifest['golda_r1_assets'].append(dict(source='selfhost/r1/windows/memory_probe.gld',sha256=hashlib.sha256(Path('selfhost/r1/windows/memory_probe.gld').read_bytes()).hexdigest(),status='IMPLEMENTED_NATIVE_WINDOWS_PENDING',disposition='retain_golda',acceptance='O0–O3 normal/diagnostic PE CPU+Win64-shim execution; actual Windows native gate remains required, not full stage 5 parity'))
for asset in ['runtime/host/windows_file.gld','selfhost/r1/windows/file_probe.gld','runtime/host/windows_context.gld','selfhost/r1/windows/context_probe.gld','runtime/host/windows_metadata.gld','selfhost/r1/windows/metadata_probe.gld','runtime/host/windows_path.gld','selfhost/r1/windows/path_probe.gld','runtime/host/windows_directory.gld','selfhost/r1/windows/directory_probe.gld']:
 manifest['golda_r1_assets'].append(dict(source=asset,sha256=hashlib.sha256(Path(asset).read_bytes()).hexdigest(),status='IMPLEMENTED_NATIVE_WINDOWS_PENDING',disposition='retain_golda',acceptance=('Strict immutable UTF-16/UTF-8 context snapshot and defined argv/exact-env contracts' if 'context' in asset else 'GWM1 descriptor identity/size/timestamps, checked 64-bit seek/cursor-preserving EOF' if 'metadata' in asset else 'GWP1 final-component no-follow metadata, opaque reparse classification and trusted-parent no-replace publication' if 'path' in asset else 'GWD1 handle-based iteration, strict UTF-16/UTF-8, retained pending records, EOF/error cache and explicit close' if 'directory' in asset else 'Checked UTF-8/UTF-16 Windows file API')+'; O0–O3 normal/diagnostic CPU/shim tests; actual Windows remains required; no full driver/self-hosting claim'))
manifest_text=json.dumps(manifest,ensure_ascii=False,indent=2)+'\n'
lines=['# Полная пофайловая ведомость rewrite','', 'Дата: 2026-11-28. Все записи имеют статус **PLANNED**, не «реализовано».', '', 'Основной план: [GOLDA_FULL_REWRITE_PLAN.md](GOLDA_FULL_REWRITE_PLAN.md).', 'Hashes, physical line counts и machine-readable acceptance criteria:', '[GOLDA_REWRITE_MANIFEST.json](GOLDA_REWRITE_MANIFEST.json).', '', 'Пути с `*` — семейство целевых Golda modules, а не разрешение пропустить исходный файл.', 'Phase range означает перенос частей/тестов по мере готовности; tests не ждут R10.', 'Runtime и oracles проверяются независимо от compiler transfer/encoding algorithms.', '']
for title,kind in [(f'Compiler: все {len(srcs)} Rust modules','compiler_source'),(f'Tests: все {len(list(Path("tests").glob("*.rs")))} Rust suites','test_suite'),('Rust benchmark examples','benchmark'),('Runtime, tooling и build retirement','support_or_build')]:
 lines += ['## '+title,'','| Исходник | Этап | Golda destination / replacement |','|---|---|---|']
 for item in items:
  if item['kind']==kind:lines.append('| `'+item['source']+'` | '+item['phase']+' | '+'; '.join('`'+t+'`' for t in item['targets'])+' |')
 lines+=['']
lines += ['## Дополнительные обязательства','', '- Существующие `.gld` examples и benchmark kernels сохраняются, а не переписываются ради счётчика файлов.', '- Новые host/runtime/language primitives, временно добавленные в Rust B0, сразу получают отдельные ledger rows и Golda destinations.', '- Rust test helpers, inline fixtures, cfg-specific branches и embedded Rust/C source внутри scripts входят в перенос поведения, даже если не имеют отдельного файла.', '- Generated Rust FMA bytes не становятся opaque вечным blob: переносятся algorithm, generator, relocation checks и provenance.', '- Cargo files удаляются только после R11; JSON/spec/LICENSE остаются декларативными данными.', '- Python/sh/PowerShell/C/asm обязательная логика заменяется Golda; optional внешние comparisons не включают bundled host-language implementation.', '- На последнем gate сканируются также новые файлы, встроенные source strings, subprocess invocations и скрытые binary helpers.', '', f'Всего начальных записей: **{len(items)}**. Это coverage ledger, не процент готовности.','']
import re
lib=Path('src/lib.rs').read_text()
ast=Path('src/ast.rs').read_text()
api_signatures=re.findall(r'^pub fn .*?(?= \{)',lib,re.M|re.S)
# These declarations are source-shape snapshots, NOT an implemented IR wire codec.
ir_shapes={m.group(2):m.group(0) for m in re.finditer(r'^pub (struct|enum) (\w+)[^{]*\{.*?^\}',ast,re.M|re.S)}
code_sites={}
test_cases={}
doctest_sites=[]
for p in [*sorted(Path('src').glob('*.rs')),*sorted(Path('tests').glob('*.rs'))]:
 text=p.read_text()
 for m in re.finditer(r'^\s*///\s*```(\w*)',text,re.M):
  if m.group(1) in ['compile_fail','rust','should_panic','no_run']:doctest_sites.append(dict(path=p.as_posix(),line=text[:m.start()].count('\n')+1,mode=m.group(1)))
 for number,line in enumerate(text.splitlines(),1):
  for code in sorted(set(re.findall(r'\bE[0-9]{4}\b',line))):
   code_sites.setdefault(code,[]).append(dict(path=p.as_posix(),line=number))
 names=re.findall(r'#\[test\]\s*(?:#\[[^\]]*\]\s*)*(?:pub )?fn\s+(\w+)',text)
 if names:test_cases[p.as_posix()]=names
catalog=Path('src/std_catalog.rs').read_text()
embedded=[dict(index=n,sha256=hashlib.sha256(m.group(2).encode()).hexdigest(),lines=len(m.group(2).splitlines()))
 for n,m in enumerate(re.finditer(r'golda_source:\s*r(#{0,3})"(.*?)"\1',catalog,re.S))]
interfaces=dict(version=1,scope='Current R1 B0 source/API/IR-shape snapshot; historical R0 snapshot is immutable; no wire codec implemented by this JSON',
 cli=dict(commands=['run','build','check','inspect','mca','disasm','futamura','test','std','cpu','version','verify-ll1','prove','fuzz'],
 defaults=dict(cli_tier='O3',library_compile_source_tier='O2',cpu='x86-64 portable baseline',fuzz_count=64,target='WindowsX86_64 on Windows host, LinuxX86_64 otherwise'),
 aliases={'version':['--version','-V'],'verify-ll1':['--verify-ll1'],'cpu':['--cpu-info']},
 options=['-O0','-O1','-O2','-O3','-native','--native','-g','--symbols','--fn','--fn=','--filter','--filter=','--cpu','--cpu=','--pgo','--pgo=','-o','--output','--target','--target=']),
 library_entry_points=api_signatures,public_modules=re.findall(r'^pub mod (\w+);',lib,re.M),ir_declarations=ir_shapes,
 diagnostic_code_sites=code_sites,test_cases=test_cases,doctest_sites=doctest_sites,embedded_catalog_golda=embedded,
 embedded_catalog_note='Hash each raw golda_source body; module exports alone do not establish host capability.',
 generated_helpers=[dict(source='src/soft_fma_x86.rs',generator='runtime/generate_soft_fma.py',algorithm='runtime/soft_fma.c',reference='runtime/check_soft_fma.c')])
outputs={'docs/GOLDA_REWRITE_MANIFEST.json':manifest_text,'docs/GOLDA_REWRITE_INVENTORY.md':'\n'.join(lines),
 'selfhost/r1/interfaces.json':json.dumps(interfaces,ensure_ascii=False,indent=2)+'\n'}
for path,text in outputs.items():
 if args.check:
  if not Path(path).exists() or Path(path).read_text()!=text:sys.exit('Stale inventory: '+path)
 else:Path(path).write_text(text)
print(json.dumps(manifest['counts'],ensure_ascii=False))
