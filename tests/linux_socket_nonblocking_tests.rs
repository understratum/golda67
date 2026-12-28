#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[test]
fn type_and_target_gates(){
 let src="fn main()->int { let s=new SocketFd {value:0,kind:SocketKind::Stream,family:SocketFamily::Ipv4}\nlet r=std.os.socket_nonblocking(s,true)\nreturn 0 }";
 compile(src,OptTier::O0,TargetOs::LinuxX86_64).unwrap();
 for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(src,OptTier::O0,target).err().unwrap().code,"E0902");}
 let src=src.replace("s,true","s,1");assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err());
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn nonblocking_eagain_and_return_to_blocking_all_tiers(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 assert(linux_host_socket_nonblocking(-1,1)==-22)
 assert(linux_host_socket_nonblocking(2147483648,1)==-22)
 assert(linux_host_socket_nonblocking(0,-1)==-22)
 assert(linux_host_socket_nonblocking(0,2)==-22)
 match std.os.socket_pair() {Err(e)=>return e,Ok(p)=>{
  let alias=p.first
  assert(std.os.socket_nonblocking(p.first,true).unwrap_or(-1)==0)
  let mut data:[u8;1]=[u8(99)]
  match std.os.socket_recv(alias,&mut data,0,1) {Err(e)=>assert(e == -11 and data[0]==99),Ok(_)=>return 1}
  assert(std.os.socket_nonblocking(alias,false).unwrap_or(-1)==0)
  let message:[u8;1]=[u8(42)]
  assert(std.os.socket_send(p.second,&message,0,1).unwrap_or(-1)==1)
  match std.os.socket_recv(p.first,&mut data,0,1) {Err(e)=>return e,Ok(r)=>assert(r.count==1 and data[0]==42)}
  assert(std.os.socket_close(p.first).unwrap_or(-1)==0)
  assert(std.os.socket_close(p.second).unwrap_or(-1)==0)
 }}
 return 0
}
"#;
 for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-nonblock-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn receive_timeout_and_disable_all_tiers(){
 use std::{os::unix::fs::PermissionsExt,process::Command,time::{Duration,Instant}};
 let src=r#"
fn main()->int {
 assert(linux_host_socket_timeout(-1,0,1)==-22)
 assert(linux_host_socket_timeout(0,2,1)==-22)
 assert(linux_host_socket_timeout(0,0,-1)==-22)
 assert(linux_host_socket_timeout(0,0,2147483648)==-22)
 match std.os.socket_pair() {Err(e)=>return e,Ok(p)=>{
  assert(std.os.socket_timeout(p.first,SocketTimeout::Receive,40).unwrap_or(-1)==0)
  assert(std.os.socket_timeout(p.first,SocketTimeout::Send,1).unwrap_or(-1)==0)
  let mut data:[u8;1]=[u8(99)]
  match std.os.socket_recv(p.first,&mut data,0,1) {Err(e)=>assert(e == -11 and data[0]==99),_=>return 1}
  assert(std.os.socket_timeout(p.first,SocketTimeout::Receive,0).unwrap_or(-1)==0)
  let b:[u8;1]=[u8(4)]
  assert(std.os.socket_send(p.second,&b,0,1).unwrap_or(-1)==1)
  match std.os.socket_recv(p.first,&mut data,0,1) {Err(e)=>return e,Ok(r)=>assert(r.count==1 and data[0]==4)}
  assert(std.os.socket_close(p.first).unwrap_or(-1)==0)
  assert(std.os.socket_close(p.second).unwrap_or(-1)==0)
 }}
 return 0
}
"#;
 for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-timeout-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let start=Instant::now();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let elapsed=start.elapsed();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));assert!(elapsed>=Duration::from_millis(30),"{tier:?} {elapsed:?}");}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn nonblocking_connect_error_is_distinct_and_cleared_all_tiers(){
 use std::{net::TcpListener,os::unix::fs::PermissionsExt,process::Command};
 for tier in TIERS {let listener=TcpListener::bind("127.0.0.1:0").unwrap();let port=listener.local_addr().unwrap().port();drop(listener);
 let src=format!(r#"
fn main()->int {{
 match std.os.socket_open(SocketKind::Stream) {{Err(e)=>return e,Ok(s)=>{{
 assert(std.os.socket_nonblocking(s,true).unwrap_or(-1)==0)
 let addr=new Ipv4Endpoint {{address:u32(0x7f000001),port:u16({port})}}
 match std.os.socket_connect_ipv4(s,addr) {{Err(e)=>assert(e == -115),Ok(_)=>return 1}}
 match std.os.poll_one(s.value,PollInterest::Writable,1000) {{Err(e)=>return e,Ok(r)=>assert(r.ready==1)}}
 assert(std.os.socket_error(s).unwrap_or(-1)==111)
 assert(std.os.socket_error(s).unwrap_or(-1)==0)
 assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#);let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-so-error-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn injected_configuration_errors_preserve_flag_policy_and_timeval(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 assert(linux_host_socket_nonblocking(0,1)==-4)
 assert(linux_host_socket_nonblocking(0,1)==-5)
 assert(linux_host_socket_timeout(0,0,0)==-4)
 assert(linux_host_socket_timeout(0,1,2147483647)==-4)
 assert(linux_host_socket_error(0)==-4)
 assert(linux_host_socket_multicast(0,0,4009820675,2130706433,0)==-4)
 return 0
}
"#;
 for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-sockconfig-fault-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_socket_config_fault.py")).arg(&report).arg(&exe).output().unwrap();assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let stats=std::fs::read_to_string(&report).unwrap();assert!(stats.contains("\"fcntl\": 3, \"setsockopt\": 3, \"getsockopt\": 1"),"{stats}");let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn closed_socket_options_enforce_families_and_types(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let sources=[r#"
fn main()->int {
 match std.os.socket_open(SocketKind::Datagram) {Err(e)=>return e,Ok(d)=>{
  assert(std.os.socket_extra_option(d,SocketExtraOption::Broadcast,true).unwrap_or(-1)==0)
  assert(std.os.socket_extra_option(d,SocketExtraOption::ReusePort,true).unwrap_or(-1)==0)
  match std.os.socket_extra_option(d,SocketExtraOption::KeepAlive,true) {Err(e)=>assert(e == -22),_=>return 1}
  match std.os.socket_extra_option(d,SocketExtraOption::Ipv6Only,true) {Err(e)=>assert(e == -22),_=>return 2}
  assert(std.os.socket_close(d).unwrap_or(-1)==0)
 }}
 return 0
}
"#,r#"
fn main()->int {
 match std.os.socket_open(SocketKind::Stream) {Err(e)=>return e,Ok(s)=>{
  assert(std.os.socket_extra_option(s,SocketExtraOption::KeepAlive,true).unwrap_or(-1)==0)
  match std.os.socket_extra_option(s,SocketExtraOption::Broadcast,true) {Err(e)=>assert(e == -22),_=>return 3}
  assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}
 return 0
}
"#];
 for src in sources {
 for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-sockopts-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"{tier:?} {}",String::from_utf8_lossy(&out.stderr));}
}

}

#[path = "support/spawn.rs"]
mod spawn;
