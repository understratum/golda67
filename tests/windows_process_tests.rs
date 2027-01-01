#![forbid(unsafe_code)]
//! Temporary B0 process PE/CPU/native gate. No native Windows claim on Linux.
use golda::{ast::{OptTier,TargetOs},cpu::CpuFeatures};
use std::{fs,path::{Path,PathBuf},sync::OnceLock};
#[path="support/windows_pe.rs"] mod windows_pe;
#[path="support/spawn.rs"] mod spawn;
// Agent 7 R1 cross-host parity corpus: same Golda sources compiled for
// linux-x86_64 and windows-x86-64, executed natively on whichever host runs
// this binary. Gated by selfhost/tools/r1_compare_windows_linux.py.
#[path="support/windows_parity.rs"] mod windows_parity;
use windows_pe::*;
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
#[derive(Debug)]
struct Image{name:String,path:PathBuf,case:String,native:bool,exit:i32,child_exit:i32}
fn output_in_dir(path:&Path,dir:&Path)->std::process::Output{
 let mut command=spawn::executable_command(path);command.current_dir(dir);spawn::output_command(&mut command,path)
}
fn source(body:&str)->String{format!("fn main()->int{{{body}\nreturn 0}}")}
fn source_append(body:&str)->String{let append=r#"fn append(dst:&mut[u8],used:int,src:str)->int{let n=len(src);let mut i=0;while i<n{dst[used+i]=u8(str_byte_at(src,i));i=i+1}dst[used+n]=u8(0);return used+n+1}"#;format!("{append}\nfn main()->int{{{body}\nreturn 0}}")}
fn images()->&'static Vec<Image>{
 static IMAGES:OnceLock<Vec<Image>>=OnceLock::new();
 IMAGES.get_or_init(||{
  let root=Path::new(env!("CARGO_MANIFEST_DIR"));let dir=root.join("tmp_bench/windows_process/images");fs::create_dir_all(&dir).unwrap();
  let cases:Vec<(&str,String,bool,i32,i32)>=vec![
   ("success",source_append(r#"let mut argv:[u8;64]=[u8(0);64]
let mut u=append(&mut argv,0,"child.exe")
u=append(&mut argv,u,"arg with spaces")
assert(host_run("{CHILD}",(&argv).slice(0,u),0,1,2)==0)"#),true,0,0),
   ("exit_code",source_append(r#"let mut argv:[u8;64]=[u8(0);64]
let u=append(&mut argv,0,"child.exe")
assert(host_run("{CHILD}",(&argv).slice(0,u),0,1,2)==42)"#),true,0,42),
   ("path_invalid",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("",(&argv).slice(0,8),0,1,2)==-22)"#),false,0,0),
   ("path_long",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("C:\\a",(&argv).slice(0,8),0,1,2)==-36)"#),false,0,0),
   ("path_convert_failed",source(r#"let bad:[u8;1]=[u8(255)]
let mut argv:[u8;8]=[u8(0);8]
assert(host_run(bytes_as_str(&bad),(&argv).slice(0,8),0,1,2)==-84)"#),false,0,0),
   ("path_convert_mismatch",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("C:\\child.exe",(&argv).slice(0,8),0,1,2)==-84)"#),false,0,0),
   ("argv_invalid",source(r#"let mut argv:[u8;1]=[u8(65)]
assert(host_run("C:\\child.exe",(&argv).slice(0,1),0,1,2)==-22)"#),false,0,0),
   ("argv_long",source(r#"let mut argv:[u8;65537]=[u8(65);65537]
assert(host_run("C:\\child.exe",(&argv).slice(0,65537),0,1,2)==-7)"#),false,0,0),
   ("argv_many",source(r#"let mut argv:[u8;8192]=[u8(0);8192]
assert(host_run("C:\\child.exe",(&argv).slice(0,8192),0,1,2)==-7)"#),false,0,0),
   ("arg_convert_failed",source(r#"let mut argv:[u8;8]=[u8(0);8]
argv[0]=u8(255);argv[1]=u8(0)
assert(host_run("C:\\child.exe",(&argv).slice(0,2),0,1,2)==-84)"#),false,0,0),
   ("cmd_long",source(r#"let mut argv:[u8;70000]=[u8(65);70000]
argv[69999]=u8(0)
assert(host_run("C:\\child.exe",(&argv).slice(0,70000),0,1,2)==-7)"#),false,0,0),
   ("stdin_bad",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("C:\\child.exe",(&argv).slice(0,8),-1,1,2)==-9)"#),false,0,0),
   ("stdout_bad",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("C:\\child.exe",(&argv).slice(0,8),0,-1,2)==-9)"#),false,0,0),
   ("stderr_bad",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("C:\\child.exe",(&argv).slice(0,8),0,1,-1)==-9)"#),false,0,0),
   ("create_error",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("C:\\child.exe",(&argv).slice(0,8),0,1,2)==-2)"#),false,0,0),
   ("wait_error",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("C:\\child.exe",(&argv).slice(0,8),0,1,2)==-5)"#),false,0,0),
   ("exit_error",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("C:\\child.exe",(&argv).slice(0,8),0,1,2)==-6)"#),false,0,0),
   ("still_active",source(r#"let mut argv:[u8;8]=[u8(0);8]
assert(host_run("C:\\child.exe",(&argv).slice(0,8),0,1,2)==-5)"#),false,0,0),
   ("close_fatal",source(r#"let mut argv:[u8;8]=[u8(0);8]
host_run("C:\\child.exe",(&argv).slice(0,8),0,1,2)"#),false,103,0),
   ("free_fatal",source(r#"let mut argv:[u8;8]=[u8(0);8]
host_run("C:\\child.exe",(&argv).slice(0,8),0,1,2)"#),false,103,0),
  ];
  let mut out=Vec::new();
  for (tier_index,tier) in TIERS.into_iter().enumerate(){for (case,src,native,exit,child_exit) in &cases{
   for diagnostic in [false,true]{
    let name=format!("{case}-O{tier_index}-{}",if diagnostic{"diagnostic"}else{"normal"});
    // Native cases embed the ABSOLUTE child.exe path (per-image dir under
    // CARGO_MANIFEST_DIR, backslashes escaped for the Golda source); the
    // runtime passes it to CreateProcessW unchanged. No relative search.
    let child_abs=dir.join(&name).join("child.exe");
    let src_i=src.replace("{CHILD}",&child_abs.to_string_lossy().replace('\\',"\\\\"));
    let art=golda::compile_source_with_options(&src_i,TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).unwrap_or_else(|e|panic!("{case}: {e:?}"));
    let bytes=if diagnostic{golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&art.program,TargetOs::WindowsX86_64,&CpuFeatures::baseline(),false,true).unwrap()}else{art.bytes.clone()};
    let path=dir.join(format!("{name}.exe"));fs::write(&path,bytes).unwrap();out.push(Image{name,path,case:case.to_string(),native:*native,exit:*exit,child_exit:*child_exit});
   }
  }}
  let records=out.iter().map(|r|format!(r#"{{"name":"{}","case":"{}","file":"{}.exe","native":{},"exit":{},"child_exit":{}}}"#,r.name,r.case,r.name,r.native,r.exit,r.child_exit)).collect::<Vec<_>>().join(",\n");
  fs::write(dir.join("manifest.json"),format!(r#"{{"schema":"golda.windows-process.images.v1","native_windows_host":{},"records":[{}]}}"#,cfg!(all(target_os="windows",target_arch="x86_64")),records)).unwrap();out
 })
}
#[test]
fn windows_process_pe_layout_and_imports(){
 for image in images(){
  let b=fs::read(&image.path).unwrap();assert_eq!(&b[..2],b"MZ");
  let pe=u32_at(&b,0x3c);assert_eq!(&b[pe..pe+4],b"PE\0\0");
  assert_eq!(u16_at(&b,pe+4),0x8664);assert_eq!(u16_at(&b,pe+24),0x20b);
  let names=imports(&b);assert_eq!(names.len(),KERNEL32_IMPORT_COUNT);
  for name in ["CreateProcessW","WaitForSingleObject","GetExitCodeProcess","CloseHandle","VirtualAlloc","VirtualFree","MultiByteToWideChar","GetStdHandle","GetLastError","ExitProcess","DuplicateHandle"]{assert!(names.iter().any(|(n,_)|n==name),"{name} missing in {:?}",image);}
 }
 assert_eq!(images().len(),160);
}
#[test]
fn windows_process_preserves_output_types_init_effect_and_target_guards(){
 for tier in TIERS{
  // Valid host_run compiles on Windows; malformed argv/fd types are rejected.
  assert!(golda::compile_source_with_options("fn main()->int{let bytes:[u8;8]=[u8(0);8]\nreturn host_run(\"x\",&bytes,0,1,2)}",TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).is_ok());
  for expr in ["host_run(\"x\",\"argv\",0,1,2)","host_run(\"x\",&bytes,0,1,true)"]{
   assert!(golda::compile_source_with_options(&format!("fn main()->int{{let bytes:[u8;1]=[u8(0);1]\nreturn {expr}}}"),TargetOs::WindowsX86_64,CpuFeatures::baseline(),tier,None).is_err());
  }
  for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64]{
   assert_eq!(golda::compile_source_with_options("fn main()->int{let bytes:[u8;1]=[u8(0);1]\nreturn host_run(\"x\",&bytes,0,1,2)}",target,CpuFeatures::baseline(),tier,None).err().unwrap().code,"E0902");
  }
 }
}
#[test]
fn windows_process_images_keep_pe_import_count(){
 for image in images(){let b=fs::read(&image.path).unwrap();let names=imports(&b);assert_eq!(names.len(),KERNEL32_IMPORT_COUNT);assert!(names.iter().any(|(n,_)|n=="CreateProcessW"));}
 assert_eq!(images().len(),160);
}
#[test]
fn windows_process_diagnostic_image_returns_host_run_directly(){
 // Diagnostic image (Phase 0, #165): main RETURNS host_run(...) so the
 // process exit code is host_run's own result. The assert(...) images mask
 // a host_run failure behind exit 101; here a failure surfaces as the raw
 // return (e.g. -22 -> exit 234), which separates "host_run refused" from
 // "assert fired". Deliberately NOT part of images(): the 160-image count
 // and manifest stay untouched.
 let dir=Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp_bench/windows_process/images");
 fs::create_dir_all(&dir).unwrap();
 let cdir=dir.join("diag-child");
 let child_abs=cdir.join("child.exe");
 let body=r#"let mut argv:[u8;64]=[u8(0);64]
let u=append(&mut argv,0,"child.exe")
return host_run("{CHILD}",(&argv).slice(0,u),0,1,2)"#;
 let src=source_append(&body.replace("{CHILD}",&child_abs.to_string_lossy().replace('\\',"\\\\")));
 let art=golda::compile_source_with_options(&src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),OptTier::O0,None).unwrap();
 let path=dir.join("diag-hostrun.exe");fs::write(&path,&art.bytes).unwrap();
 let b=fs::read(&path).unwrap();assert_eq!(&b[..2],b"MZ");
 let names=imports(&b);assert_eq!(names.len(),KERNEL32_IMPORT_COUNT);
 assert!(names.iter().any(|(n,_)|n=="DuplicateHandle"),"DuplicateHandle missing in diagnostic image");
 assert!(names.iter().any(|(n,_)|n=="CreateProcessW"),"CreateProcessW missing in diagnostic image");
 if cfg!(all(target_os="windows",target_arch="x86_64")){
  if cdir.exists(){fs::remove_dir_all(&cdir).unwrap();}fs::create_dir_all(&cdir).unwrap();
  let child_art=golda::compile_source_with_options("fn main()->int{return 0}",TargetOs::WindowsX86_64,CpuFeatures::baseline(),OptTier::O0,None).unwrap();
  fs::write(&child_abs,&child_art.bytes).unwrap();
  let direct=output_in_dir(&child_abs,&cdir);
  assert_eq!(direct.status.code(),Some(0),"direct child run: stdout={:?} stderr={:?}",String::from_utf8_lossy(&direct.stdout),String::from_utf8_lossy(&direct.stderr));
  let run=output_in_dir(&path,&cdir);
  assert_eq!(run.status.code(),Some(0),"diagnostic host_run raw return as process exit: stdout={:?} stderr={:?}",String::from_utf8_lossy(&run.stdout),String::from_utf8_lossy(&run.stderr));
 }
}

// Ladder helpers for the native exact test (process round 2). Kept
// outside the windows cfg so their shape is checked on every host.
fn ladder_tier(name:&str)->OptTier{
 // Image names are `{case}-O{tier_index}-{mode}` (see images()).
 let idx=name.rsplit('-').nth(1).unwrap_or("");
 let d=idx.strip_prefix('O').and_then(|r|r.parse::<usize>().ok()).unwrap_or(0);
 TIERS[d.min(3)]
}
fn ladder_diag_source(child_abs:&Path)->String{
 let body=r#"let mut argv:[u8;64]=[u8(0);64]
let u=append(&mut argv,0,"child.exe")
return host_run("{CHILD}",(&argv).slice(0,u),0,1,2)"#;
 source_append(&body.replace("{CHILD}",&child_abs.to_string_lossy().replace('\\',"\\\\")))
}
#[test]
fn ladder_helpers_build_diag_source_and_parse_tier(){
 assert_eq!(ladder_tier("success-O2-normal"),OptTier::O2);
 assert_eq!(ladder_tier("exit_code-O3-diagnostic"),OptTier::O3);
 assert_eq!(ladder_tier("success-O0-normal"),OptTier::O0);
 let src=ladder_diag_source(Path::new("C:\\imgs\\child.exe"));
 // The diag main returns host_run raw (no assert masking the code).
 assert!(src.contains("return host_run("),"{src}");
 assert!(src.contains(r"C:\\imgs\\child.exe"),"{src}");
}
#[cfg(all(target_os="windows",target_arch="x86_64"))]
#[test]
fn native_windows_executes_process_images_and_compares_exit_codes(){
 // Ladder phase (process round 2): asserting V1/V2 probes for EVERY
 // native image. Each diagnostic println is immediately followed by
 // assertions, so the run log separates the failure layers and the
 // exact phase below stops at the first mismatch:
 //   V1 = child.exe run directly (child binary layer)
 //   V2 = diagnostic host whose main RETURNS host_run(...) raw
 //        (CreateProcessW / __rt_host_run layer; a refusal surfaces
 //        as its negative code, e.g. -22 -> 234, not masked behind
 //        the assert images' exit 101)
 // Agent 6 reads the V1/V2 exit codes to localize the guilty layer.
 for image in images().iter().filter(|i|i.native){
  let dir=image.path.parent().unwrap().join(&image.name);if dir.exists(){fs::remove_dir_all(&dir).unwrap();}fs::create_dir_all(&dir).unwrap();
  let child_src=format!("fn main()->int{{return {}}}",image.child_exit);
  let child_art=golda::compile_source_with_options(&child_src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),OptTier::O0,None).unwrap();
  let child=dir.join("child.exe");fs::write(&child,&child_art.bytes).unwrap();
  let v1=output_in_dir(&child,&dir);
  println!("WINDOWS_PROCESS_V1 {} exit={:?} stderr_len={}",image.name,v1.status.code(),v1.stderr.len());
  assert_eq!(v1.status.code(),Some(image.child_exit),"V1 {} stdout={:?} stderr={:?}",image.name,String::from_utf8_lossy(&v1.stdout),String::from_utf8_lossy(&v1.stderr));
  assert!(v1.stderr.is_empty(),"V1 {} stderr={:?}",image.name,String::from_utf8_lossy(&v1.stderr));
  let diag_src=ladder_diag_source(&child);
  let diag_art=golda::compile_source_with_options(&diag_src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),ladder_tier(&image.name),None).unwrap();
  let diag=dir.join("diag-ladder.exe");fs::write(&diag,&diag_art.bytes).unwrap();
  let v2=output_in_dir(&diag,&dir);
  println!("WINDOWS_PROCESS_V2 {} exit={:?} stderr_len={}",image.name,v2.status.code(),v2.stderr.len());
  assert_eq!(v2.status.code(),Some(image.child_exit),"V2 {} stdout={:?} stderr={:?}",image.name,String::from_utf8_lossy(&v2.stdout),String::from_utf8_lossy(&v2.stderr));
  assert!(v2.stderr.is_empty(),"V2 {} stderr={:?}",image.name,String::from_utf8_lossy(&v2.stderr));
 }
 for image in images().iter().filter(|i|i.native){
  let dir=image.path.parent().unwrap().join(&image.name);if dir.exists(){fs::remove_dir_all(&dir).unwrap();}fs::create_dir_all(&dir).unwrap();
  // Install a real Golda child (return 0 / return 42) as child.exe in the
  // per-image dir. The image was compiled in images() with the ABSOLUTE
  // path of this child.exe embedded in its host_run call (assembled from
  // CARGO_MANIFEST_DIR); no relative-path search is relied upon. Round-2
  // root cause (CreateProcessW arg slots) is fixed in the runtime helper.
  let child_src=format!("fn main()->int{{return {}}}",image.child_exit);
  let child_art=golda::compile_source_with_options(&child_src,TargetOs::WindowsX86_64,CpuFeatures::baseline(),OptTier::O0,None).unwrap();
  let child=dir.join("child.exe");fs::write(&child,&child_art.bytes).unwrap();
  // Diagnostic separation: run the child directly first — a failure here
  // means "child does not start", not "host_run cannot find/run it".
  let child_run=output_in_dir(&child,&dir);
  assert_eq!(child_run.status.code(),Some(image.child_exit),"direct child run {}: stdout={:?} stderr={:?}",image.name,String::from_utf8_lossy(&child_run.stdout),String::from_utf8_lossy(&child_run.stderr));
  let result=output_in_dir(&image.path,&dir);
  assert_eq!(result.status.code(),Some(image.exit),"{} stdout={:?} stderr={:?}",image.name,String::from_utf8_lossy(&result.stdout),String::from_utf8_lossy(&result.stderr));
  assert!(result.stderr.is_empty(),"{}",image.name);
  println!("WINDOWS_PROCESS_NATIVE_PASS {}",image.name);
 }
}

#[test]
fn r1_parity_windows_linux_corpus() {
    // One entry point for the whole corpus; run_suite compiles every case for
    // both x86-64 targets (so a codegen-only Windows regression still fails on
    // Linux) and executes this host's images. Summary::expect_green fails
    // closed when the host is unsupported, a case did not run, or any child
    // returned a non-zero invariant mask.
    windows_parity::run_suite("all").expect_green();
}
