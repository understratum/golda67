#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[test]
fn ipv6_api_is_typed_and_linux_x86_sealed(){
 let setup="let s=new SocketFd {value:0,kind:SocketKind::Stream,family:SocketFamily::Ipv6}\nlet a=new Ipv6Endpoint {high:0,low:1,port:u16(123),scope_id:u32(0)}\n";
 for call in ["std.os.socket_open_ipv6(SocketKind::Stream)","std.os.socket_connect_ipv6(s,a)","std.os.socket_bind_ipv6(s,a)"] {let src=format!("fn main()->int {{ {setup} let r={call}\nreturn 0 }}");compile(&src,OptTier::O0,TargetOs::LinuxX86_64).unwrap();for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(&src,OptTier::O0,target).err().unwrap().code,"E0902");}}
 for call in ["std.os.socket_open_ipv6(1)","std.os.socket_connect_ipv6(s,1)","linux_host_socket_connect6(0,0,0,0,true)"] {let src=format!("fn main()->int {{ {setup} let r={call}\nreturn 0 }}");assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{call}");}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn ipv6_tcp_client_roundtrip_all_tiers(){
 use std::{io::{Read,Write},net::TcpListener,os::unix::fs::PermissionsExt,process::Command,thread};
 for tier in TIERS {
  let server=TcpListener::bind("[::1]:0").expect("IPv6 loopback is needed for IPv6 native tests");let port=server.local_addr().unwrap().port();
  let src=format!(r#"
fn main()->int {{
 let a=new Ipv6Endpoint {{high:0,low:1,port:u16({port}),scope_id:u32(0)}}
 match std.os.socket_open_ipv6(SocketKind::Stream) {{Err(e)=>return e,Ok(s)=>{{
   assert(s.family == SocketFamily::Ipv6)
   assert(std.os.socket_connect_ipv6(s,a).unwrap_or(-1)==0)
   assert(std.os.socket_option(s,SocketOption::NoDelay,true).unwrap_or(-1)==0)
   let data:[u8;4]=[u8(112),u8(105),u8(110),u8(103)]
   match std.os.socket_send_all(s,&data,0,4) {{WriteAllResult::Complete(n)=>assert(n==4),WriteAllResult::Failed(_,e)=>return e}}
   let mut b:[u8;4]=[u8(0);4]
   match std.os.socket_recv(s,&mut b,0,4) {{Err(e)=>return e,Ok(r)=>assert(r.count==4 and b[0]==112 and b[3]==103)}}
   assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#);
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-ipv6-client-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let worker=thread::spawn(move || {let (mut conn,_)=server.accept().unwrap();let mut data=[0;4];conn.read_exact(&mut data).unwrap();conn.write_all(&data).unwrap();});let output=child.wait_with_output().unwrap();worker.join().unwrap();let _=std::fs::remove_file(exe);assert_eq!(output.status.code(),Some(0),"{tier:?}");
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn ipv6_server_bind_listen_accept_all_tiers(){
 use std::{io::{Read,Write},net::{TcpListener,TcpStream},os::unix::fs::PermissionsExt,process::{Command,Stdio},io::BufRead};
 for tier in TIERS {
  let probe=TcpListener::bind("[::1]:0").unwrap();let port=probe.local_addr().unwrap().port();drop(probe);
  let src=format!(r#"
fn main()->int {{
 let a=new Ipv6Endpoint {{high:0,low:1,port:u16({port}),scope_id:u32(0)}}
 match std.os.socket_open_ipv6(SocketKind::Stream) {{Err(e)=>return e,Ok(s)=>{{
 assert(std.os.socket_extra_option(s,SocketExtraOption::Ipv6Only,true).unwrap_or(-1)==0)
 assert(std.os.socket_bind_ipv6(s,a).unwrap_or(-1)==0)
 assert(std.os.socket_listen(s,8).unwrap_or(-1)==0)
 print("ready\n")
 match std.os.socket_accept(s) {{Err(e)=>return e,Ok(c)=>{{
  assert(c.family==SocketFamily::Ipv6)
  let mut b:[u8;4]=[u8(0);4]
  match std.os.socket_recv(c,&mut b,0,4) {{Err(e)=>return e,Ok(r)=>assert(r.count==4)}}
  assert(std.os.socket_send(c,&b,0,4).unwrap_or(-1)==4)
  assert(std.os.socket_close(c).unwrap_or(-1)==0)
 }}}}
 assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#);
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-ipv6-server-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdout(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();let mut line=String::new();std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();assert_eq!(line,"ready\n","{tier:?}");
  let mut peer=TcpStream::connect(("::1",port)).unwrap();peer.write_all(b"ping").unwrap();let mut b=[0;4];peer.read_exact(&mut b).unwrap();assert_eq!(&b,b"ping");assert!(child.wait().unwrap().success());let _=std::fs::remove_file(exe);
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn ipv6_connected_udp_and_empty_datagram_all_tiers(){
 use std::{net::UdpSocket,os::unix::fs::PermissionsExt,process::Command,thread,time::Duration};
 for tier in TIERS {
  let peer=UdpSocket::bind("[::1]:0").unwrap();peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();let port=peer.local_addr().unwrap().port();
  let src=format!(r#"
fn main()->int {{
 let a=new Ipv6Endpoint {{high:0,low:1,port:u16({port}),scope_id:u32(0)}}
 match std.os.socket_open_ipv6(SocketKind::Datagram) {{Err(e)=>return e,Ok(s)=>{{
  assert(std.os.socket_connect_ipv6(s,a).unwrap_or(-1)==0)
  let msg:[u8;1]=[u8(90)]
  assert(std.os.socket_send(s,&msg,0,1).unwrap_or(-1)==1)
  let mut b:[u8;1]=[u8(99)]
  match std.os.socket_recv(s,&mut b,0,1) {{Err(e)=>return e,Ok(r)=>assert(r.count==0 and r.eof==0 and b[0]==99)}}
  assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#);
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-ipv6-udp-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let worker=thread::spawn(move || {let mut b=[0;4];let (n,addr)=peer.recv_from(&mut b).unwrap();assert_eq!(&b[..n],b"Z");assert_eq!(peer.send_to(&[],addr).unwrap(),0);});let output=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();worker.join().unwrap();let _=std::fs::remove_file(exe);assert_eq!(output.status.code(),Some(0),"{tier:?}");
 }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn ipv6_sockaddr_marshalling_and_eintr_all_tiers(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 let endpoint=new Ipv6Endpoint {high:2306139570357600256,low:1234605616436508552,port:u16(4660),scope_id:u32(305419896)}
 let socket=new SocketFd {value:0,kind:SocketKind::Stream,family:SocketFamily::Ipv6}
 match std.os.socket_connect_ipv6(socket,endpoint) {Err(e)=>assert(e == -4),_=>return 1}
 match std.os.socket_bind_ipv6(socket,endpoint) {Err(e)=>assert(e == -4),_=>return 2}
 assert(linux_host_socket_connect6(-1,0,0,1,0)==-22)
 assert(linux_host_socket_connect6(0,0,0,0,0)==-22)
 assert(linux_host_socket_connect6(0,0,0,65536,0)==-22)
 assert(linux_host_socket_bind6(0,0,0,-1,0)==-22)
 assert(linux_host_socket_bind6(0,0,0,0,-1)==-22)
 assert(linux_host_socket_bind6(0,0,0,0,4294967296)==-22)
 return 0
}
"#;
 for tier in TIERS {
  let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-ipv6-fault-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();
  let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_ipv6_fault.py")).arg(&report).arg(&exe).output().unwrap();assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let stats=std::fs::read_to_string(&report).unwrap();assert!(stats.contains("\"calls\": {\"connect\": 1, \"bind\": 1}"),"{stats}");let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);
 }
}

#[path = "support/spawn.rs"]
mod spawn;
