#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn run(src:&str, fault:Option<&str>) {
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    let root=std::env::temp_dir().join(format!("golda-network7-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir(&root).unwrap();
    for tier in TIERS {
        let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
        let exe=root.join(format!("exe-{tier:?}"));let report=root.join(format!("report-{tier:?}.json"));
        std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
        let out=if let Some(script)=fault { Command::new("python3").arg(format!("{}/tests/support/{script}",env!("CARGO_MANIFEST_DIR"))).arg(&report).arg(&exe).output().unwrap() } else {crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap()};
        assert_eq!(out.status.code(),Some(0),"{tier:?}: stdout={:?} stderr={}",out.stdout,String::from_utf8_lossy(&out.stderr));
        if fault.is_some(){let report=std::fs::read_to_string(report).unwrap();assert!(report.contains("\"exit\": 0"),"{report}");assert!(report.contains("\"sendto\": 4"),"{report}");assert!(report.contains("\"shutdown\": 1"),"{report}");}
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn network_additions_are_typed_and_target_sealed(){
 let prefix="let s=new SocketFd {value:0,kind:SocketKind::Stream,family:SocketFamily::Unix}\nlet b:[u8;1]=[u8(0)]\n";
 for expr in ["std.os.socket_shutdown(s,SocketShutdown::Write)","std.os.socket_send_all(s,&b,0,1)"] {
  let src=format!("fn main()->int {{ {prefix} let r={expr}\nreturn 0 }}");
  compile(&src,OptTier::O0,TargetOs::LinuxX86_64).unwrap();
  for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(&src,OptTier::O0,target).err().unwrap().code,"E0902");}
 }
 for expr in ["std.os.socket_shutdown(s,1)","std.os.socket_shutdown(s,true)","std.os.socket_send_all(s,&b,0,true)","linux_host_socket_shutdown(0,true)"] {
  let src=format!("fn main()->int {{ {prefix} let r={expr}\nreturn 0 }}");assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expr}");
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn half_close_preserves_reverse_direction_and_avoids_sigpipe(){run(r#"
fn main()->int {
 match std.os.socket_pair() {Err(e)=>return e, Ok(p)=>{
  let msg:[u8;4]=[u8(1),u8(2),u8(3),u8(4)]
  match std.os.socket_send_all(p.first,&msg,0,4) {WriteAllResult::Complete(n)=>assert(n==4),WriteAllResult::Failed(_,e)=>return e}
  assert(std.os.socket_shutdown(p.first,SocketShutdown::Write).unwrap_or(-1)==0)
  let mut recv:[u8;5]=[u8(99);5]
  match std.os.socket_recv(p.second,&mut recv,1,4) {Err(e)=>return e,Ok(r)=>assert(r.count==4 and r.eof==0)}
  assert(recv[0]==99 and recv[1]==1 and recv[4]==4)
  match std.os.socket_recv(p.second,&mut recv,0,1) {Err(e)=>return e,Ok(r)=>assert(r.count==0 and r.eof==1)}
  match std.os.socket_send(p.first,&msg,0,1) {Err(e)=>assert(e == -32),Ok(_)=>return 1}
  assert(std.os.socket_send(p.second,&msg,0,1).unwrap_or(-1)==1)
  match std.os.socket_recv(p.first,&mut recv,0,1) {Err(e)=>return e,Ok(r)=>assert(r.count==1 and recv[0]==1)}
  assert(std.os.socket_shutdown(p.second,SocketShutdown::Both).unwrap_or(-1)==0)
  assert(std.os.socket_close(p.first).unwrap_or(-1)==0)
  assert(std.os.socket_close(p.second).unwrap_or(-1)==0)
 }}
 return 0
}
"#,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn validation_and_datagram_message_boundaries(){run(r#"
fn main()->int {
 let data:[u8;2]=[u8(1),u8(2)]
 let dat=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv4}
 match std.os.socket_send_all(dat,&data,0,0) {WriteAllResult::Failed(n,e)=>assert(n==0 and e == -22),_=>return 1}
 let bad=new SocketFd {value:-1,kind:SocketKind::Stream,family:SocketFamily::Unix}
 match std.os.socket_shutdown(bad,SocketShutdown::Read) {Err(e)=>assert(e == -22),Ok(_)=>return 2}
 assert(linux_host_socket_shutdown(-1,0)==-22)
 assert(linux_host_socket_shutdown(2147483648,0)==-22)
 assert(linux_host_socket_shutdown(0,-1)==-22)
 assert(linux_host_socket_shutdown(0,3)==-22)
 let forged=new SocketFd {value:2000000000,kind:SocketKind::Stream,family:SocketFamily::Unix}
 match std.os.socket_send_all(forged,&data,2,0) {WriteAllResult::Complete(n)=>assert(n==0),_=>return 3}
 match std.os.socket_send_all(forged,&data,2,1) {WriteAllResult::Failed(n,e)=>assert(n==0 and e == -22),_=>return 4}
 match std.os.socket_shutdown(forged,SocketShutdown::Read) {Err(e)=>assert(e == -9),Ok(_)=>return 5}
 return 0
}
"#,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn injected_partial_send_retry_and_shutdown_eintr_all_tiers(){run(r#"
fn main()->int {
 match std.os.socket_pair() {Err(e)=>return e,Ok(p)=>{
  let data:[u8;4]=[u8(65),u8(66),u8(67),u8(68)]
  match std.os.socket_send_all(p.first,&data,0,4) {WriteAllResult::Failed(n,e)=>assert(n==2 and e == -11),_=>return 1}
  let mut recv:[u8;4]=[u8(0);4]
  match std.os.socket_recv(p.second,&mut recv,0,2) {Err(e)=>return e,Ok(r)=>assert(r.count==2 and recv[0]==65 and recv[1]==66)}
  match std.os.socket_send_all(p.first,&data,0,4) {WriteAllResult::Failed(n,e)=>assert(n==0 and e == -5),_=>return 2}
  match std.os.socket_shutdown(p.first,SocketShutdown::Write) {Err(e)=>assert(e == -4),Ok(_)=>return 3}
  assert(std.os.socket_close(p.first).unwrap_or(-1)==0)
  assert(std.os.socket_close(p.second).unwrap_or(-1)==0)
 }}
 return 0
}
"#,Some("linux_socket_stage7_fault.py"))}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn network_syscall_interruption_policies_all_tiers(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 match std.os.socket_open(SocketKind::Stream) {Err(e)=>return e,Ok(s)=>{
  let endpoint=new Ipv4Endpoint {address:u32(2130706433),port:u16(1234)}
  match std.os.socket_connect_ipv4(s,endpoint) {Err(e)=>assert(e == -4),_=>return 1}
  match std.os.socket_bind_ipv4(s,endpoint) {Err(e)=>assert(e == -4),_=>return 2}
  match std.os.socket_listen(s,4) {Err(e)=>assert(e == -4),_=>return 3}
  match std.os.socket_accept(s) {Err(e)=>assert(e == -5),_=>return 4}
  match std.os.socket_option(s,SocketOption::ReuseAddress,true) {Err(e)=>assert(e == -4),_=>return 5}
  let mut data:[u8;4]=[u8(99);4]
  match std.os.socket_recv(s,&mut data,1,2) {Err(e)=>assert(e == -5),_=>return 6}
  assert(data[0]==99 and data[1]==99 and data[2]==99 and data[3]==99)
  assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}
 return 0
}
"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
  let exe=std::env::temp_dir().join(format!("golda-network-retry-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_network_retry_fault.py")).arg(&report).arg(&exe).output().unwrap();
  assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));
  let stats=std::fs::read_to_string(&report).unwrap();assert!(stats.contains("\"calls\": {\"connect\": 1, \"bind\": 1, \"listen\": 1, \"accept4\": 2, \"setsockopt\": 1, \"recvfrom\": 2}"),"{stats}");
  let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn socket_open_and_pair_really_set_cloexec_all_tiers(){
 use std::{io::{BufRead,BufReader,Write},os::unix::fs::PermissionsExt,process::{Command,Stdio}};
 let src=r#"
fn main()->int {
 match std.os.socket_open(SocketKind::Datagram) {Err(e)=>return e,Ok(s)=>{
  match std.os.socket_pair() {Err(e)=>return e,Ok(p)=>{
   print_int(s.value)
print("\n")
   print_int(p.first.value)
print("\n")
   print_int(p.second.value)
print("\n")
   let mut b:[u8;1]=[u8(0)]
   assert(host_read(0,&mut b,0,1)==1)
   assert(std.os.socket_close(s).unwrap_or(-1)==0)
   assert(std.os.socket_close(p.first).unwrap_or(-1)==0)
   assert(std.os.socket_close(p.second).unwrap_or(-1)==0)
  }}
 }}
 return 0
}
"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
  let exe=std::env::temp_dir().join(format!("golda-network-cloexec-{}-{tier:?}",std::process::id()));
  std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdin(Stdio::piped()).stdout(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();
  let mut reader=BufReader::new(child.stdout.take().unwrap());
  for _ in 0..3 {let mut line=String::new();reader.read_line(&mut line).unwrap();let fd:u32=line.trim().parse().unwrap();let info=std::fs::read_to_string(format!("/proc/{}/fdinfo/{fd}",child.id())).unwrap();let flags=info.lines().find_map(|l|l.strip_prefix("flags:\t")).unwrap();let flags=u32::from_str_radix(flags,8).unwrap();assert_ne!(flags & 0o2000000,0,"{tier:?} fd={fd}: {info}");}
  child.stdin.take().unwrap().write_all(b"x").unwrap();assert!(child.wait().unwrap().success());let _=std::fs::remove_file(exe);
 }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn read_shutdown_keeps_descriptor_explicitly_closeable(){run(r#"
fn main()->int {
 match std.os.socket_pair() {Err(e)=>return e,Ok(p)=>{
  assert(std.os.socket_shutdown(p.first,SocketShutdown::Read).unwrap_or(-1)==0)
  assert(std.os.socket_close(p.first).unwrap_or(-1)==0)
  assert(std.os.socket_close(p.second).unwrap_or(-1)==0)
 }}
 return 0
}
"#,None)}

#[path = "support/spawn.rs"]
mod spawn;
