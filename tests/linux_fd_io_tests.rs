#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn duplicate_pipe_and_sync_all_tiers() {
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn positioned(fd:int,duplicate:int)->int {
 let patch:[u8;2]=[u8(88),u8(89)]
 assert(std.os.pwrite(duplicate,&patch,0,2,1).unwrap_or(-1)==2)
 let mut result:[u8;5]=[u8(0);5]
 assert(std.os.pread(fd,&mut result,1,3,0).unwrap_or(-1)==3)
 assert(result[0]==0 and result[1]==65 and result[2]==88 and result[3]==89 and result[4]==0)
 assert(std.os.seek(duplicate,0,SeekOrigin::Current).unwrap_or(-1)==3)
 match std.os.pread(fd,&mut result,0,2,-1) {Err(e)=>assert(e == -22),_=>return 4}
 match std.os.pwrite(fd,&patch,1,2,0) {Err(e)=>assert(e == -22),_=>return 5}
 return 0
}
fn replace_destination(source:int)->int {
 let name:[u8;3]=[u8(111),u8(108),u8(100)]
 let old=std.os.memfd_open(&name).unwrap_or(new MemFile {value:-1})
 assert(old.value>=0 and old.value!=source)
 assert(std.os.dup3_cloexec(source,old.value).unwrap_or(-1)==old.value)
 let z:[u8;1]=[u8(90)]
 assert(std.os.pwrite(old.value,&z,0,1,0).unwrap_or(-1)==1)
 let mut got:[u8;1]=[u8(0)]
 assert(std.os.pread(source,&mut got,0,1,0).unwrap_or(-1)==1 and got[0]==90)
 assert(std.os.close(old.value).unwrap_or(-1)==0)
 return 0
}
fn sync_and_duplicate()->int {
 let name:[u8;2]=[u8(102),u8(100)]
 let file=std.os.memfd_open(&name).unwrap_or(new MemFile {value:-1})
 let fd=file.value
 assert(fd>=0)
 let duplicate=std.os.dup_cloexec(fd).unwrap_or(-1)
 assert(duplicate>=0 and duplicate!=fd)
 match std.os.dup3_cloexec(fd,fd) {Err(e)=>assert(e == -22),_=>return 6}
 assert(std.os.dup3_cloexec(fd,duplicate).unwrap_or(-1)==duplicate)
 let data:[u8;3]=[u8(65),u8(66),u8(67)]
 assert(std.os.write_some(fd,&data,0,3).unwrap_or(-1)==3)
 assert(positioned(fd,duplicate)==0)
 assert(replace_destination(fd)==0)
 assert(std.os.fsync(fd).unwrap_or(-1)==0)
 assert(std.os.fdatasync(duplicate).unwrap_or(-1)==0)
 assert(std.os.close(duplicate).unwrap_or(-1)==0)
 assert(std.os.memfd_close(file).unwrap_or(-1)==0)
 return 0
}
fn pipe_check(nonblocking:bool)->int {
 let p=std.os.pipe(nonblocking).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
 assert(p.read_end>=0 and p.write_end>=0)
 if nonblocking {
  let mut buf:[u8;2]=[u8(9);2]
  match std.os.read_some(p.read_end,&mut buf,0,2) { Err(e)=>assert(e == -11),Ok(_)=>return 3 }
 }
 let a:[u8;2]=[u8(1),u8(2)]
 let b:[u8;1]=[u8(3)]
 assert(std.os.writev2(p.write_end,&a,&b).unwrap_or(-1)==3)
 let mut aout:[u8;2]=[u8(0);2]
 let mut bout:[u8;1]=[u8(0);1]
 assert(std.os.readv2(p.read_end,&mut aout,&mut bout).unwrap_or(-1)==3)
 assert(aout[0]==1 and aout[1]==2 and bout[0]==3)
 let input:[u8;2]=[u8(0),u8(255)]
 assert(std.os.write_some(p.write_end,&input,0,2).unwrap_or(-1)==2)
 let mut output:[u8;2]=[u8(9);2]
 assert(std.os.read_some(p.read_end,&mut output,0,2).unwrap_or(-1)==2)
 assert(output[0]==0 and output[1]==255)
 assert(std.os.close(p.write_end).unwrap_or(-1)==0)
 assert(std.os.read_some(p.read_end,&mut output,0,2).unwrap_or(-1)==0)
 assert(std.os.close(p.read_end).unwrap_or(-1)==0)
 return 0
}
fn vector_short()->int {
 let p=std.os.pipe(false).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
 let input:[u8;3]=[u8(7),u8(8),u8(9)]
 assert(std.os.write_some(p.write_end,&input,0,3).unwrap_or(-1)==3)
 assert(std.os.close(p.write_end).unwrap_or(-1)==0)
 let mut a:[u8;2]=[u8(91);2];let mut b:[u8;2]=[u8(92);2]
 assert(std.os.readv2(p.read_end,&mut a,&mut b).unwrap_or(-1)==3)
 assert(a[0]==7 and a[1]==8 and b[0]==9 and b[1]==92)
 assert(std.os.readv2(p.read_end,&mut a,&mut b).unwrap_or(-1)==0)
 assert(std.os.close(p.read_end).unwrap_or(-1)==0)
 return 0
}
fn invalid_intrinsics()->int {
 let mut b:[u8;2]=[u8(88);2]
 let x:[u8;2]=[u8(44);2]
 assert(linux_host_fd_pipe(2)==-22)
 assert(linux_host_fd_dup(4294967296)==-9)
 assert(linux_host_fd_dup3(0,4294967296)==-9)
 assert(linux_host_fd_sync(4294967296)==-9)
 assert(linux_host_fd_data_sync(4294967296)==-9)
 assert(linux_host_pread(0,&mut b,0,1,-1)==-22)
 assert(linux_host_pwrite(0,&x,1,2,0)==-22)
 let mut c:[u8;2]=[u8(99);2]
 assert(linux_host_readv2(4294967296,&mut b,&mut c)==-9)
 assert(linux_host_writev2(4294967296,&x,&x)==-9)
 return 0
}
fn main()->int {
 assert(invalid_intrinsics()==0)
 assert(sync_and_duplicate()==0)
 assert(pipe_check(false)==0)
 assert(pipe_check(true)==0)
 assert(vector_short()==0)
 match std.os.dup_cloexec(-1) {Err(e)=>assert(e == -9),_=>return 1}
 match std.os.fsync(2147483648) {Err(e)=>assert(e == -9),_=>return 2}
 match std.os.fdatasync(2147483647) {Err(e)=>assert(e == -9),_=>return 3}
 return 0
}"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
  let exe=std::env::temp_dir().join(format!("golda-fd-io-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);
  assert_eq!(out.status.code(),Some(0),"{tier:?} stderr={}",String::from_utf8_lossy(&out.stderr));
 }
}
#[test]
fn fd_wrappers_are_target_sealed() {
 for call in ["std.os.dup3_cloexec(0,1)","std.os.readv2(0,&mut b,&mut c)","std.os.writev2(0,&b,&c)","std.os.pread(0,&mut b,0,1,0)","std.os.pwrite(0,&b,0,1,0)","std.os.pipe(false)","std.os.dup_cloexec(0)","std.os.fsync(0)","std.os.fdatasync(0)"] {
  let src=format!("fn main()->int {{ let mut b:[u8;1]=[u8(0)]; let mut c:[u8;1]=[u8(0)]; let v={call}; return 0 }}");
  compile(&src,OptTier::O0,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{call}: {e:?}"));
  for t in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(&src,OptTier::O0,t).err().unwrap().code,"E0902","{call} {t:?}");}
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn fd_eintr_and_atomic_flags_all_tiers() {
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn mutating(fd:int)->int {
 match std.os.dup_cloexec(fd) {Err(e)=>assert(e == -4),_=>return 1}
 let copy=std.os.dup_cloexec(fd).unwrap_or(-1);assert(copy>=0)
 match std.os.dup3_cloexec(fd,copy) {Err(e)=>assert(e == -4),_=>return 2}
 assert(std.os.dup3_cloexec(fd,copy).unwrap_or(-1)==copy)
 match std.os.fsync(fd) {Err(e)=>assert(e == -4),_=>return 3}
 match std.os.fdatasync(fd) {Err(e)=>assert(e == -4),_=>return 4}
 assert(std.os.close(copy).unwrap_or(-1)==0)
 return 0
}
fn position(fd:int)->int {
 let data:[u8;2]=[u8(11),u8(12)]
 assert(std.os.pwrite(fd,&data,0,2,0).unwrap_or(-1)==2)
 let mut result:[u8;2]=[u8(0);2]
 assert(std.os.pread(fd,&mut result,0,2,0).unwrap_or(-1)==2)
 assert(result[0]==11 and result[1]==12)
 return 0
}
fn pipes()->int {
 match std.os.pipe(true) {Err(e)=>assert(e == -4),_=>return 5}
 let p=std.os.pipe(true).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
 assert(p.read_end>=0 and p.write_end>=0)
 let a:[u8;1]=[u8(31)];let b:[u8;1]=[u8(32)]
 assert(std.os.writev2(p.write_end,&a,&b).unwrap_or(-1)==2)
 let mut x:[u8;1]=[u8(0)];let mut y:[u8;1]=[u8(0)]
 assert(std.os.readv2(p.read_end,&mut x,&mut y).unwrap_or(-1)==2)
 assert(x[0]==31 and y[0]==32)
 assert(std.os.close(p.read_end).unwrap_or(-1)==0)
 assert(std.os.close(p.write_end).unwrap_or(-1)==0)
 return 0
}
fn main()->int {
 let name:[u8;2]=[u8(102),u8(100)]
 let file=std.os.memfd_open(&name).unwrap_or(new MemFile {value:-1});assert(file.value>=0)
 assert(mutating(file.value)==0)
 assert(position(file.value)==0)
 assert(std.os.memfd_close(file).unwrap_or(-1)==0)
 assert(pipes()==0)
 return 0
}"#;
 let root=std::env::temp_dir().join(format!("golda-fd-fault-{}",std::process::id()));std::fs::create_dir(&root).unwrap();
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=root.join(format!("exec-{tier:?}"));let report=root.join(format!("report-{tier:?}"));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_fd_io_fault.py")).arg(&report).arg(&exe).output().unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
  let stats=std::fs::read_to_string(&report).unwrap();
  for expected in ["\"dup\": 2", "\"dup3\": 2", "\"pipe\": 2", "\"fsync\": 1", "\"fdatasync\": 1", "\"pread\": 2", "\"pwrite\": 2", "\"readv\": 2", "\"writev\": 2", "\"dup_command\": 1030", "\"dup3\": 524288", "\"pipe\": 526336"] {assert!(stats.contains(expected),"{tier:?} missing {expected}: {stats}");}
 }
 std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn fd_raw_sir_rejects_forged_byte_views() {
 use golda::{ast::{SirExpr as E,SirStmt as S},stdlib::StdFn,sir_verify::verify_program};
 let mut p=golda::compile_to_sir_with_tier("fn main()->int { return 0 }",OptTier::O0).unwrap();
 let forged=||E::StdCall {func:StdFn::FatPtrMake,args:vec![E::Int(1),E::Int(16)]};
 for (func,args) in [
  (StdFn::HostPread,vec![E::Int(0),forged(),E::Int(0),E::Int(1),E::Int(0)]),
  (StdFn::HostPwrite,vec![E::Int(0),forged(),E::Int(0),E::Int(1),E::Int(0)]),
  (StdFn::HostReadv2,vec![E::Int(0),forged(),forged()]),
  (StdFn::HostWritev2,vec![E::Int(0),forged(),forged()]),
 ] {
  p.funcs[0].body=vec![S::Return(Some(E::StdCall {func,args}))];
  assert_eq!(verify_program(&p).unwrap_err().code,"E0901","{func:?}");
 }
}
#[test]
fn fd_rejects_stale_borrowed_views_and_wrong_types() {
 for call in ["std.os.pread(0,view,0,1,0)","std.os.pwrite(0,view,0,1,0)","std.os.readv2(0,view,&mut out)","std.os.readv2(0,&mut out,view)","std.os.writev2(0,view,&out)","std.os.writev2(0,&out,view)"] {
  let src=format!("fn main()->int {{let b=alloc_buf(8); let view:&mut[u8]=buf_slice(b,8); free_buf(b); let mut out:[u8;1]=[u8(0)]; let v={call}; return 0}}");
  assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{call}");
 }
 for call in ["std.os.pipe(1)","std.os.pread(0,&b,0,1,0)","std.os.readv2(0,&b,&b)","linux_host_fd_pipe(true)"] {
  let src=format!("fn main()->int {{let b:[u8;1]=[u8(0)];let v={call};return 0}}");
  assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{call}");
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn repeated_pipe_and_dup_do_not_exhaust_limited_fds() {
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"fn once()->int {
 let p=std.os.pipe(true).unwrap_or(new PipeEnds {read_end:-1,write_end:-1})
 assert(p.read_end>=0 and p.write_end>=0)
 let copy=std.os.dup_cloexec(p.read_end).unwrap_or(-1)
 assert(copy>=0)
 assert(std.os.close(copy).unwrap_or(-1)==0)
 assert(std.os.close(p.read_end).unwrap_or(-1)==0)
 assert(std.os.close(p.write_end).unwrap_or(-1)==0)
 return 0
}
fn main()->int {let mut i=0;while i<200 {assert(once()==0);i=i+1};return 0}"#;
 for tier in [OptTier::O0,OptTier::O2] {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
  let exe=std::env::temp_dir().join(format!("golda-fd-limit-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_fd_limit.py")).arg(&exe).output().unwrap();let _=std::fs::remove_file(exe);
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
 }
}
#[test]
fn fd_raw_intrinsics_are_target_sealed() {
 use golda::{ast::{SirExpr as E,SirStmt as S},stdlib::StdFn,sir_verify::verify_target};
 let mut p=golda::compile_to_sir_with_tier("fn main()->int { return 0 }",OptTier::O0).unwrap();
 for (func,arity) in [(StdFn::HostFdDup,1),(StdFn::HostFdDup3,2),(StdFn::HostFdPipe,1),(StdFn::HostFdSync,1),(StdFn::HostFdDataSync,1),(StdFn::HostPread,5),(StdFn::HostPwrite,5),(StdFn::HostReadv2,3),(StdFn::HostWritev2,3)] {
  p.funcs[0].body=vec![S::Return(Some(E::StdCall {func,args:vec![E::Int(0);arity]}))];
  for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(verify_target(&p,target).unwrap_err().code,"E0902","{func:?} {target:?}");}
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn pipe_failure_with_one_fd_free_leaves_no_half_pipe() {
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"fn main()->int {
 let mut i=0
 while i<25 {
  match std.os.pipe(false) {Err(e)=>assert(e == -24),_=>return 1}
  let a=std.os.dup_cloexec(0).unwrap_or(-1)
  assert(a>=0)
  assert(std.os.close(a).unwrap_or(-1)==0)
  i=i+1
 }
 return 0
}"#;
 for tier in [OptTier::O0,OptTier::O2] {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-fd-pressure-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_fd_pressure.py")).arg(&exe).output().unwrap();let _=std::fs::remove_file(exe);
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
 }
}

#[test]
fn vector_second_operand_cannot_be_forged() {
 use golda::{ast::{SirExpr as E,SirStmt as S},stdlib::StdFn,sir_verify::verify_program};
 let mut p=golda::compile_to_sir_with_tier("fn main()->int {let mut b:[u8;2]=[u8(0);2]; let mut c:[u8;2]=[u8(0);2]; return 0}",OptTier::O0).unwrap();
 let slot=p.funcs[0].locals.iter().position(|l|l.name=="b").unwrap();
 let view=||E::StdCall {func:StdFn::SliceFromArray,args:vec![E::Var(slot),E::Int(2)]};
 let other=p.funcs[0].locals.iter().position(|l|l.name=="c").unwrap();
 let valid=||E::StdCall {func:StdFn::SliceFromArray,args:vec![E::Var(other),E::Int(2)]};
 let forged=||E::StdCall {func:StdFn::FatPtrMake,args:vec![E::Int(1),E::Int(2)]};
 for func in [StdFn::HostReadv2,StdFn::HostWritev2] {
  *p.funcs[0].body.last_mut().unwrap()=S::Return(Some(E::StdCall {func,args:vec![E::Int(0),view(),valid()]}));
  verify_program(&p).unwrap_or_else(|e|panic!("valid {func:?}: {e:?}"));
  *p.funcs[0].body.last_mut().unwrap()=S::Return(Some(E::StdCall {func,args:vec![E::Int(0),view(),forged()]}));
  assert_eq!(verify_program(&p).unwrap_err().code,"E0901","{func:?}");
 }
}

#[path = "support/spawn.rs"]
mod spawn;
