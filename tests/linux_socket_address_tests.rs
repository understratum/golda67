#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[test]
fn address_queries_require_correct_types_and_linux_target(){
 let p="let s=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv4}\n";
 for expr in ["std.os.socket_local_ipv4(s)","std.os.socket_peer_ipv4(s)","std.os.socket_local_ipv6(s)","std.os.socket_peer_ipv6(s)"] {let src=format!("fn main()->int {{ {p} let r={expr}\nreturn 0 }}");compile(&src,OptTier::O0,TargetOs::LinuxX86_64).unwrap();for t in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(&src,OptTier::O0,t).err().unwrap().code,"E0902");}}
 let src="fn main()->int { let r=std.os.socket_local_ipv4(3)\nreturn 0 }";assert!(compile(src,OptTier::O0,TargetOs::LinuxX86_64).is_err());
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn ephemeral_local_and_connected_peer_for_both_families(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 for family in [4,6] { for mode in ["local","peer"] { for tier in TIERS {
 let setup=if family==4 {"let opened=std.os.socket_open(SocketKind::Datagram)\nlet a=new Ipv4Endpoint {address:u32(0x7f000001),port:u16(PORT)}"} else {"let opened=std.os.socket_open_ipv6(SocketKind::Datagram)\nlet a=new Ipv6Endpoint {high:0,low:1,port:u16(PORT),scope_id:u32(0)}"};
 let check=if family==4 {"out.address==u32(0x7f000001)"} else {"out.high==0 and out.low==1 and out.scope_id==u32(0)"};
 let action=if mode=="local" {format!("assert(std.os.socket_bind_ipv{family}(s,a).unwrap_or(-1)==0)\nmatch std.os.socket_local_ipv{family}(s) {{Err(e)=>return e,Ok(out)=>assert({check} and out.port!=u16(0))}}") } else {format!("assert(std.os.socket_connect_ipv{family}(s,a).unwrap_or(-1)==0)\nmatch std.os.socket_peer_ipv{family}(s) {{Err(e)=>return e,Ok(out)=>assert({check} and out.port==u16(12345))}}")};
 let setup=setup.replace("PORT",if mode=="local" {"0"} else {"12345"});let src=format!("fn main()->int {{ {setup}\nmatch opened {{Err(e)=>return e,Ok(s)=>{{ {action}\nassert(std.os.socket_close(s).unwrap_or(-1)==0) }} }}\nreturn 0 }}");
 let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("IPv{family} {mode} {tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-sockaddr-{family}-{mode}-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let output=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(output.status.code(),Some(0),"IPv{family} {mode} {tier:?} {}",String::from_utf8_lossy(&output.stderr));
 }}}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn invalid_sockaddr_and_error_never_publish_and_signed_ipv6_decodes(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 let mut b:[u8;28]=[u8(77);28]
 assert(linux_host_socket_local(0,&mut b)==-4)
 for i in 0..28 {assert(b[i]==77)}
 assert(linux_host_socket_local(0,&mut b)==-5)
 for i in 0..28 {assert(b[i]==77)}
 assert(linux_host_socket_local(0,&mut b)==-5)
 for i in 0..28 {assert(b[i]==77)}
 let s=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv6}
 match std.os.socket_local_ipv6(s) {Err(e)=>return e,Ok(a)=>assert(a.high == -71761032894021632 and a.low==1234605616436508552 and a.port==u16(4660) and a.scope_id==u32(305419896))}
 return 0
}
"#;
 for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-address-fault-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_socket_address_fault.py")).arg(&report).arg(&exe).output().unwrap();assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let result=std::fs::read_to_string(&report).unwrap();assert!(result.contains("\"calls\": 4"),"{result}");let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn udp_disconnect_clears_peer_and_preserves_descriptor(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 for family in [4,6] {for tier in TIERS {
 let (open,addr,connect,peer)=if family==4 {("std.os.socket_open(SocketKind::Datagram)","new Ipv4Endpoint {address:u32(0x7f000001),port:u16(12345)}","std.os.socket_connect_ipv4","std.os.socket_peer_ipv4")} else {("std.os.socket_open_ipv6(SocketKind::Datagram)","new Ipv6Endpoint {high:0,low:1,port:u16(12345),scope_id:u32(0)}","std.os.socket_connect_ipv6","std.os.socket_peer_ipv6")};
 let src=format!(r#"
fn main()->int {{
 match {open} {{Err(e)=>return e,Ok(s)=>{{
 assert({connect}(s,{addr}).unwrap_or(-1)==0)
 assert(std.os.socket_disconnect(s).unwrap_or(-1)==0)
 match {peer}(s) {{Err(e)=>assert(e == -107),_=>return 1}}
 assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#);let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("IPv{family} {tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-udp-disconnect-{family}-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"IPv{family} {tier:?}: {}",String::from_utf8_lossy(&out.stderr));
 }}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn accept4_descriptor_has_cloexec_for_both_ip_families(){
 use std::{io::{BufRead,BufReader,Write},net::TcpStream,os::unix::fs::PermissionsExt,process::{Command,Stdio},time::Duration};
 for family in [4,6] {for tier in TIERS {
 let (open,bind,local)=if family==4 {("std.os.socket_open(SocketKind::Stream)","std.os.socket_bind_ipv4(s,new Ipv4Endpoint {address:u32(0x7f000001),port:u16(0)})","std.os.socket_local_ipv4(s)")}else{("std.os.socket_open_ipv6(SocketKind::Stream)","std.os.socket_bind_ipv6(s,new Ipv6Endpoint {high:0,low:1,port:u16(0),scope_id:u32(0)})","std.os.socket_local_ipv6(s)")};
 let src=format!(r#"
fn main()->int {{
 match {open} {{Err(e)=>return e,Ok(s)=>{{
 assert({bind}.unwrap_or(-1)==0)
 assert(std.os.socket_listen(s,4).unwrap_or(-1)==0)
 match {local} {{Err(e)=>return e,Ok(a)=>{{print_int(i64(a.port))\nprint("\n")}}}}
 match std.os.socket_accept(s) {{Err(e)=>return e,Ok(c)=>{{
 print_int(c.value)\nprint("\n")
 let mut b:[u8;1]=[u8(0)]
 assert(host_read(0,&mut b,0,1)==1)
 assert(std.os.socket_close(c).unwrap_or(-1)==0)
 }}}}
 assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#).replace("\\nprint","\nprint");
 let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("IPv{family} {tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-accept-cloexec-{family}-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
 let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdin(Stdio::piped()).stdout(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();let mut reader=BufReader::new(child.stdout.take().unwrap());let mut line=String::new();reader.read_line(&mut line).unwrap();let port:u16=line.trim().parse().unwrap();let _peer=TcpStream::connect_timeout(&if family==4 {format!("127.0.0.1:{port}").parse().unwrap()} else {format!("[::1]:{port}").parse().unwrap()},Duration::from_secs(2)).unwrap();line.clear();reader.read_line(&mut line).unwrap();let fd:u32=line.trim().parse().unwrap();let info=std::fs::read_to_string(format!("/proc/{}/fdinfo/{fd}",child.id())).unwrap();let flags=u32::from_str_radix(info.lines().find_map(|l|l.strip_prefix("flags:\t")).unwrap(),8).unwrap();assert_ne!(flags & 0o2000000,0,"IPv{family} {tier:?}: {info}");child.stdin.take().unwrap().write_all(b"x").unwrap();let status=child.wait().unwrap();let _=std::fs::remove_file(exe);assert!(status.success(),"IPv{family} {tier:?}");
 }}
}

#[path = "support/spawn.rs"]
mod spawn;
