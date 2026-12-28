#![forbid(unsafe_code)]
use golda::ast::{OptTier,TargetOs};
const TIERS:[OptTier;4]=[OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3];
fn compile(src:&str,tier:OptTier,target:TargetOs)->Result<golda::BuildArtifact,golda::diag::Diagnostic>{golda::compile_source_with_options(src,target,golda::cpu::CpuFeatures::baseline(),tier,None)}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn addressed_send_preserves_datagram_boundaries_without_connect(){
 use std::{net::UdpSocket,os::unix::fs::PermissionsExt,process::Command,time::Duration};
 for family in [4,6] {for tier in TIERS {
  let a=UdpSocket::bind(if family==4 {"127.0.0.1:0"} else {"[::1]:0"}).unwrap();let b=UdpSocket::bind(if family==4 {"127.0.0.1:0"} else {"[::1]:0"}).unwrap();a.set_read_timeout(Some(Duration::from_secs(3))).unwrap();b.set_read_timeout(Some(Duration::from_secs(3))).unwrap();let p=a.local_addr().unwrap().port();let q=b.local_addr().unwrap().port();
  let (open,ep1,ep2,call)=if family==4 {("std.os.socket_open(SocketKind::Datagram)",format!("new Ipv4Endpoint {{address:u32(0x7f000001),port:u16({p})}}"),format!("new Ipv4Endpoint {{address:u32(0x7f000001),port:u16({q})}}"),"std.os.socket_send_to_ipv4")}else{("std.os.socket_open_ipv6(SocketKind::Datagram)",format!("new Ipv6Endpoint {{high:0,low:1,port:u16({p}),scope_id:u32(0)}}"),format!("new Ipv6Endpoint {{high:0,low:1,port:u16({q}),scope_id:u32(0)}}"),"std.os.socket_send_to_ipv6")};
  let src=format!(r#"
fn main()->int {{
 match {open} {{Err(e)=>return e,Ok(s)=>{{
 let data:[u8;3]=[u8(65),u8(66),u8(67)]
 assert({call}(s,&data,1,2,{ep1}).unwrap_or(-1)==2)
 assert({call}(s,&data,0,0,{ep2}).unwrap_or(-1)==0)
 assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#);
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("IPv{family} {tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-udp-sendto-{family}-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"IPv{family} {tier:?}: {}",String::from_utf8_lossy(&out.stderr));let mut data=[0;8];let (n,pa)=a.recv_from(&mut data).unwrap();assert_eq!(&data[..n],b"BC");let (n,pb)=b.recv_from(&mut data).unwrap();assert_eq!(n,0);assert_eq!(pa.port(),pb.port());
 }}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn receive_datagram_reports_source_and_respects_slice(){
 use std::{net::UdpSocket,os::unix::fs::PermissionsExt,process::{Command,Stdio},io::BufRead};
 for family in [4,6] {for tier in TIERS {
  let peer=UdpSocket::bind(if family==4 {"127.0.0.1:0"} else {"[::1]:0"}).unwrap();let port=peer.local_addr().unwrap().port();
  let (open,bind,local,recv,expected)=if family==4 {("std.os.socket_open(SocketKind::Datagram)","std.os.socket_bind_ipv4(s,new Ipv4Endpoint {address:u32(0x7f000001),port:u16(0)})","std.os.socket_local_ipv4(s)","std.os.socket_recv_from_ipv4",format!("r.source.address==u32(0x7f000001) and r.source.port==u16({port})"))}else{("std.os.socket_open_ipv6(SocketKind::Datagram)","std.os.socket_bind_ipv6(s,new Ipv6Endpoint {high:0,low:1,port:u16(0),scope_id:u32(0)})","std.os.socket_local_ipv6(s)","std.os.socket_recv_from_ipv6",format!("r.source.high==0 and r.source.low==1 and r.source.port==u16({port}) and r.source.scope_id==u32(0)"))};
  let src=format!(r#"
fn main()->int {{
 match {open} {{Err(e)=>return e,Ok(s)=>{{
 assert({bind}.unwrap_or(-1)==0)
 match {local} {{Err(e)=>return e,Ok(addr)=>{{print_int(i64(addr.port))\nprint("\n")}}}}
 let mut data:[u8;6]=[u8(77);6]
 match {recv}(s,&mut data,1,3) {{Err(e)=>return e,Ok(r)=>assert(r.count==3 and r.datagram_length==4 and r.truncated==1 and {expected})}}
 assert(data[0]==77 and data[1]==65 and data[2]==66 and data[3]==67 and data[4]==77 and data[5]==77)
 match {recv}(s,&mut data,0,0) {{Err(e)=>return e,Ok(r)=>assert(r.count==0 and r.datagram_length==0 and r.truncated==0 and {expected})}}
 assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#).replace("\\nprint", "\nprint");
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("IPv{family} {tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-udp-recvfrom-{family}-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdout(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();let mut line=String::new();std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();let dest:u16=line.trim().parse().unwrap();let target=if family==4 {format!("127.0.0.1:{dest}")}else{format!("[::1]:{dest}")};peer.send_to(b"ABCD",&target).unwrap();peer.send_to(&[],&target).unwrap();let status=child.wait().unwrap();let _=std::fs::remove_file(exe);assert_eq!(status.code(),Some(0),"IPv{family} {tier:?}");
 }}
}
#[test]
fn addressed_udp_typed_and_target_sealed(){
 let setup="let s=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv4}\nlet a=new Ipv4Endpoint {address:u32(1),port:u16(1)}\nlet mut b:[u8;1]=[u8(0)]\n";
 for expr in ["std.os.socket_send_to_ipv4(s,&b,0,1,a)","std.os.socket_recv_from_ipv4(s,&mut b,0,1)"] {let src=format!("fn main()->int {{ {setup} let r={expr}\nreturn 0 }}");compile(&src,OptTier::O0,TargetOs::LinuxX86_64).unwrap();for t in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(&src,OptTier::O0,t).err().unwrap().code,"E0902");}}
 for expr in ["std.os.socket_send_to_ipv4(s,&b,0,1,1)","std.os.socket_recv_from_ipv4(s,&b,0,1)","std.os.socket_recv_from_ipv4(s,&mut b,0,true)"] {let src=format!("fn main()->int {{ {setup} let r={expr}\nreturn 0 }}");assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expr}");}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn addressed_udp_eintr_retry_and_errors_all_tiers(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 let socket=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv4}
 let a=new Ipv4Endpoint {address:u32(2130706433),port:u16(123)}
 let msg:[u8;2]=[u8(1),u8(2)]
 match std.os.socket_send_to_ipv4(socket,&msg,0,2,a) {Err(e)=>assert(e == -11),_=>return 1}
 let mut out:[u8;3]=[u8(77);3]
 match std.os.socket_recv_from_ipv4(socket,&mut out,1,1) {Err(e)=>assert(e == -11),_=>return 2}
 assert(out[0]==77 and out[1]==77 and out[2]==77)
 return 0
}
"#;
 for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-udp-fault-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_udp_addressed_fault.py")).arg(&report).arg(&exe).output().unwrap();assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let stats=std::fs::read_to_string(&report).unwrap();assert!(stats.contains("\"calls\": {\"sendto\": 2, \"recvfrom\": 2}"),"{stats}");let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn addressed_udp_checks_ranges_kinds_and_private_record_lengths(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 let data:[u8;2]=[u8(1),u8(2)]
 let mut out:[u8;2]=[u8(77);2]
 let mut addr:[u8;28]=[u8(0);28]
 let short:&mut [u8]=&mut addr
 assert(linux_host_socket_recv_from(0,&mut out,0,1,short.slice(0,27)) == -22)
 assert(linux_host_socket_send_to(0,&data,0,1,short.slice(0,27)) == -22)
 assert(linux_host_socket_send_to(0,&data,0,1,short) == -22)
 assert(out[0]==77 and out[1]==77)
 let stream=new SocketFd {value:0,kind:SocketKind::Stream,family:SocketFamily::Ipv4}
 let udp=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv4}
 let a=new Ipv4Endpoint {address:u32(2130706433),port:u16(3)}
 match std.os.socket_send_to_ipv4(stream,&data,0,1,a) {Err(e)=>assert(e == -22),_=>return 1}
 match std.os.socket_send_to_ipv4(udp,&data,2,1,a) {Err(e)=>assert(e == -22),_=>return 2}
 match std.os.socket_recv_from_ipv4(udp,&mut out,-1,1) {Err(e)=>assert(e == -22),_=>return 3}
 assert(out[0]==77 and out[1]==77)
 return 0
}
"#;
 for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-udp-bounds-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();let _=std::fs::remove_file(exe);assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));}
}
#[test]
fn additional_ip_api_types_and_targets_are_sealed(){
 let prefix="let v4=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv4}\nlet v6=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv6}\nlet a=new Ipv6Endpoint {high:0,low:1,port:u16(1),scope_id:u32(0)}\nlet mut b:[u8;1]=[u8(0)]\n";
 for expr in ["std.os.socket_send_to_ipv6(v6,&b,0,1,a)","std.os.socket_recv_from_ipv6(v6,&mut b,0,1)","std.os.socket_extra_option(v6,SocketExtraOption::Ipv6Only,true)","std.os.socket_timeout(v4,SocketTimeout::Receive,1)","std.os.socket_error(v4)","std.os.socket_multicast_ipv4(v4,u32(0xef010203),u32(0),MulticastAction::Join)","std.os.socket_multicast_ipv6(v6,a,MulticastAction::Leave)","std.os.socket_ip_option(v4,SocketIpOption::MulticastHops,1)"] {let src=format!("fn main()->int {{ {prefix} let r={expr}\nreturn 0 }}");compile(&src,OptTier::O0,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{expr}: {e:?}"));for target in [TargetOs::WindowsX86_64,TargetOs::BareMetalX86_64,TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {assert_eq!(compile(&src,OptTier::O0,target).err().unwrap().code,"E0902","{expr}");}}
 for expr in ["std.os.socket_recv_from_ipv6(v6,&b,0,1)","std.os.socket_send_to_ipv6(v6,&b,0,1,7)","std.os.socket_timeout(v4,0,1)","std.os.socket_multicast_ipv6(v6,a,0)","std.os.socket_ip_option(v4,0,1)"] {let src=format!("fn main()->int {{ {prefix} let r={expr}\nreturn 0 }}");assert!(compile(&src,OptTier::O0,TargetOs::LinuxX86_64).is_err(),"{expr}");}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn recvfrom_malformed_address_and_interruption_have_documented_effects(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 let mut payload:[u8;4]=[u8(77);4]
 let mut addr:[u8;28]=[u8(99);28]
 assert(linux_host_socket_recv_from(0,&mut payload,1,1,&mut addr)==-5)
 assert(payload[0]==77 and payload[1]==65 and payload[2]==77)
 for i in 0..28 {assert(addr[i]==99)}
 assert(linux_host_socket_recv_from(0,&mut payload,1,1,&mut addr)==-11)
 assert(payload[1]==65)
 for i in 0..28 {assert(addr[i]==99)}
 return 0
}
"#;
 for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-udp-badaddr-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_udp_bad_record_fault.py")).arg(&report).arg(&exe).output().unwrap();assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let stats=std::fs::read_to_string(&report).unwrap();assert!(stats.contains("\"calls\": 3"),"{stats}");let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn addressed_udp_sockaddr_network_order_scope_and_retry(){
 use std::{os::unix::fs::PermissionsExt,process::Command};
 let src=r#"
fn main()->int {
 let msg:[u8;1]=[u8(42)]
 let v4=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv4}
 let a4=new Ipv4Endpoint {address:u32(0xef010203),port:u16(4660)}
 match std.os.socket_send_to_ipv4(v4,&msg,0,1,a4) {Err(e)=>assert(e == -113),_=>return 1}
 let v6=new SocketFd {value:0,kind:SocketKind::Datagram,family:SocketFamily::Ipv6}
 let a6=new Ipv6Endpoint {high:-71761032894021632,low:1234605616436508552,port:u16(4660),scope_id:u32(305419896)}
 match std.os.socket_send_to_ipv6(v6,&msg,0,1,a6) {Err(e)=>assert(e == -113),_=>return 2}
 return 0
}
"#;
 for tier in TIERS {let art=compile(src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-udp-sockaddr-{}-{tier:?}",std::process::id()));let report=exe.with_extension("json");std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let out=Command::new("python3").arg(concat!(env!("CARGO_MANIFEST_DIR"),"/tests/support/linux_udp_sockaddr_fault.py")).arg(&report).arg(&exe).output().unwrap();assert_eq!(out.status.code(),Some(0),"{tier:?}: {}",String::from_utf8_lossy(&out.stderr));let stats=std::fs::read_to_string(&report).unwrap();assert!(stats.contains("\"calls\": 4"),"{stats}");let _=std::fs::remove_file(exe);let _=std::fs::remove_file(report);}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn zero_capacity_datagram_receive_reports_full_length_and_consumes_message(){
 use std::{net::UdpSocket,os::unix::fs::PermissionsExt,process::{Command,Stdio},io::BufRead};
 for tier in TIERS {
  let peer=UdpSocket::bind("127.0.0.1:0").unwrap();let source_port=peer.local_addr().unwrap().port();
  let src=format!(r#"
fn main()->int {{
 match std.os.socket_open(SocketKind::Datagram) {{Err(e)=>return e,Ok(s)=>{{
 let ep=new Ipv4Endpoint {{address:u32(0x7f000001),port:u16(0)}}
 assert(std.os.socket_bind_ipv4(s,ep).unwrap_or(-1)==0)
 match std.os.socket_local_ipv4(s) {{Err(e)=>return e,Ok(a)=>{{print_int(i64(a.port))\nprint("\n")}}}}
 let mut data:[u8;1]=[u8(99)]
 match std.os.socket_recv_from_ipv4(s,&mut data,0,0) {{Err(e)=>return e,Ok(r)=>assert(r.count==0 and r.datagram_length==4 and r.truncated==1 and r.source.port==u16({source_port}))}}
 assert(data[0]==99)
 assert(std.os.socket_close(s).unwrap_or(-1)==0)
 }}}}
 return 0
}}
"#).replace("\\nprint","\nprint");
  let art=compile(&src,tier,TargetOs::LinuxX86_64).unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));let exe=std::env::temp_dir().join(format!("golda-udp-zero-{}-{tier:?}",std::process::id()));std::fs::write(&exe,art.bytes).unwrap();std::fs::set_permissions(&exe,std::fs::Permissions::from_mode(0o700)).unwrap();let mut child=crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdout(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();let mut line=String::new();std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();let port:u16=line.trim().parse().unwrap();peer.send_to(b"PING",("127.0.0.1",port)).unwrap();let status=child.wait().unwrap();let _=std::fs::remove_file(exe);assert_eq!(status.code(),Some(0),"{tier:?}");
 }
}

#[path = "support/spawn.rs"]
mod spawn;
