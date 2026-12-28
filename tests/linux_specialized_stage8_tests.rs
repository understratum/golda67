#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn run(src:&str,tier:OptTier,label:&str)->std::process::Output{use std::{os::unix::fs::PermissionsExt,process::Command};let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{label} {tier:?}: {e:?}"));let p=std::env::temp_dir().join(format!("golda-stage8-{}-{label}-{tier:?}",std::process::id()));std::fs::write(&p,art.bytes).unwrap();std::fs::set_permissions(&p,std::fs::Permissions::from_mode(0o700)).unwrap();let o=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&p))), std::path::Path::new(&(&p))).unwrap();let _=std::fs::remove_file(p);o}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn nonblocking_eventfd_counter_and_semaphore_all_tiers(){
 let src=r#"fn main()->int {
 match std.os.eventfd_open_nonblocking(EventFdMode::Counter,u32(0)) {Err(e)=>return e,Ok(e)=>{
 match std.os.eventfd_read(e) {Err(x)=>assert(x == -11),_=>return 1}
 assert(std.os.eventfd_write(e,u64(5)).unwrap_or(-1)==0)
 match std.os.eventfd_read(e) {Err(x)=>return x,Ok(n)=>assert(n==u64(5))}
 match std.os.eventfd_read(e) {Err(x)=>assert(x == -11),_=>return 2}
 assert(std.os.eventfd_nonblocking(e,false).unwrap_or(-1)==0)
 assert(std.os.eventfd_nonblocking(e,true).unwrap_or(-1)==0)
 match std.os.eventfd_read(e) {Err(x)=>assert(x == -11),_=>return 3}
 assert(std.os.eventfd_close(e).unwrap_or(-1)==0)
 }}
 match std.os.eventfd_open_nonblocking(EventFdMode::Semaphore,u32(2)) {Err(e)=>return e,Ok(e)=>{
 match std.os.eventfd_read(e) {Err(x)=>return x,Ok(n)=>assert(n==u64(1))}
 match std.os.eventfd_read(e) {Err(x)=>return x,Ok(n)=>assert(n==u64(1))}
 match std.os.eventfd_read(e) {Err(x)=>assert(x == -11),_=>return 4}
 assert(std.os.eventfd_close(e).unwrap_or(-1)==0)
 }}
 assert(linux_host_eventfd_open(0,4)==-22)
 assert(linux_host_eventfd_open(0,-1)==-22)
 return 0
}"#;
 for tier in TIERS{let o=run(src,tier,"eventfd");assert_eq!(o.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&o.stderr));}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn memfd_data_seals_and_closed_states_all_tiers(){
 let src=r#"fn exercise(f: MemFile)->int {
 assert(std.os.memfd_add_seal(f,MemSeal::PreventWrite).unwrap_or(-1)==0)
 return 0
}
fn seal_test(f: MemFile)->int {
 assert(std.os.memfd_add_seal(f,MemSeal::PreventShrink).unwrap_or(-1)==0)
 assert((std.os.memfd_seals(f).unwrap_or(-1) & 2)==2)
 match std.os.memfd_set_len(f,1) {Err(e)=>assert(e == -1),_=>return 1}
 assert(std.os.memfd_add_seal(f,MemSeal::PreventGrow).unwrap_or(-1)==0)
 match std.os.memfd_set_len(f,5) {Err(e)=>assert(e == -1),_=>return 2}
 return 0
}
fn main()->int {
 let name:[u8;4]=[u8(116),u8(101),u8(115),u8(116)]
 match std.os.memfd_open(&name) {Err(e)=>return e,Ok(f)=>{
 assert(std.os.memfd_seals(f).unwrap_or(-1)==0)
 let data:[u8;4]=[u8(1),u8(2),u8(3),u8(4)]
 assert(std.os.memfd_write(f,&data,0,4).unwrap_or(-1)==4)
 assert(std.os.memfd_seek(f,0,SeekOrigin::Start).unwrap_or(-1)==0)
 let mut out:[u8;6]=[u8(99);6]
 assert(std.os.memfd_read(f,&mut out,1,4).unwrap_or(-1)==4)
 assert(out[0]==99 and out[1]==1 and out[4]==4 and out[5]==99)
 assert(seal_test(f)==0)
 assert(exercise(f)==0)
 match std.os.memfd_write(f,&data,0,4) {Err(e)=>assert(e == -1),_=>return 3}
 assert(std.os.memfd_add_seal(f,MemSeal::PreventFurtherSeals).unwrap_or(-1)==0)
 match std.os.memfd_add_seal(f,MemSeal::PreventFutureWrite) {Err(e)=>assert(e == -1),_=>return 4}
 assert(std.os.memfd_close(f).unwrap_or(-1)==0)
 match std.os.memfd_seals(f) {Err(e)=>assert(e == -9),_=>return 5}
 }}
 let nul:[u8;3]=[u8(65),u8(0),u8(66)]
 match std.os.memfd_open(&nul) {Err(e)=>assert(e == -22),_=>return 6}
 let long:[u8;250]=[u8(65);250]
 match std.os.memfd_open(&long) {Err(e)=>assert(e == -22),_=>return 7}
 assert(linux_host_memfd_add_seal(0,3)==-22)
 assert(linux_host_memfd_add_seal(-1,1)==-22)
 return 0
}"#;
 for tier in TIERS{let o=run(src,tier,"memfd");assert_eq!(o.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&o.stderr));}
}
#[test]
fn memfd_and_nonblocking_eventfd_are_target_sealed_and_typed(){
 for body in ["std.os.memfd_open(&name)", "linux_host_memfd_create(\"x\")", "linux_host_memfd_get_seals(1)", "linux_host_memfd_add_seal(1,1)", "std.os.eventfd_open_nonblocking(EventFdMode::Counter,u32(0))"] {
  let src=format!("fn main()->int {{ let name:[u8;1]=[u8(65)]; let x = {body}; return 0 }}");
  for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
   assert_eq!(compile(&src,OptTier::O0,target).err().unwrap().code,"E0902", "{body} {target:?}");
  }
 }
 for body in ["linux_host_memfd_create(1)", "linux_host_memfd_get_seals(\"x\")", "linux_host_memfd_add_seal(1,\"x\")"] {
  let src=format!("fn main()->int {{ let name:[u8;1]=[u8(65)]; let x = {body}; return 0 }}");
  assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{body}");
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn memfd_cloexec_and_fd_cleanup_all_tiers(){
 use std::{io::{BufRead,BufReader,Write},os::unix::fs::PermissionsExt,process::{Command,Stdio}};
 let src=r#"fn main()->int {
 let name:[u8;4]=[u8(116),u8(101),u8(115),u8(116)]
 match std.os.memfd_open(&name) {Err(e)=>return e,Ok(f)=>{
  print_int(f.value); print("\n")
  let mut b:[u8;1]=[u8(0)]; assert(host_read(0,&mut b,0,1)==1)
  assert(std.os.memfd_close(f).unwrap_or(-1)==0)
  print("closed\n"); assert(host_read(0,&mut b,0,1)==1)
 }} return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();
  let exe=std::env::temp_dir().join(format!("golda-memfd-cloexec-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdin(Stdio::piped()).stdout(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();
  let mut stdout=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();stdout.read_line(&mut line).unwrap();
  let fd:u32=line.trim().parse().unwrap();let path=format!("/proc/{}/fd/{fd}",child.id());
  assert!(std::fs::read_link(&path).unwrap().to_string_lossy().contains("memfd:test"));
  let info=std::fs::read_to_string(format!("/proc/{}/fdinfo/{fd}",child.id())).unwrap();
  let flags=u32::from_str_radix(info.lines().find_map(|l|l.strip_prefix("flags:\t")).unwrap(),8).unwrap();assert_ne!(flags & 0o2000000,0);
  let mut stdin=child.stdin.take().unwrap();stdin.write_all(b"x").unwrap();line.clear();stdout.read_line(&mut line).unwrap();assert_eq!(line,"closed\n");assert!(!std::path::Path::new(&path).exists());
  stdin.write_all(b"x").unwrap();assert!(child.wait().unwrap().success());let _=std::fs::remove_file(exe);
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn memfd_eintr_policies_all_tiers(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"fn main()->int {
 let name:[u8;1]=[u8(65)]
 match std.os.memfd_open(&name) {Err(e)=>assert(e == -4),_=>return 1}
 match std.os.memfd_open(&name) {Err(e)=>return e,Ok(f)=>{
  match std.os.memfd_seals(f) {Err(e)=>assert(e == -4),_=>return 2}
  assert(std.os.memfd_seals(f).unwrap_or(-1)==0)
  match std.os.memfd_add_seal(f,MemSeal::PreventGrow) {Err(e)=>assert(e == -4),_=>return 3}
  let b:[u8;1]=[u8(42)]; assert(std.os.memfd_write(f,&b,0,1).unwrap_or(-1)==1)
  assert(std.os.memfd_seek(f,0,SeekOrigin::Start).unwrap_or(-1)==0)
  let mut out:[u8;1]=[u8(0)]; assert(std.os.memfd_read(f,&mut out,0,1).unwrap_or(-1)==1 and out[0]==42)
  match std.os.memfd_close(f) {Err(e)=>assert(e == -4),_=>return 4}
 }} return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
  let exe=std::env::temp_dir().join(format!("golda-memfd-eintr-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_memfd_fault.py")).arg(&report).arg(&exe).output().unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
  let stats=std::fs::read_to_string(&report).unwrap();assert!(stats.contains("\"calls\": {\"create\": 2, \"get\": 2, \"add\": 1, \"read\": 2, \"write\": 2, \"close\": 1}"),"{stats}");
  let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn memfd_boundary_names_slices_and_future_write(){
 let src=r#"
fn test_name(name: &[u8])->int {
 match std.os.memfd_open(name) {Err(e)=>return e,Ok(f)=>{
  let payload:[u8;2]=[u8(7),u8(8)]
  match std.os.memfd_write(f,&payload,1,2) {Err(e)=>assert(e == -22),_=>return 1}
  match std.os.memfd_write(f,&payload,-1,1) {Err(e)=>assert(e == -22),_=>return 2}
  assert(std.os.memfd_write(f,&payload,0,2).unwrap_or(-1)==2)
  match std.os.memfd_add_seal(f,MemSeal::PreventFutureWrite) {
   Err(e)=>assert(e == -22 or e == -38),
   Ok(_)=>{
    assert((std.os.memfd_seals(f).unwrap_or(-1) & 16)==16)
    match std.os.memfd_write(f,&payload,0,1) {Err(e)=>assert(e == -1),_=>return 3}
   },
  }
  assert(std.os.memfd_close(f).unwrap_or(-1)==0)
 }} return 0
}
fn main()->int {
 let fd=linux_host_memfd_create(""); assert(fd>=0); assert(std.os.close(fd).unwrap_or(-1)==0)
 let max:[u8;249]=[u8(65);249]; assert(test_name(&max)==0)
 assert(linux_host_memfd_get_seals(-1)==-22)
 assert(linux_host_memfd_get_seals(2147483648)==-22)
 assert(linux_host_memfd_add_seal(0,0)==-22)
 assert(linux_host_memfd_add_seal(0,32)==-22)
 return 0
}
"#;
 for tier in TIERS{let o=run(src,tier,"memfd-boundaries");assert_eq!(o.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&o.stderr));}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn nonblocking_eventfd_overflow_and_reserved_value(){
 let src=r#"fn main()->int {
 match std.os.eventfd_open_nonblocking(EventFdMode::Counter,u32(0)) {Err(e)=>return e,Ok(f)=>{
  match std.os.eventfd_write(f,u64(-1)) {Err(e)=>assert(e == -22),_=>return 1}
  assert(std.os.eventfd_write(f,u64(-2)).unwrap_or(-1)==0)
  match std.os.eventfd_write(f,u64(1)) {Err(e)=>assert(e == -11),_=>return 2}
  match std.os.eventfd_read(f) {Err(e)=>return e,Ok(v)=>assert(v == u64(-2))}
  assert(std.os.eventfd_write(f,u64(1)).unwrap_or(-1)==0)
  assert(std.os.eventfd_close(f).unwrap_or(-1)==0)
 }} return 0
}"#;
 for tier in TIERS{let o=run(src,tier,"eventfd-overflow");assert_eq!(o.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&o.stderr));}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn nonblocking_eventfd_flags_are_atomic_and_toggle_preserves_cloexec(){
 use std::{io::{BufRead,BufReader,Write},os::unix::fs::PermissionsExt,process::{Command,Stdio}};
 let src=r#"fn main()->int {
 match std.os.eventfd_open_nonblocking(EventFdMode::Counter,u32(0)) {Err(e)=>return e,Ok(f)=>{
  print_int(f.value); print("\n")
  let mut b:[u8;1]=[u8(0)]; assert(host_read(0,&mut b,0,1)==1)
  assert(std.os.eventfd_nonblocking(f,false).unwrap_or(-1)==0); print("off\n")
  assert(host_read(0,&mut b,0,1)==1)
  assert(std.os.eventfd_nonblocking(f,true).unwrap_or(-1)==0); print("on\n")
  assert(host_read(0,&mut b,0,1)==1)
  assert(std.os.eventfd_close(f).unwrap_or(-1)==0)
 }} return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();let exe=std::env::temp_dir().join(format!("golda-eventfd-flags-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdin(Stdio::piped()).stdout(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();let mut stdout=BufReader::new(child.stdout.take().unwrap());
  let mut line=String::new();stdout.read_line(&mut line).unwrap();let fd:u32=line.trim().parse().unwrap();let mut input=child.stdin.take().unwrap();
  for (step,expected) in [("",true),("off",false),("on",true)] {
   if !step.is_empty(){input.write_all(b"x").unwrap();line.clear();stdout.read_line(&mut line).unwrap();assert_eq!(line.trim(),step);}
   let info=std::fs::read_to_string(format!("/proc/{}/fdinfo/{fd}",child.id())).unwrap();let flags=u32::from_str_radix(info.lines().find_map(|l|l.strip_prefix("flags:\t")).unwrap(),8).unwrap();
   assert_ne!(flags & 0o2000000,0);assert_eq!(flags & 0o4000 != 0,expected,"{tier:?} {step}");
  }
  input.write_all(b"x").unwrap();assert!(child.wait().unwrap().success());let _=std::fs::remove_file(exe);
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn eventfd_short_io_and_eintr_are_checked(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"fn main()->int {
 match std.os.eventfd_open_nonblocking(EventFdMode::Counter,u32(0)) {Err(e)=>return e,Ok(f)=>{
  match std.os.eventfd_write(f,u64(1)) {Err(e)=>assert(e == -5),_=>return 1}
  assert(std.os.eventfd_write(f,u64(7)).unwrap_or(-1)==0)
  match std.os.eventfd_read(f) {Err(e)=>assert(e == -5),_=>return 2}
  match std.os.eventfd_read(f) {Err(e)=>return e,Ok(v)=>assert(v==u64(7))}
  assert(std.os.eventfd_close(f).unwrap_or(-1)==0)
 }} return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();let exe=std::env::temp_dir().join(format!("golda-eventfd-short-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_eventfd_fault.py")).arg(&report).arg(&exe).output().unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let stats=std::fs::read_to_string(&report).unwrap();
  assert!(stats.contains("\"calls\": {\"read\": 3, \"write\": 2}"),"{stats}");let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn repeated_memfd_close_does_not_exhaust_limited_fd_table(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"fn main()->int {
 let name:[u8;1]=[u8(65)]
 for i in 0..100 {
  match std.os.memfd_open(&name) {Err(e)=>return e,Ok(f)=>assert(std.os.memfd_close(f).unwrap_or(-1)==0)}
 } return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap();let exe=std::env::temp_dir().join(format!("golda-memfd-limit-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_fd_limit.py")).arg(&exe).output().unwrap();
  assert!(out.status.success(),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let _=std::fs::remove_file(exe);
 }
}

#[path = "support/spawn.rs"]
mod spawn;
